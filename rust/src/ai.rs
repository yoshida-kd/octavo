//! `octavo ai`: a set task (`templates/ai/<name>.md`) handed to an AI behind an OpenAI-compatible
//! address, and its answer written to a file of its own. Port of `octavo/ai.py`.
//!
//! What must hold here:
//! - a file under `ai_private` is sent only to this machine (localhost, a loopback address) or a
//!   host in `ai_allow`; `Endpoint::new` takes only addresses whose host cannot be read two ways,
//! - the key comes from the environment variable `OCTAVO_AI_KEY` alone, and is never shown or written,
//! - an answer never replaces a manuscript, the file sent, or a file without Octavo's mark.

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::analysis::{decode_text, which};
use crate::build::templates;
use crate::bundle::{Holder, name_of};
use crate::cli_json::{load_config, py_json_dumps, py_json_dumps_ascii, py_stem, slot_map, tr, tr_pairs, tr_slots};
use crate::argparse::{self, Given};
use crate::cmdkit::py_path;
use crate::config::{Config, py_resolve};
use crate::dataset::write_text;
use crate::doctor::{read_shared_env, shared_env_path, source_label};
use crate::i18n;
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_str, py_strip, py_truthy};
use crate::{revise, translation, writing};

const MARK: &str = "<!-- octavo ai: ";

/// What is said to the reader, in the display language (`AIError`).
struct AiError(String);

impl From<String> for AiError {
    fn from(why: String) -> Self {
        Self(why)
    }
}

/// Before anything was printed: `Python` refuses the command.
enum Stop {
    Ai(AiError),
    Python(String),
}

impl From<AiError> for Stop {
    fn from(e: AiError) -> Self {
        Self::Ai(e)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Writing {
    Rules,
    Passes,
}

struct Task {
    name: String,
    title: String,
    inputs: Vec<&'static str>,
    output: String,
    prompt: String,
    layer: &'static str,
    /// The writing rules go with a manuscript (`rules`), or it is asked about pass by pass (`revise`).
    writing: Option<Writing>,
    /// A PDF may be transcribed by `datspin-scan text` (or `refolio text`).
    scans: bool,
}

fn tasks(root: &Path) -> Result<Vec<Task>, String> {
    let mut found: Vec<_> = templates::tree_with(&["ai"], Some(root), None, true)
        .into_iter()
        .filter(|(rel, _)| rel.ends_with(".md") && !rel.contains('/'))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    for (rel, bytes) in found {
        let text = String::from_utf8(bytes).map_err(|_| "a task that is not UTF-8")?;
        let (meta, body) = md::split_front_matter(&decode_text(text.as_bytes()));
        let name = rel.trim_end_matches(".md").to_string();
        let word = |key: &str| match meta.get(key).filter(|v| py_truthy(v)) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err("a list where a task takes one value"),
        };
        let asked: Vec<&str> = match meta.get("input") {
            Some(Value::String(s)) => vec![s],
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        let known = ["text", "pdf", "image", "pdf-pages"];
        let mut inputs: Vec<&str> = asked.iter().filter_map(|a| known.into_iter().find(|k| k == a)).collect();
        if inputs.is_empty() {
            inputs.push("text");
        }
        let lower = |v: Option<String>| py_strip(&v.unwrap_or_default()).to_lowercase();
        let at = |dir: &Path| dir.join("ai").join(&rel).is_file();
        out.push(Task {
            title: word("title")?.unwrap_or_else(|| name.clone()),
            inputs,
            output: word("output")?.unwrap_or_else(|| "notes/ai/{name}.{task}.md".into()),
            prompt: py_strip(&body).to_string(),
            layer: if at(&root.join("templates")) {
                "project"
            } else if templates::user_templates_dir().is_some_and(|d| at(&d)) {
                "user"
            } else {
                "bundled"
            },
            writing: match lower(word("writing")?).as_str() {
                "rules" => Some(Writing::Rules),
                "revise" => Some(Writing::Passes),
                _ => None,
            },
            // (`refolio: text`: as it was written before datspin-scan)
            scans: lower(word("scans")?) == "text" || lower(word("refolio")?) == "text",
            name,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------- where the AI is

/// `scheme://host[:port][/path]` in plain letters. Anything else (a user name, odd characters) could be
/// read as another host than the one asked for permission, so it is not taken here.
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(?i:https?)://(\[[0-9A-Fa-f:.]+\]|[A-Za-z0-9._-]+)(?::[0-9]{1,5})?((?:/[A-Za-z0-9._~%+-]*)*)\z")
        .unwrap()
});

struct Endpoint {
    url: String,
    host: String,
    model: String,
    timeout: u64,
    key: Option<String>,
    allow: Vec<String>,
}

impl Endpoint {
    fn new(url: &str, model: String, timeout: u64, key: Option<String>, allow: Vec<String>) -> Result<Self, String> {
        let m = ADDRESS.captures(url).ok_or("an AI address this octavo does not read")?;
        let host = m[1].trim_matches(['[', ']']).to_lowercase();
        // a header cannot hold it; said without the key itself
        if key.as_ref().is_some_and(|k| !k.bytes().all(|b| (0x21..0x7f).contains(&b))) {
            return Err("odd characters in OCTAVO_AI_KEY".into());
        }
        Ok(Self { url: url.trim_end_matches('/').to_string(), host, model, timeout, key, allow })
    }

    /// Whether the AI is on this machine, or on a host the user listed in `ai_allow`.
    fn local(&self) -> bool {
        self.host == "localhost"
            || self.allow.iter().any(|a| a.to_lowercase() == self.host)
            || self.host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }
}

/// The settings and where each comes from (`env`, `config`, `file`, `default`).
struct Settings {
    url: (Option<String>, Option<&'static str>),
    model: (Option<String>, Option<&'static str>),
    timeout: (u64, &'static str),
    allow: (Vec<String>, Option<&'static str>),
}

impl Settings {
    fn sources(&self) -> [(&'static str, Option<&'static str>); 4] {
        [("url", self.url.1), ("model", self.model.1), ("timeout", Some(self.timeout.1)), ("allow", self.allow.1)]
    }
}

/// The environment first, then octavo.toml, then the file shared with Priorwork and Refolio.
fn settings(cfg: &Config, lang: &str) -> Result<Settings, String> {
    let shared = read_shared_env(lang);
    let text = |key: &str| match cfg.values.get(key).filter(|v| py_truthy(v)) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{key} is not text")),
    };
    let find = |var: &str, key: &str, name: &str| -> Result<_, String> {
        if let Some(v) = env::var(var).ok().filter(|v| !v.is_empty()) {
            return Ok((Some(v), Some("env")));
        }
        if let Some(v) = text(key)? {
            return Ok((Some(v), Some("config")));
        }
        Ok(match shared.get(name).filter(|v| !v.is_empty()) {
            Some(v) => (Some(v.clone()), Some("file")),
            None => (None, None),
        })
    };
    let written = cfg.explicit.contains("ai_timeout");
    let in_file = shared.get("AI_TIMEOUT").and_then(|v| py_strip(v).parse::<u64>().ok()).filter(|n| *n > 0);
    let timeout = match in_file {
        Some(n) if !written => (n, "file"),
        _ => {
            let n = cfg.values.get("ai_timeout").and_then(Value::as_u64).filter(|n| *n > 0).ok_or("ai_timeout")?;
            (n, if written { "config" } else { "default" })
        }
    };
    // the hosts that count as this machine come from one place only: adding them up would widen where
    // private files may go
    let allow = match cfg.values.get("ai_allow").filter(|v| py_truthy(v)) {
        Some(Value::Array(a)) => {
            let hosts: Option<Vec<String>> = a.iter().map(|h| h.as_str().map(str::to_string)).collect();
            (hosts.ok_or("ai_allow")?, Some("config"))
        }
        Some(_) => return Err("ai_allow is not a list".into()),
        None => match shared.get("AI_ALLOW").filter(|v| !py_strip(v).is_empty()) {
            Some(v) => {
                let hosts = v.split(',').map(py_strip).filter(|h| !h.is_empty()).map(str::to_string).collect();
                (hosts, Some("file"))
            }
            None => (Vec::new(), None),
        },
    };
    Ok(Settings {
        url: find("OCTAVO_AI_URL", "ai_url", "AI_URL")?,
        model: find("OCTAVO_AI_MODEL", "ai_model", "AI_MODEL")?,
        timeout,
        allow,
    })
}

fn endpoint(got: &Settings, lang: &str) -> Result<Endpoint, Stop> {
    let path = shared_env_path().to_string_lossy().into_owned();
    let none = |why: &str| Stop::Ai(AiError(tr_pairs(why, lang, &[("path", &path)])));
    let url = got.url.0.as_deref().ok_or_else(|| {
        none(
            "no AI is set: write ai_url (and ai_model) in octavo.toml, or AI_URL (and AI_MODEL) in {path}, or set OCTAVO_AI_URL (for example http://localhost:11434/v1 for Ollama)",
        )
    })?;
    let model = got.model.0.clone().ok_or_else(|| {
        none("no AI model is set: write ai_model in octavo.toml, or AI_MODEL in {path}, or set OCTAVO_AI_MODEL")
    })?;
    let key = env::var("OCTAVO_AI_KEY").ok().filter(|k| !k.is_empty());
    Endpoint::new(url, model, got.timeout.0, key, got.allow.0.clone()).map_err(Stop::Python)
}

// ---------------------------------------------------------------- asking

/// The certificates the machine trusts (an institution's own among them), as Python takes them; else
/// the ones built in.
fn roots() -> Option<ureq::tls::RootCerts> {
    let given = env::var_os("SSL_CERT_FILE").map(PathBuf::from);
    let usual = [
        "/etc/ssl/certs/ca-certificates.crt",
        "/etc/pki/tls/certs/ca-bundle.crt",
        "/etc/ssl/ca-bundle.pem",
        "/etc/ssl/cert.pem",
    ];
    let pem = given.into_iter().chain(usual.map(PathBuf::from)).find_map(|p| fs::read(p).ok())?;
    let certs: Vec<_> = ureq::tls::parse_pem(&pem)
        .filter_map(|item| match item {
            Ok(ureq::tls::PemItem::Certificate(c)) => Some(c),
            _ => None,
        })
        .collect();
    (!certs.is_empty()).then(|| ureq::tls::RootCerts::new_with_certs(&certs))
}

/// The variable naming the proxy for this address, and its value, as Python's urllib finds them (small
/// letters first), with `all_proxy` for either kind.
fn proxy_setting(https: bool, get: impl Fn(&str) -> Option<String>) -> Option<(String, String)> {
    let own = if https { "https_proxy" } else { "http_proxy" };
    [own, "all_proxy"]
        .iter()
        .flat_map(|n| [n.to_string(), n.to_uppercase()])
        .find_map(|n| get(&n).filter(|v| !v.trim().is_empty()).map(|v| (n, v)))
}

/// Whether `no_proxy` leaves this host out: `*`, the host, or a domain it is in.
fn past_proxy(host: &str, no_proxy: &str) -> bool {
    no_proxy.split(',').map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty()).any(|n| {
        let n = n.rsplit_once(':').filter(|(h, p)| !h.contains(':') && p.parse::<u16>().is_ok()).map_or(n.as_str(), |(h, _)| h);
        let n = n.trim_start_matches("*.").trim_start_matches('.');
        n == "*" || n == host || host.strip_suffix(n).is_some_and(|rest| rest.ends_with('.'))
    })
}

/// The proxy to go through. An AI that may be sent private files (this machine, or a host in `ai_allow`)
/// is reached directly: a proxy is one more machine that would read them.
fn proxy(ep: &Endpoint, lang: &str) -> Result<Option<ureq::Proxy>, AiError> {
    let get = |n: &str| env::var(n).ok();
    if ep.local() {
        return Ok(None);
    }
    let Some((name, value)) = proxy_setting(ep.url.to_lowercase().starts_with("https"), get) else { return Ok(None) };
    if get("no_proxy").or_else(|| get("NO_PROXY")).is_some_and(|n| past_proxy(&ep.host, &n)) {
        return Ok(None);
    }
    match ureq::Proxy::new(value.trim()) {
        Ok(p) if matches!(p.protocol(), ureq::ProxyProtocol::Http | ureq::ProxyProtocol::Https) => Ok(Some(p)),
        // its value may hold a password, so it is not shown
        _ => Err(AiError(tr_pairs(
            "the proxy in {name} is not one Octavo can go through (http://host:port); no_proxy leaves an address out",
            lang,
            &[("name", &name)],
        ))),
    }
}

/// The number of "no such host" (EAI_NONAME), which differs between systems.
pub(crate) const NO_HOST: i32 = if cfg!(target_os = "macos") { 8 } else { -2 };

/// Why a connection failed, as Python words it where the two can be matched.
fn reason(e: &ureq::Error) -> String {
    let io = |e: &std::io::Error| {
        let text = e.to_string();
        match e.raw_os_error() {
            Some(n) => format!("[Errno {n}] {}", text.trim_end_matches(&format!(" (os error {n})"))),
            None => match text.strip_prefix("failed to lookup address information: ") {
                Some(why) => format!("[Errno {NO_HOST}] {why}"),
                None => text,
            },
        }
    };
    match e {
        ureq::Error::Io(e) => io(e),
        ureq::Error::Timeout(_) => "timed out".into(),
        ureq::Error::HostNotFound => format!("[Errno {NO_HOST}] Name or service not known"),
        e => e.to_string(),
    }
}

/// `GET` (no body) or `POST`; the answer's JSON. A redirection is not followed: the address was judged
/// (this machine or not), another one was not.
fn send(ep: &Endpoint, path: &str, body: Option<&Value>, lang: &str) -> Result<Value, AiError> {
    // ring as the process's crypto provider (an Err only says one is installed already)
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let wait = Some(Duration::from_secs(ep.timeout));
    let mut agent = ureq::Agent::config_builder()
        .timeout_connect(wait)
        .timeout_per_read(wait)
        .timeout_per_write(wait)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .proxy(proxy(ep, lang)?);
    if let Some(certs) = Some(()).filter(|()| ep.url.to_lowercase().starts_with("https")).and_then(|()| roots()) {
        agent = agent.tls_config(ureq::tls::TlsConfig::builder().root_certs(certs).build());
    }
    let agent: ureq::Agent = agent.build().into();
    let url = format!("{}{path}", ep.url);
    let agent_name = format!("octavo/{}", crate::VERSION);
    let bearer = ep.key.as_ref().map(|k| format!("Bearer {k}"));
    let answer = match body {
        None => {
            let mut req = agent.get(&url).header("User-Agent", &agent_name);
            if let Some(b) = &bearer {
                req = req.header("Authorization", b);
            }
            req.call()
        }
        Some(body) => {
            let mut req =
                agent.post(&url).header("User-Agent", &agent_name).header("Content-Type", "application/json");
            if let Some(b) = &bearer {
                req = req.header("Authorization", b);
            }
            req.send(py_json_dumps_ascii(body))
        }
    };
    let unreachable = |e: &ureq::Error| {
        let slots = [("url", ep.url.as_str()), ("reason", &reason(e))];
        AiError(tr_pairs("could not reach the AI at {url} ({reason}) — is the server running?", lang, &slots))
    };
    let mut answer = answer.map_err(|e| unreachable(&e))?;
    let status = answer.status();
    let bytes = answer.body_mut().with_config().limit(1 << 30).read_to_vec().map_err(|e| unreachable(&e))?;
    let text = String::from_utf8_lossy(&bytes);
    if !status.is_success() {
        let detail: String = text.chars().take(300).collect();
        let detail = match py_strip(&detail) {
            "" => status.canonical_reason().unwrap_or_default(),
            said => said,
        };
        let slots = [("url", ep.url.as_str()), ("code", status.as_str()), ("detail", detail)];
        return Err(AiError(tr_pairs("the AI at {url} answered {code}: {detail}", lang, &slots)));
    }
    serde_json::from_str(&text)
        .map_err(|_| AiError(tr_pairs("the AI at {url} did not answer in JSON", lang, &[("url", &ep.url)])))
}

/// One question; the text of the answer.
fn ask(ep: &Endpoint, prompt: &str, content: Value, lang: &str) -> Result<String, AiError> {
    let body = json!({
        "model": ep.model, "stream": false,
        "messages": [{"role": "system", "content": prompt}, {"role": "user", "content": content}],
    });
    let got = send(ep, "/chat/completions", Some(&body), lang)?;
    match got.pointer("/choices/0/message/content") {
        Some(answer) => Ok(py_strip(&py_str(answer)).to_string()),
        None => Err(AiError(tr_pairs("the AI at {url} answered without a message", lang, &[("url", &ep.url)]))),
    }
}

fn image(mime: &str, bytes: &[u8]) -> Value {
    json!([{"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{}", base64(bytes))}}])
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - part.len()));
        for i in 0..4 {
            out.push(if i <= part.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

// ---------------------------------------------------------------- what is sent, and where the answer goes

struct Job<'a> {
    task: &'a Task,
    source: PathBuf,
    kind: &'static str,
    text: Option<String>,
    /// The questions of a task that goes pass by pass: (title, text).
    passes: Vec<(String, String)>,
    lines: Option<(usize, usize)>,
    section: Option<String>,
    output: PathBuf,
    private: bool,
    /// A PDF without a text layer: `datspin-scan text` reads it first.
    scan: bool,
}

fn resolve(p: &Path) -> Result<PathBuf, Stop> {
    py_resolve(p).map_err(|_| Stop::Python("a path that cannot be resolved".into()))
}

fn private_folders(cfg: &Config) -> Result<Vec<String>, Stop> {
    match cfg.values.get("ai_private").filter(|v| py_truthy(v)) {
        None => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|p| p.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Stop::Python("ai_private".into())),
        Some(_) => Err(Stop::Python("ai_private is not a list".into())),
    }
}

fn is_private(cfg: &Config, path: &Path) -> Result<bool, Stop> {
    let full = resolve(path)?;
    let Ok(rel) = full.strip_prefix(resolve(&cfg.root)?) else {
        return Ok(false);
    };
    let rel = rel.to_string_lossy().replace('\\', "/");
    Ok(private_folders(cfg)?.iter().any(|p| {
        let p = p.replace('\\', "/");
        let p = p.trim_matches('/');
        rel == p || rel.starts_with(&format!("{p}/"))
    }))
}

fn image_type(path: &Path) -> Option<&'static str> {
    let ext = name_of(path)[py_stem(path).len()..].to_lowercase();
    Some(match ext.as_str() {
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".webp" => "image/webp",
        ".gif" => "image/gif",
        _ => return None,
    })
}

fn kind_of(task: &Task, path: &Path, lang: &str) -> Result<&'static str, AiError> {
    let takes = |kind: &'static str| task.inputs.contains(&kind).then_some(kind);
    let is_pdf = name_of(path)[py_stem(path).len()..].to_lowercase() == ".pdf";
    let (kind, refused) = if image_type(path).is_some() {
        (takes("image"), "the task {task} does not take images (it takes: {kinds})")
    } else if is_pdf {
        (takes("pdf").or_else(|| takes("pdf-pages")), "the task {task} does not take PDFs (it takes: {kinds})")
    } else {
        (takes("text"), "the task {task} does not take text files (it takes: {kinds})")
    };
    let slots = [("task", task.name.as_str()), ("kinds", &task.inputs.join(", "))];
    kind.ok_or_else(|| AiError(tr_pairs(refused, lang, &slots)))
}

fn no_text(path: &Path, lang: &str) -> AiError {
    let why = "{file} has no text to read (a scan? transcribe it with the ocr task first, or install datspin-scan, which comes with Datspin PDF)";
    AiError(tr_pairs(why, lang, &[("file", &name_of(path))]))
}

/// The text layer of a PDF; `None`: it has none, and there is a reader of scans.
fn pdf_text(path: &Path, lang: &str) -> Result<Option<String>, AiError> {
    let reader = Reader::find().is_some();
    let Some(tool) = which("pdftotext") else {
        let why = "reading a PDF needs pdftotext (poppler-utils / poppler)";
        return if reader { Ok(None) } else { Err(AiError(tr(why, lang).into())) };
    };
    let out = ProcessCommand::new(tool).args(["-enc", "UTF-8", "-layout"]).arg(path).arg("-").output();
    let text = match &out {
        Ok(r) if r.status.success() => py_strip(&String::from_utf8_lossy(&r.stdout)).to_string(),
        _ => String::new(),
    };
    match text.is_empty() {
        false => Ok(Some(text)),
        true if reader => Ok(None),
        true => Err(no_text(path, lang)),
    }
}

fn output_path(cfg: &Config, task: &Task, source: &Path, section: Option<&str>) -> Result<PathBuf, Stop> {
    let full = resolve(source)?;
    let folder = full.parent().unwrap_or(&full);
    let rel_dir = match folder.strip_prefix(resolve(&cfg.root)?) {
        Ok(rel) if rel.as_os_str().is_empty() => ".".to_string(),
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => folder.to_string_lossy().replace('\\', "/"),
    };
    let name = py_stem(source) + &section.map(|s| format!(".{s}")).unwrap_or_default();
    let p = task.output.replace("{dir}", &rel_dir).replace("{name}", &name).replace("{task}", &task.name);
    resolve(&cfg.root.join(p))
}

struct Asked<'a> {
    lines: Option<(usize, usize)>,
    section: Option<&'a str>,
    out: Option<&'a str>,
    force: bool,
}

/// Gather what is sent, without sending it.
fn prepare<'a>(cfg: &Config, task: &'a Task, source: PathBuf, asked: &Asked, lang: &str) -> Result<Job<'a>, Stop> {
    let say = |why: &str, slots: &[(&str, &str)]| Stop::Ai(AiError(tr_pairs(why, lang, slots)));
    if !source.is_file() {
        return Err(say("no such file: {file}", &[("file", &source.to_string_lossy())]));
    }
    let kind = kind_of(task, &source, lang)?;
    let full = resolve(&source)?;
    let mut manuscripts = Vec::new();
    for d in &cfg.documents {
        for p in std::iter::once(&d.src).chain(&d.appendix) {
            manuscripts.push(resolve(p)?);
        }
    }
    let mut text = None;
    let mut passes = Vec::new();
    let mut scan = false;
    if kind == "text" {
        let bytes = fs::read(&source).map_err(|e| Stop::Python(e.to_string()))?;
        let whole = decode_text(&bytes);
        // the lines of the manuscript that are sent, for the rules that go with them
        let mut of_manuscript = asked.lines;
        text = Some(if let Some(key) = asked.section {
            let found = translation::sections(&whole, false, lang).map_err(Stop::Python)?;
            let Some(part) = found.iter().rfind(|s| s.key == key) else {
                let mut keys: Vec<&str> = Vec::new();
                for s in &found {
                    if !keys.contains(&s.key.as_str()) {
                        keys.push(&s.key);
                    }
                }
                let keys = if keys.is_empty() { tr("none", lang).to_string() } else { keys.join(", ") };
                return Err(say(
                    "no section {key} in {file} (sections: {keys})",
                    &[("key", key), ("file", &cfg.rel(&source)), ("keys", &keys)],
                ));
            };
            of_manuscript = Some((part.line, part.line + part.text.matches('\n').count()));
            part.text.clone()
        } else if let Some((a, b)) = asked.lines {
            whole.split('\n').take(b).skip(a - 1).collect::<Vec<_>>().join("\n")
        } else {
            whole
        });
        if let Some(how) = task.writing
            && let Some(doc) = writing::doc_for_file(cfg, &source).map_err(Stop::Python)?
        {
            let got = revise::for_ai(cfg, doc.clone(), &cfg.rel(&source), of_manuscript, how == Writing::Passes, lang);
            match got.map_err(Stop::Python)? {
                revise::ForAi::Passes(p) => passes = p,
                revise::ForAi::Rules(rules) if !rules.is_empty() => {
                    text = text.map(|t| format!("{rules}\n# {}\n\n{t}", tr("Text", lang)));
                }
                revise::ForAi::Rules(_) => {}
            }
        }
    } else if kind == "pdf" {
        text = pdf_text(&source, lang)?;
        scan = text.is_none();
    }
    let output = match asked.out {
        Some(out) => resolve(Path::new(out))?,
        None => output_path(cfg, task, &source, asked.section)?,
    };
    let shown = cfg.rel(&output);
    if manuscripts.contains(&output) || output == full {
        let why = "{file} is a manuscript (or the file sent); octavo ai never writes over it";
        return Err(say(why, &[("file", &shown)]));
    }
    if output.is_file() && !asked.force {
        let there = fs::read(&output).map_err(|e| Stop::Python(e.to_string()))?;
        if !there.starts_with(MARK.as_bytes()) {
            let why = "{file} is already there and octavo ai did not write it — pass --out, or --force to replace it";
            return Err(say(why, &[("file", &shown)]));
        }
    }
    let private = is_private(cfg, &source)?;
    let section = asked.section.map(str::to_string);
    Ok(Job { task, source, kind, text, passes, lines: asked.lines, section, output, private, scan })
}

// ---------------------------------------------------------------- scans (a PDF without a text layer)

/// What reads a scan: datspin-scan, which sends nothing anywhere; else Refolio, which came before it and can use an AI.
pub(crate) struct Reader {
    pub(crate) exe: PathBuf,
    pub(crate) name: &'static str,
}

const DATSPIN: &str = "datspin-scan";
const REFOLIO: &str = "refolio";

impl Reader {
    pub(crate) fn find() -> Option<Reader> {
        let datspin = which(DATSPIN).or_else(|| datspin_places().into_iter().find(|p| p.is_file()));
        datspin.map(|exe| Reader { exe, name: DATSPIN }).or_else(|| which(REFOLIO).map(|exe| Reader { exe, name: REFOLIO }))
    }
}

/// Where Datspin PDF puts it, when it is not in the PATH. None when the tests say so.
fn datspin_places() -> Vec<PathBuf> {
    if std::env::var_os("OCTAVO_DATSPIN_PLACES").is_some_and(|v| v == "off") {
        return Vec::new();
    }
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| Path::new(&d).join("Datspin PDF").join("datspin-scan.exe")).into_iter().collect()
    } else if cfg!(target_os = "macos") {
        let app = "Applications/Datspin PDF.app/Contents/MacOS/datspin-scan";
        let home = std::env::var_os("HOME").map(|h| Path::new(&h).join(app));
        std::iter::once(Path::new("/").join(app)).chain(home).collect()
    } else {
        vec![PathBuf::from("/usr/bin/datspin-scan")]
    }
}

enum Scan {
    /// The text, and `engine count, …`.
    Read(String, String),
    /// datspin-scan alone: these pages have no words of their own, and no OCR is installed to read them.
    Without(Vec<u64>),
    /// An old refolio, without the `text` command.
    NoTextCommand,
}

/// Which engine to ask for. `None`: this file goes to the AI elsewhere page by page. A private file, or one whose text
/// Octavo itself sends on, is read without any AI when the AI is elsewhere.
fn engine_for(reader: &Reader, job: &Job, ep: Option<&Endpoint>) -> Option<&'static str> {
    match ep {
        Some(ep) if !ep.local() => (job.private || job.scan).then_some(if reader.name == DATSPIN { "auto" } else { "ndlocr" }),
        _ => Some("auto"),
    }
}

/// `text --json` of the reader. Refolio is told of the AI, and only of one on this machine.
fn read_scan(
    reader: &Reader,
    path: &Path,
    ep: Option<&Endpoint>,
    engine: &str,
    say: &dyn Fn(&str),
    lang: &str,
) -> Result<Scan, AiError> {
    let failed = |why: &str| {
        let slots = [("tool", reader.name), ("file", &name_of(path)), ("why", why)];
        AiError(tr_pairs("{tool} could not read {file}: {why}", lang, &slots))
    };
    let mut cmd = ProcessCommand::new(&reader.exe);
    cmd.arg("text").arg(path).args(["--json", "--engine", engine]);
    if let Some(ep) = ep.filter(|_| reader.name == REFOLIO && engine == "auto") {
        cmd.args(["--ai-url", &ep.url, "--ai-model", &ep.model, "--ai-allow", &ep.allow.join(",")]);
        cmd.env("REFOLIO_AI_TIMEOUT", ep.timeout.to_string());
    }
    let mut child =
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| failed(&e.to_string()))?;
    let (out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let err = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err.read_to_end(&mut buf);
        buf
    });
    let (mut result, mut error) = (None, None);
    let mut without: Vec<u64> = Vec::new();
    for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
        let Ok(Value::Object(got)) = serde_json::from_str(&String::from_utf8_lossy(&line)) else {
            continue;
        };
        let part = |k: &str| got.get(k).map_or_else(|| "None".to_string(), py_str);
        match got.get("event").and_then(Value::as_str) {
            Some("progress") => {
                let stage = got.get("stage").map(py_str).unwrap_or_default();
                let slots = [("tool", reader.name.to_string()), ("done", part("done")), ("total", part("total")), ("stage", stage)];
                let slots = slots.each_ref().map(|(k, v)| (*k, v.as_str()));
                say(&tr_pairs("{tool}: {done} of {total} ({stage})", lang, &slots));
            }
            Some("result") => result = Some(got),
            Some("error") => {
                let pages = got.get("without_text").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64);
                without = pages.collect();
                error = Some(got.get("message").filter(|m| py_truthy(m)).map(py_str).unwrap_or_default());
            }
            _ => {}
        }
    }
    let code = child.wait().ok().and_then(|s| s.code());
    let err = decode_text(&err.join().unwrap_or_default());
    if let Some(got) = result.filter(|_| code == Some(0)) {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for engine in got.get("engines").and_then(Value::as_object).into_iter().flat_map(Map::values).map(py_str) {
            match counts.iter_mut().find(|(e, _)| *e == engine) {
                Some((_, n)) => *n += 1,
                None => counts.push((engine, 1)),
            }
        }
        let engines = counts.iter().map(|(e, n)| format!("{e} {n}")).collect::<Vec<_>>().join(", ");
        return Ok(Scan::Read(got.get("text").filter(|t| py_truthy(t)).map(py_str).unwrap_or_default(), engines));
    }
    if !without.is_empty() {
        return Ok(Scan::Without(without));
    }
    if let Some(why) = error.filter(|e| !e.is_empty()) {
        return Err(failed(&why));
    }
    if code == Some(2) && err.contains("invalid choice") {
        return Ok(Scan::NoTextCommand);
    }
    let last = py_strip(&err).lines().last().map(str::to_string);
    Err(failed(&last.unwrap_or_else(|| code.unwrap_or(1).to_string())))
}

/// Pages of a PDF as PNGs, in order: all of them, or `only` these.
fn pdf_pages(path: &Path, only: &[u64], lang: &str) -> Result<Vec<Vec<u8>>, AiError> {
    let datspin = || Reader::find().filter(|r| r.name == DATSPIN);
    let (tool, datspin) = match which("pdftoppm") {
        Some(tool) if only.is_empty() => (tool, false),
        poppler => match (datspin(), poppler) {
            (Some(r), _) => (r.exe, true),
            (None, Some(tool)) => (tool, false),
            (None, None) => {
                let why = "reading the pages of a PDF needs pdftoppm (poppler-utils / poppler) or datspin-scan (Datspin PDF)";
                return Err(AiError(tr(why, lang).to_string()));
            }
        },
    };
    let dir = Holder::new("octavo-pages-").map_err(|e| e.to_string())?;
    let mut cmd = ProcessCommand::new(tool);
    if datspin {
        cmd.arg("pictures").arg(path).arg(&dir.0).arg("--json");
        if !only.is_empty() {
            cmd.args(["--pages", &only.iter().map(u64::to_string).collect::<Vec<_>>().join(",")]);
        }
    } else {
        cmd.args(["-r", "150", "-png"]).arg(path).arg(dir.0.join("page"));
    }
    if !cmd.output().is_ok_and(|r| r.status.success()) {
        let tool = if datspin { DATSPIN } else { "pdftoppm" };
        return Err(AiError(tr_pairs("{tool} could not read {file}", lang, &[("tool", tool), ("file", &name_of(path))])));
    }
    let mut pages: Vec<(u64, PathBuf)> = Vec::new();
    for entry in fs::read_dir(&dir.0).map_err(|e| e.to_string())?.filter_map(Result::ok) {
        let name = name_of(&entry.path());
        if name.starts_with("page") && name.ends_with(".png") {
            let digits: String = name.chars().filter(char::is_ascii_digit).collect();
            pages.push((digits.parse().unwrap_or(0), entry.path()));
        }
    }
    pages.sort();
    Ok(pages.iter().map(|(_, p)| fs::read(p)).collect::<Result<_, _>>().map_err(|e| e.to_string())?)
}

// ---------------------------------------------------------------- running a task

/// A file in a private folder goes only to an AI on this machine.
fn may_send(cfg: &Config, job: &Job, ep: &Endpoint, lang: &str) -> Result<(), AiError> {
    if job.private && !ep.local() {
        let folders = private_folders(cfg).unwrap_or_default().join(", ");
        return Err(AiError(tr_pairs(
            "{file} is in {where}, which is sent only to an AI on this machine (localhost, or ai_allow); {url} is not",
            lang,
            &[("file", &name_of(&job.source)), ("where", &folders), ("url", &ep.url)],
        )));
    }
    Ok(())
}

/// Each of `pages` (their numbers and pictures) transcribed.
fn ask_pages(job: &Job, ep: &Endpoint, pages: &[(u64, Vec<u8>)], total: u64, say: &dyn Fn(&str), lang: &str) -> Result<Vec<(u64, String)>, AiError> {
    let mut out = Vec::new();
    for (n, png) in pages {
        let slots = slot_map(&[("n", Value::from(*n)), ("total", Value::from(total))]);
        say(&tr_slots("page {n} of {total}", lang, &slots));
        out.push((*n, ask(ep, &job.task.prompt, image("image/png", png), lang)?));
    }
    Ok(out)
}

/// The pages without words read by the AI on this machine, the others' own words between them.
fn fill_in(
    cfg: &Config,
    job: &Job,
    ep: &Endpoint,
    reader: &Reader,
    without: &[u64],
    say: &dyn Fn(&str),
    lang: &str,
) -> Result<(String, String), AiError> {
    may_send(cfg, job, ep, lang)?;
    let Scan::Read(text, _) = read_scan(reader, &job.source, None, "layer", say, lang)? else {
        return Err(no_text(&job.source, lang));
    };
    let mut pages = split_pages(&text);
    let pictures = pdf_pages(&job.source, without, lang)?;
    let slots = [("model", ep.model.as_str()), ("url", &ep.url), ("task", &job.task.name)];
    say(&tr_pairs("asking {model} at {url} ({task}) …", lang, &slots));
    let asked: Vec<(u64, Vec<u8>)> = without.iter().copied().zip(pictures).collect();
    let own = pages.len().saturating_sub(asked.len());
    for (n, answer) in ask_pages(job, ep, &asked, pages.len() as u64, say, lang)? {
        if let Some(page) = (n as usize).checked_sub(1).and_then(|n| pages.get_mut(n)) {
            *page = answer;
        }
    }
    let text = pages.iter().enumerate().map(|(n, t)| format!("=== page {} ===\n\n{}", n + 1, py_strip(t))).collect::<Vec<_>>();
    let who = if own > 0 { format!("{DATSPIN} (layer {own}), {}", ep.model) } else { ep.model.clone() };
    Ok((text.join("\n\n"), who))
}

/// The text of each page, of `=== page 1 ===` … as the readers write it.
fn split_pages(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        if line == format!("=== page {} ===", out.len() + 1) {
            out.push(String::new());
        } else if let Some(page) = out.last_mut() {
            page.push_str(line);
            page.push('\n');
        }
    }
    out
}

fn ask_ai(cfg: &Config, job: &Job, ep: &Endpoint, say: &dyn Fn(&str), lang: &str) -> Result<String, AiError> {
    may_send(cfg, job, ep, lang)?;
    let slots = [("model", ep.model.as_str()), ("url", &ep.url), ("task", &job.task.name)];
    say(&tr_pairs("asking {model} at {url} ({task}) …", lang, &slots));
    match job.kind {
        "image" => {
            let bytes = fs::read(&job.source).map_err(|e| e.to_string())?;
            ask(ep, &job.task.prompt, image(image_type(&job.source).unwrap_or("image/png"), &bytes), lang)
        }
        "pdf-pages" => {
            let pages: Vec<_> = (1..).zip(pdf_pages(&job.source, &[], lang)?).collect();
            let answers = ask_pages(job, ep, &pages, pages.len() as u64, say, lang)?;
            let parts: Vec<_> = answers.iter().map(|(n, answer)| format!("=== page {n} ===\n\n{answer}")).collect();
            Ok(parts.join("\n\n"))
        }
        _ if !job.passes.is_empty() => {
            let mut parts = Vec::new();
            for (n, (title, text)) in job.passes.iter().enumerate() {
                let slots = slot_map(&[("n", Value::from(n + 1)), ("total", Value::from(job.passes.len()))]);
                say(&tr_slots("pass {n} of {total}", lang, &slots));
                parts.push(format!("=== {title} ===\n\n{}", ask(ep, &job.task.prompt, Value::String(text.clone()), lang)?));
            }
            Ok(parts.join("\n\n"))
        }
        _ => ask(ep, &job.task.prompt, Value::String(job.text.clone().unwrap_or_default()), lang),
    }
}

/// Send, and write the answer to the job's file. Without an AI (`Err`: why there is none) a
/// transcription still works when the reader of scans can do it alone.
fn run_job(
    cfg: &Config,
    job: &mut Job,
    ep: Result<&Endpoint, AiError>,
    say: &dyn Fn(&str),
    lang: &str,
) -> Result<(), AiError> {
    let file = name_of(&job.source);
    let mut answer = None;
    let reader = Reader::find().filter(|_| job.scan || (job.kind == "pdf-pages" && job.task.scans));
    if let Some(reader) = &reader
        && let Some(engine) = engine_for(reader, job, ep.as_ref().ok().copied())
    {
        let slots = [("tool", reader.name), ("file", &file), ("engine", engine)];
        say(&tr_pairs("reading {file} with {tool} text ({engine}) …", lang, &slots));
        match read_scan(reader, &job.source, ep.as_ref().ok().copied(), engine, say, lang)? {
            Scan::Read(text, _) if job.scan => job.text = Some(text),
            Scan::Read(text, engines) => {
                answer = Some((text.trim_end_matches(is_py_ws).to_string(), format!("{} ({engines})", reader.name)));
            }
            Scan::Without(pages) => match &ep {
                Ok(ep) if ep.local() && !job.scan => answer = Some(fill_in(cfg, job, ep, reader, &pages, say, lang)?),
                _ => {
                    let pages = pages.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                    let why = "{file}: these pages have no words of their own: {pages}. Install Datspin PDF OCR, which reads them on this machine, or transcribe the file first with the ocr task and an AI on this machine";
                    return Err(AiError(tr_pairs(why, lang, &[("file", &file), ("pages", &pages)])));
                }
            },
            Scan::NoTextCommand if job.scan => {
                let why = "{file} has no text layer, and this refolio has no text command (Refolio 0.1.6 or later)";
                return Err(AiError(tr_pairs(why, lang, &[("file", &file)])));
            }
            Scan::NoTextCommand => {
                say(tr("this refolio has no text command (Refolio 0.1.6 or later); asking the AI page by page", lang));
            }
        }
    }
    if job.scan && job.text.is_none() {
        return Err(no_text(&job.source, lang));
    }
    let (answer, who) = match answer {
        Some(got) => got,
        None => {
            let ep = ep?;
            (ask_ai(cfg, job, ep, say, lang)?, ep.model.clone())
        }
    };
    let section = job.section.as_ref().map(|s| format!(" {s}")).unwrap_or_default();
    let lines = job.lines.map(|(a, b)| format!(" lines {a}-{b}")).unwrap_or_default();
    let text = format!(
        "{MARK}{} | {}{section}{lines} | {who} | {} -->\n\n{}\n",
        job.task.name,
        cfg.rel(&job.source),
        chrono::Local::now().format("%Y-%m-%dT%H:%M:%S"),
        answer.trim_end_matches(is_py_ws)
    );
    let made = job.output.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| write_text(&job.output, &text));
    made.map_err(|e| AiError(format!("{}: {e}", job.output.display())))
}

// ---------------------------------------------------------------- octavo ai

fn list(found: &[Task], json: bool, lang: &str) -> ExitCode {
    if json {
        let row = |t: &Task| {
            json!({"name": t.name, "title": t.title, "inputs": t.inputs, "output": t.output, "layer": t.layer})
        };
        println!("{}", py_json_dumps(&json!({"tasks": found.iter().map(row).collect::<Vec<_>>()})));
        return ExitCode::SUCCESS;
    }
    for t in found {
        println!("  {:<14} {:<34} {:<18} -> {}", t.name, t.title, t.inputs.join(", "), t.output);
    }
    println!("\n{}", tr("add one: octavo template copy ai/proofread.md, then rename and edit the copy", lang));
    ExitCode::SUCCESS
}

fn check(cfg: &Config, json: bool, lang: &str) -> Result<ExitCode, String> {
    let got = settings(cfg, lang)?;
    let folders = match private_folders(cfg) {
        Ok(f) => f.join(", "),
        Err(_) => return Err("ai_private".into()),
    };
    let sources: Map<String, Value> =
        got.sources().iter().map(|(k, v)| (k.to_string(), v.map_or(Value::Null, Value::from))).collect();
    let ep = match endpoint(&got, lang) {
        Ok(ep) => ep,
        Err(Stop::Python(why)) => return Err(why),
        Err(Stop::Ai(AiError(why))) => {
            let row = json!({"url": null, "model": null, "local": null, "ok": false, "models": [], "error": why,
                             "from": sources});
            println!("{}", if json { py_json_dumps(&row) } else { why });
            return Ok(ExitCode::from(1));
        }
    };
    let (mut models, mut error) = (Vec::new(), None);
    let answer = send(&ep, "/models", None, lang);
    let ok = answer.is_ok();
    match answer {
        Ok(got) => {
            let list = got.get("data").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object);
            models = list.map(|m| m.get("id").map_or_else(|| "None".into(), py_str)).collect();
            models.sort();
            if !models.is_empty() && !models.contains(&ep.model) {
                error = Some(tr_pairs("the server does not list the model {model}", lang, &[("model", &ep.model)]));
            }
        }
        Err(AiError(why)) => error = Some(why),
    }
    let code = ExitCode::from(u8::from(!ok || error.is_some()));
    if json {
        let row = json!({"url": ep.url, "model": ep.model, "local": ep.local(), "ok": ok, "models": models,
                         "error": error, "from": sources});
        println!("{}", py_json_dumps(&row));
        return Ok(code);
    }
    let place = if ep.local() {
        tr("this machine", lang).to_string()
    } else {
        tr_pairs("elsewhere (files in {paths} are not sent there)", lang, &[("paths", &folders)])
    };
    let slots = [("url", ep.url.as_str()), ("model", &ep.model), ("where", &place)];
    println!("{}", tr_pairs("AI: {url}, model {model} ({where})", lang, &slots));
    let from = got.sources().into_iter().filter_map(|(k, v)| Some(format!("{k} {}", source_label(v?, lang))));
    println!("  {}", tr_pairs("from: {list}", lang, &[("list", &from.collect::<Vec<_>>().join(", "))]));
    let answers = if ok { tr("it answers", lang) } else { "" };
    let sep = if ok && error.is_some() { "; " } else { "" };
    println!("  {answers}{sep}{}", error.unwrap_or_default());
    Ok(code)
}

fn run_task(cfg: &Config, found: &[Task], a: &Given, lang: &str) -> Result<ExitCode, String> {
    static LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A([0-9]+)-([0-9]+)\z").unwrap());
    let json = a.has("--json");
    let fail = |why: String| {
        if json {
            println!("{}", py_json_dumps(&json!({"ok": false, "error": why, "output": null})));
        } else {
            eprintln!("{why}");
        }
        Ok(ExitCode::from(1))
    };
    let given = |name: &str| a.value(name).filter(|v| !v.is_empty());
    let names = found.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", ");
    let word = |i: usize| a.positional.get(i).filter(|v| !v.is_empty());
    let (Some(task), Some(file)) = (word(1), word(2)) else {
        return fail(tr_pairs("octavo ai run <task> <file>; the tasks: {names}", lang, &[("names", &names)]));
    };
    let Some(task) = found.iter().find(|t| t.name == *task) else {
        let slots = [("task", task.as_str()), ("names", &names)];
        return fail(tr_pairs("no task called {task} (the tasks: {names})", lang, &slots));
    };
    let mut lines = None;
    if let Some(text) = given("--lines") {
        // full-width digits count as digits
        let half = |c: char| if ('０'..='９').contains(&c) { char::from(b'0' + (c as u32 - '０' as u32) as u8) } else { c };
        let text: String = py_strip(text).chars().map(half).collect();
        let m = LINES.captures(&text);
        let pair = m.and_then(|m| Some((m[1].parse::<usize>().ok()?, m[2].parse::<usize>().ok()?)));
        lines = pair.filter(|(from, to)| *from >= 1 && from <= to);
        if lines.is_none() {
            return fail(tr("--lines takes FROM-TO, such as 12-40", lang).to_string());
        }
    }
    let cwd = env::current_dir().map_err(|e| e.to_string())?;
    let source = cwd.join(py_path(file));
    let asked = Asked { lines, section: given("--section"), out: given("--out"), force: a.has("--force") };
    let mut job = match prepare(cfg, task, source, &asked, lang) {
        Ok(job) => job,
        Err(Stop::Python(why)) => return Err(why),
        Err(Stop::Ai(AiError(why))) => return fail(why),
    };
    let output = cfg.rel(&job.output);
    if a.has("--dry-run") {
        let slots = [("file", &cfg.rel(&job.source)[..]), ("kind", job.kind), ("task", &task.name), ("out", &output)];
        println!("{}", tr_pairs("would send {file} ({kind}) to the task {task} and write {out}", lang, &slots));
        if !job.passes.is_empty() {
            let titles = job.passes.iter().map(|(title, _)| title.as_str()).collect::<Vec<_>>().join("; ");
            let slots = slot_map(&[("n", Value::from(job.passes.len())), ("titles", Value::from(titles))]);
            println!("  {}", tr_slots("in {n} {n|pass|passes}: {titles}", lang, &slots));
        }
        return Ok(ExitCode::SUCCESS);
    }
    let ep = match settings(cfg, lang).map(|got| endpoint(&got, lang))? {
        Ok(ep) => Ok(ep),
        Err(Stop::Python(why)) => return Err(why),
        Err(Stop::Ai(none)) => Err(none),
    };
    let say = |line: &str| if json { eprintln!("{line}") } else { println!("{line}") };
    if let Err(AiError(why)) = run_job(cfg, &mut job, ep.as_ref().map_err(|e| AiError(e.0.clone())), &say, lang) {
        return fail(why);
    }
    if json {
        println!("{}", py_json_dumps(&json!({"ok": true, "error": null, "output": job.output.to_string_lossy()})));
    } else {
        println!("{}", tr_pairs("wrote {file}", lang, &[("file", &output)]));
    }
    Ok(ExitCode::SUCCESS)
}

/// `octavo ai [list|check|run TASK FILE]`.
pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = argparse::given(args)?;
    let action = a.positional.first().map_or("list", String::as_str);
    let cfg = load_config(a.config(), None)?;
    let lang = i18n::language();
    let found = tasks(&cfg.root)?;
    match action {
        "list" => Ok(list(&found, a.has("--json"), lang)),
        "check" => check(&cfg, a.has("--json"), lang),
        "run" => run_task(&cfg, &found, &a, lang),
        other => Err(format!("no such action: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proxy_of_an_address() {
        let env = |pairs: &'static [(&str, &str)]| {
            move |n: &str| pairs.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string())
        };
        let found = |https, pairs| proxy_setting(https, env(pairs)).map(|(n, _)| n);
        assert_eq!(found(true, &[("HTTPS_PROXY", "a"), ("https_proxy", "b"), ("all_proxy", "c")]).as_deref(), Some("https_proxy"));
        assert_eq!(found(true, &[("http_proxy", "a")]), None);
        assert_eq!(found(false, &[("http_proxy", " "), ("ALL_PROXY", "c")]).as_deref(), Some("ALL_PROXY"));
        for (host, list, past) in [
            ("ai.example.org", "example.org", true),
            ("ai.example.org", "localhost, .example.org:443", true),
            ("ai.example.org", "*", true),
            ("ai.example.org", "*.example.org", true),
            ("badexample.org", "example.org", false),
            ("ai.example.org", "", false),
        ] {
            assert_eq!(past_proxy(host, list), past, "{host} {list}");
        }
    }

    fn at(url: &str, allow: &[&str]) -> Result<bool, String> {
        Endpoint::new(url, "m".into(), 1, None, allow.iter().map(|s| s.to_string()).collect()).map(|ep| ep.local())
    }

    #[test]
    fn only_this_machine_and_the_allowed_hosts_are_local() {
        for url in ["http://localhost:11434/v1", "http://LOCALHOST/v1/", "http://127.0.0.1:1/v1", "http://127.9.9.9", "https://[::1]:8/v1"] {
            assert_eq!(at(url, &[]), Ok(true), "{url}");
        }
        for url in [
            "https://api.example.org/v1", "http://localhost.example.org/v1", "http://127.0.0.1.example.org", "http://127.1/v1",
            "http://10.0.0.1/v1", "http://[::2]/v1", "http://0.0.0.0/v1", "http://notlocalhost/v1",
        ] {
            assert_eq!(at(url, &[]), Ok(false), "{url}");
        }
        assert_eq!(at("http://gpu.lab:8000/v1", &["GPU.lab"]), Ok(true));
        assert_eq!(at("http://gpu.lab.example.org/v1", &["gpu.lab"]), Ok(false));
    }

    #[test]
    fn an_address_that_can_be_read_two_ways_is_not_taken() {
        for url in [
            "http://localhost@example.org/v1", "http://localhost:x@example.org/", "http://localhost\\@example.org/v1",
            "http://localhost#@example.org/", "http://localhost?x", "http:localhost", "localhost:11434", "ftp://localhost/",
            "http://localhost /v1", "http://[::1", "http://::1/v1", "http://ローカル/v1", "http://localhost\n/v1", "",
        ] {
            assert!(at(url, &[]).is_err(), "{url}");
        }
    }

    #[test]
    fn a_key_a_header_cannot_hold_is_refused_without_showing_it() {
        for key in ["se\ncret", "se cret", "秘密"] {
            let e = Endpoint::new("http://localhost/v1", "m".into(), 1, Some(key.into()), vec![]).err().unwrap();
            assert!(!e.contains(key));
        }
    }

    #[test]
    fn base64_as_python() {
        for (raw, want) in [("", ""), ("a", "YQ=="), ("ab", "YWI="), ("abc", "YWJj"), ("abcd", "YWJjZA==")] {
            assert_eq!(base64(raw.as_bytes()), want);
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xfe]), "+//+");
    }

    #[test]
    fn the_engine_asked_for() {
        let task = Task {
            name: "ocr".into(),
            title: "OCR".into(),
            inputs: vec!["pdf-pages"],
            output: "{dir}/{name}.md".into(),
            prompt: String::new(),
            layer: "bundled",
            writing: None,
            scans: true,
        };
        let make_job = |private, scan| Job {
            task: &task,
            source: PathBuf::from("scan.pdf"),
            kind: "pdf-pages",
            text: None,
            passes: Vec::new(),
            lines: None,
            section: None,
            output: PathBuf::from("scan.md"),
            private,
            scan,
        };
        let far = Endpoint::new("https://api.example.org/v1", "m".into(), 10, None, vec![]).unwrap();
        let local = Endpoint::new("http://127.0.0.1:11434/v1", "m".into(), 10, None, vec![]).unwrap();
        let of = |name| Reader { exe: PathBuf::from(name), name };
        for (name, alone) in [(REFOLIO, "ndlocr"), (DATSPIN, "auto")] {
            let r = of(name);
            assert_eq!(engine_for(&r, &make_job(true, false), Some(&far)), Some(alone));
            assert_eq!(engine_for(&r, &make_job(false, false), Some(&far)), None);
            assert_eq!(engine_for(&r, &make_job(false, true), Some(&far)), Some(alone));
            assert_eq!(engine_for(&r, &make_job(false, false), Some(&local)), Some("auto"));
            assert_eq!(engine_for(&r, &make_job(false, false), None), Some("auto"));
        }
    }

    #[test]
    fn the_pages_of_a_reader() {
        assert_eq!(split_pages("=== page 1 ===\n\na\n\n=== page 2 ===\n\n\n\n=== page 3 ===\n\n=== page 9 ===\n"),
                   ["\na\n\n", "\n\n\n", "\n=== page 9 ===\n"]);
    }
}
