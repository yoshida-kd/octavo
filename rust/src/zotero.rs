//! Reading Zotero for the .bib, ported from `octavo/zotero.py`: Better BibTeX or Zotero's local API on
//! this machine, else Zotero's web API. Sorting the main collection is in `zotero_tidy.rs`.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value, json};
use ureq::config::AutoHeaderValue;
use ureq::http;

use crate::cli_json::{py_json_dumps, tr_pairs};
use crate::prepare::preprocess::{py_strip, py_truthy};
use crate::pytext::{self, JsonError, dumps_ascii, errno_text, get_or, lstrip, repr, shown, text_of};
use crate::{i18n, sharedenv};

const PORT: u16 = 23119;
const TIMEOUT: u64 = 30;
/// Better BibTeX takes long over the first export of a large collection (it fills its cache).
const BBT_TIMEOUT: u64 = 120;
/// How often a busy or briefly absent server is asked again, and the longest wait between.
const RETRIES: u32 = 3;
const MAX_WAIT: f64 = 30.0;

pub fn t(en: &str, slots: &[(&str, &str)]) -> String {
    tr_pairs(en, i18n::language(), slots)
}

/// What can go wrong; the text is Python's.
#[derive(Debug)]
pub enum Fail {
    /// `ZoteroError`: told to the user as it is.
    Zotero(String),
    /// `WriteRefused`: the key may not write, so nothing more is tried.
    Refused(String),
    /// The server answered with an error.
    Http(u16),
    /// No answer.
    Net(String),
    /// An answer that is not JSON.
    Json(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::Zotero(s) | Fail::Refused(s) | Fail::Net(s) | Fail::Json(s) => f.write_str(s),
            Fail::Http(code) => {
                let why = http::StatusCode::from_u16(*code).ok().and_then(|c| c.canonical_reason()).unwrap_or("");
                write!(f, "HTTP Error {code}: {why}")
            }
        }
    }
}

type Res<T> = Result<T, Fail>;

// ---------------------------------------------------------------- where to connect

/// The address, which the tests replace with a mock server's. Only this machine's 127.0.0.1 is taken:
/// the key must not go anywhere else.
fn address(variable: &str, real: String) -> String {
    static MOCK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\Ahttp://127\.0\.0\.1:[0-9]+(/[A-Za-z0-9_-]+)*\z").unwrap());
    std::env::var(variable).ok().filter(|v| MOCK.is_match(v)).unwrap_or(real)
}

fn local(host: &str) -> String {
    address("OCTAVO_TEST_ZOTERO_LOCAL", format!("http://{host}:{PORT}"))
}

fn web() -> String {
    address("OCTAVO_TEST_ZOTERO_WEB", "https://api.zotero.org".into())
}

/// Windows as WSL2 sees it.
#[cfg(target_os = "linux")]
fn wsl_host_ip() -> Option<String> {
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").ok()?;
    if !release.to_lowercase().contains("microsoft") {
        return None;
    }
    let find = |re: &str, text: &str| Regex::new(re).unwrap().captures(text).map(|m| m[1].to_string());
    std::fs::read_to_string("/etc/resolv.conf")
        .ok()
        .and_then(|t| find(r"(?m)^nameserver\s+([\d.]+)", &t))
        .or_else(|| {
            let out = std::process::Command::new("ip").args(["route", "show", "default"]).output().ok()?;
            find(r"via\s+([\d.]+)", &String::from_utf8_lossy(&out.stdout))
        })
}

#[cfg(not(target_os = "linux"))]
fn wsl_host_ip() -> Option<String> {
    None
}

fn hosts() -> Vec<String> {
    [Some("127.0.0.1".to_string()), wsl_host_ip()].into_iter().flatten().collect()
}

// ---------------------------------------------------------------- requests

struct Answer {
    text: String,
    /// The `Total-Results` header, 0 without it.
    total: usize,
}

/// The text of a failure to get an answer, as urllib words it.
fn no_answer(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => {
            "<urlopen error timed out>".into()
        }
        ureq::Error::Timeout(_) => "timed out".into(),
        ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            "Remote end closed connection without response".into()
        }
        ureq::Error::Io(e) => format!("<urlopen error {}>", errno_text(e)),
        ureq::Error::HostNotFound => format!("<urlopen error [Errno {}] Name or service not known>", crate::ai::NO_HOST),
        other => format!("<urlopen error {other}>"),
    }
}

/// One request, asked again after a passing failure (busy, away for a moment, too slow).
fn send(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    timeout: u64,
    retries: u32,
) -> Res<Answer> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let limit = Some(Duration::from_secs(timeout));
    // with the key along, a redirect is followed on the same server only (see below)
    let keyed = headers.iter().any(|(k, _)| *k == "Zotero-API-Key");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(if keyed { 0 } else { 10 })
        .max_redirects_will_error(false)
        .user_agent(AutoHeaderValue::None)
        .accept(AutoHeaderValue::None)
        .timeout_resolve(limit)
        .timeout_connect(limit)
        .timeout_per_read(limit)
        .timeout_per_write(limit)
        .build()
        .into();
    let once = |url: &str| -> Result<(http::Response<ureq::Body>, String), String> {
        let mut req = http::Request::builder()
            .method(method)
            .uri(url)
            .header("Accept-Encoding", "identity")
            .header("Connection", "close")
            .header("User-Agent", concat!("octavo/", env!("CARGO_PKG_VERSION")));
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let run = match body {
            Some(b) => agent.run(req.body(b.to_string()).map_err(|e| e.to_string())?),
            None => agent.run(req.body(()).map_err(|e| e.to_string())?),
        };
        let mut resp = run.map_err(|e| no_answer(&e))?;
        let bytes =
            resp.body_mut().with_config().limit(1 << 30).read_to_vec().map_err(|e| no_answer(&e))?;
        Ok((resp, String::from_utf8_lossy(&bytes).into_owned()))
    };
    // `scheme://host:port`
    let origin = &url[..url.find("://").and_then(|i| Some(i + 3 + url[i + 3..].find('/')?)).unwrap_or(url.len())];
    let (mut attempt, mut hops, mut url) = (0, 0, url.to_string());
    loop {
        let header = |r: &http::Response<ureq::Body>, name: &str| {
            r.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string)
        };
        let (fail, wait) = match once(&url) {
            Ok((r, text)) if r.status().is_success() => {
                let total = header(&r, "Total-Results").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                return Ok(Answer { text, total });
            }
            Ok((r, _)) => {
                let code = r.status().as_u16();
                if matches!(code, 301 | 302 | 303 | 307 | 308) && method == "GET" && hops < 10 {
                    let to = header(&r, "Location").unwrap_or_default();
                    let to = if to.starts_with('/') && !to.starts_with("//") { format!("{origin}{to}") } else { to };
                    if to.strip_prefix(origin).is_some_and(|rest| rest.starts_with('/')) {
                        (url, hops) = (to, hops + 1);
                        continue;
                    }
                }
                if !matches!(code, 429 | 500 | 502 | 503 | 504) {
                    return Err(Fail::Http(code));
                }
                let told = ["Retry-After", "Backoff"]
                    .iter()
                    .find_map(|h| header(&r, h)?.trim().parse::<f64>().ok())
                    .filter(|s| !s.is_nan());
                (Fail::Http(code), told.unwrap_or(2.0).clamp(0.0, MAX_WAIT))
            }
            Err(why) => (Fail::Net(why), 2.0),
        };
        if attempt == retries {
            return Err(fail);
        }
        attempt += 1;
        std::thread::sleep(Duration::from_secs_f64(wait));
    }
}

fn get(url: &str, timeout: u64, retries: u32) -> Res<Answer> {
    send("GET", url, &[("Accept", "*/*")], None, timeout, retries)
}

fn parse(text: &str) -> Res<Value> {
    pytext::loads(text).map_err(|e| match e {
        JsonError::Python(why) => Fail::Json(why),
        JsonError::Unsupported => Fail::Json("not plain JSON".into()),
    })
}

fn rows(v: Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a,
        _ => Vec::new(),
    }
}

/// The first of these addresses that answers. One that is not there (404) means the next form is
/// tried; no answer at all would be the same for each, so it ends there.
fn first_answer(urls: &[String], timeout: u64) -> Res<String> {
    let mut last = String::new();
    for u in urls {
        match get(u, timeout, 1) {
            Ok(a) => return Ok(a.text),
            Err(e @ Fail::Http(_)) => last = format!("{u}: {e}"),
            Err(e) => return Err(Fail::Zotero(format!("{u}: {e}"))),
        }
    }
    Err(Fail::Zotero(last))
}

/// The host whose Zotero answers.
fn alive() -> Option<String> {
    hosts().into_iter().find(|h| get(&format!("{}/connector/ping", local(h)), 4, 0).is_ok())
}

/// `urllib.parse.quote`: everything but these, by its UTF-8 bytes.
fn quote(s: &str, keep: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || keep.as_bytes().contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn urlencode(params: &[(&str, String)]) -> String {
    let plus = |s: &str| quote(s, " ").replace(' ', "+");
    params.iter().map(|(k, v)| format!("{}={}", plus(k), plus(v))).collect::<Vec<_>>().join("&")
}

// ---------------------------------------------------------------- Better BibTeX

/// Where Better BibTeX exports a collection or the library: its versions differ, and a collection's
/// key finds one whose name has a slash.
fn bbt_urls(host: &str, kind: &str, name: &str, fmt: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for q in [name, key].iter().take(if key.is_empty() { 1 } else { 2 }).map(|q| quote(q, "/")) {
        for (form, lib) in [("export/", 1), ("", 1), ("export/", 0)] {
            out.push(format!("{}/better-bibtex/{form}{kind}?/{lib}/{q}.{fmt}", local(host)));
        }
    }
    out
}

fn bbt_available(host: &str) -> bool {
    get(&format!("{}/better-bibtex/cayw?probe=probe", local(host)), 5, 0).is_ok()
}

// ---------------------------------------------------------------- collections

/// A collection, at its place in the tree.
#[derive(Debug, Clone)]
pub struct Collection {
    pub key: String,
    pub name: String,
    pub parent: String,
    /// `parent / child`
    pub path: String,
    depth: usize,
    items: Value,
    pub version: Value,
}

fn api_collections(host: &str) -> Res<Vec<Value>> {
    let mut out = Vec::new();
    loop {
        let url = format!("{}/api/users/0/collections?limit=100&start={}", local(host), out.len());
        let chunk = rows(parse(&get(&url, TIMEOUT, 1)?.text)?);
        let n = chunk.len();
        out.extend(chunk);
        if n < 100 {
            return Ok(out);
        }
    }
}

/// The collections in Zotero's order (children right after their parent, by name), those in the
/// trash and all below them left out.
pub fn tree(raw: &[Value]) -> Vec<Collection> {
    let empty = Map::new();
    let mut all: Vec<Collection> = Vec::new();
    let mut trashed: HashSet<String> = HashSet::new();
    for c in raw.iter().filter_map(Value::as_object) {
        let key = text_of(c, "key");
        if key.is_empty() {
            continue;
        }
        let data = c.get("data").and_then(Value::as_object).unwrap_or(&empty);
        if data.get("deleted").is_some_and(py_truthy) {
            trashed.insert(key.into());
        }
        let col = Collection {
            key: key.into(),
            name: text_of(data, "name").into(),
            parent: text_of(data, "parentCollection").into(),
            path: String::new(),
            depth: 0,
            items: c.get("meta").and_then(|m| m.get("numItems")).cloned().unwrap_or(json!(0)),
            version: get_or(c, "version", get_or(data, "version", json!(0))),
        };
        match all.iter_mut().find(|x| x.key == key) {
            Some(old) => *old = col,
            None => all.push(col),
        }
    }
    let find = |k: &str| all.iter().find(|c| c.key == k);
    let gone = |c: &Collection| {
        let (mut at, mut seen) = (Some(c), HashSet::new());
        while let Some(x) = at {
            if trashed.contains(&x.key) {
                return true;
            }
            if !seen.insert(x.key.clone()) {
                return false;
            }
            at = find(&x.parent);
        }
        false
    };
    let kept: Vec<&Collection> = all.iter().filter(|c| !gone(c)).collect();

    fn walk(
        kept: &[&Collection],
        parent: &str,
        prefix: &str,
        depth: usize,
        above: &mut Vec<String>,
        out: &mut Vec<Collection>,
    ) {
        let home = |c: &Collection| if kept.iter().any(|x| x.key == c.parent) { c.parent.clone() } else { String::new() };
        let mut kids: Vec<&&Collection> = kept.iter().filter(|c| home(c) == parent).collect();
        kids.sort_by_key(|c| c.name.to_lowercase());
        for c in kids {
            if above.contains(&c.key) {
                continue;
            }
            let path = if prefix.is_empty() { c.name.clone() } else { format!("{prefix} / {}", c.name) };
            out.push(Collection { parent: parent.into(), path: path.clone(), depth, ..(**c).clone() });
            above.push(c.key.clone());
            walk(kept, &c.key, &path, depth + 1, above, out);
            above.pop();
        }
    }
    let mut out = Vec::new();
    walk(&kept, "", "", 0, &mut Vec::new(), &mut out);
    out
}

/// The one collection a path, a name or a key means.
pub fn resolve<'a>(name: &str, cols: &'a [Collection]) -> Res<&'a Collection> {
    let q = py_strip(name);
    let norm = |p: &str| p.split('/').map(|x| py_strip(x).to_lowercase()).collect::<Vec<_>>().join("/");
    let by = |test: &dyn Fn(&Collection) -> bool| cols.iter().filter(|c| test(c)).collect::<Vec<_>>();
    let mut hits = by(&|c| c.key == q);
    if hits.is_empty() {
        hits = by(&|c| norm(&c.path) == norm(q));
    }
    if hits.is_empty() {
        hits = by(&|c| py_strip(&c.name).to_lowercase() == q.to_lowercase());
    }
    let paths = |cs: &mut dyn Iterator<Item = &Collection>| cs.map(|c| c.path.clone()).collect::<Vec<_>>().join(", ");
    match hits[..] {
        [one] => Ok(one),
        [] => Err(Fail::Zotero(format!(
            "{}\n  {}",
            t("no collection called {name}.", &[("name", &repr(name))]),
            t("available: {names}", &[("names", &paths(&mut cols.iter()))])
        ))),
        _ => Err(Fail::Zotero(t(
            "more than one collection is called {name}; give the path (parent / child): {paths}",
            &[("name", &repr(name)), ("paths", &paths(&mut hits.iter().copied()))],
        ))),
    }
}

/// These collections and all below them, each once, in the tree's order.
pub fn targets<'a>(names: &[String], cols: &'a [Collection]) -> Res<Vec<&'a Collection>> {
    let mut keys: HashSet<&str> = HashSet::new();
    for name in names {
        let mut below = HashSet::from([resolve(name, cols)?.key.as_str()]);
        for c in cols {
            if below.contains(c.parent.as_str()) {
                below.insert(&c.key); // a parent comes before its children
            }
        }
        keys.extend(below);
    }
    Ok(cols.iter().filter(|c| keys.contains(c.key.as_str())).collect())
}

// ---------------------------------------------------------------- .bib text

static ENTRY_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@\w+\s*[{(]\s*([^,\s]+)\s*,").unwrap());
static NEXT_ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n@\w+\s*[{(]").unwrap());

/// The entries of a .bib text: (key, the entry up to the next one).
fn entries(text: &str) -> Vec<(&str, &str)> {
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some(m) = ENTRY_HEAD.captures_at(text, at) {
        let head = m.get(0).unwrap();
        at = NEXT_ENTRY.find_at(text, head.end()).map_or(text.len(), |n| n.start());
        out.push((m.get(1).unwrap().as_str(), &text[head.start()..at]));
    }
    out
}

/// Several .bib texts as one; of entries with one key the first stays.
fn merge_bib(texts: &[String]) -> String {
    let mut seen = HashSet::new();
    let kept: Vec<&str> = texts
        .iter()
        .flat_map(|text| entries(text))
        .filter(|(key, _)| seen.insert(*key))
        .map(|(_, entry)| py_strip(entry))
        .collect();
    joined(&kept)
}

fn joined<S: AsRef<str>>(entries: &[S]) -> String {
    let texts: Vec<&str> = entries.iter().map(AsRef::as_ref).collect();
    texts.join("\n\n") + if texts.is_empty() { "" } else { "\n" }
}

fn count_entries(text: &str) -> usize {
    let not_works = ["@comment", "@string", "@preamble"];
    entries(text)
        .iter()
        .filter(|(_, e)| {
            let e = e.to_lowercase();
            !not_works.iter().any(|w| e.starts_with(w))
        })
        .count()
}

/// The citation key Better BibTeX keeps for the entry, or the one in `Extra`; empty without one.
pub fn stable_key(data: &Map<String, Value>) -> String {
    static EXTRA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?mi)^\s*Citation Key:\s*(\S+)").unwrap());
    match text_of(data, "citationKey") {
        "" => EXTRA.captures(text_of(data, "extra")).map(|m| m[1].to_string()).unwrap_or_default(),
        key => py_strip(key).to_string(),
    }
}

/// An item's entry, under its pinned key when it has one (the same key whichever way it is read).
fn pinned(item: &Value, fmt: &str) -> (String, bool) {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(@\w+\s*\{)\s*[^,\s]+").unwrap());
    let entry = py_strip(item.get(fmt).and_then(Value::as_str).unwrap_or(""));
    let stable = item.get("data").and_then(Value::as_object).map(stable_key).unwrap_or_default();
    if !stable.is_empty() && entry.starts_with('@') {
        let new = KEY.replace(entry, |m: &regex::Captures<'_>| format!("{}{stable}", &m[1]));
        return (new.into_owned(), true);
    }
    (entry.to_string(), !stable.is_empty())
}

/// The works the local API gives for this path, to the last page.
fn local_bib(host: &str, path: &str, fmt: &str) -> Res<String> {
    let base = format!("{}/api/users/0{path}", local(host));
    let (mut out, mut start) = (Vec::new(), 0);
    loop {
        let a = get(&format!("{base}?format=json&include=data,{fmt}&limit=100&start={start}"), TIMEOUT, 1)?;
        let chunk = rows(parse(&a.text)?);
        if !chunk.is_empty() && !chunk.iter().any(|it| it.get(fmt).is_some()) {
            // a version that does not send the entries along: those alone, in the same order
            let text = get(&format!("{base}?format={fmt}&limit=100&start={start}"), TIMEOUT, 1)?.text;
            out.push(py_strip(&text).to_string());
        } else {
            out.extend(chunk.iter().map(|it| pinned(it, fmt).0).filter(|e| e.starts_with('@')));
        }
        start += chunk.len();
        if chunk.is_empty() || start >= a.total {
            out.retain(|x| !x.is_empty());
            return Ok(joined(&out));
        }
    }
}

// ---------------------------------------------------------------- the web API

pub fn credentials() -> (String, String) {
    sharedenv::zotero_credentials(i18n::language())
}

fn have_credentials() -> bool {
    let (key, uid) = credentials();
    !key.is_empty() && !uid.is_empty()
}

fn web_fail(e: Fail) -> Fail {
    let why = e.to_string();
    Fail::Zotero(match e {
        Fail::Http(_) => t("the Zotero web API failed ({why})", &[("why", &why)]),
        _ => t("cannot reach the Zotero web API ({why})", &[("why", &why)]),
    })
}

/// A GET of the web API: the JSON and how many there are in all.
pub fn web_get(path: &str, params: &[(&str, String)]) -> Res<(Value, usize)> {
    let (key, uid) = credentials();
    let url = format!("{}/users/{uid}{path}?{}", web(), urlencode(params));
    let headers = [("Zotero-API-Key", key.as_str()), ("Zotero-API-Version", "3")];
    let a = send("GET", &url, &headers, None, TIMEOUT, RETRIES).map_err(|e| match e {
        Fail::Http(403 | 404) => Fail::Zotero(t(
            "the Zotero web API refused ({why}). Check the API key and the user ID (octavo bib login)",
            &[("why", &e.to_string())],
        )),
        _ => web_fail(e),
    })?;
    Ok((parse(&a.text)?, a.total))
}

/// Every page of a list, 100 at a time (`start` is the last parameter).
pub fn web_pages(path: &str, params: &[(&str, String)]) -> Res<Vec<Value>> {
    let mut out = Vec::new();
    loop {
        let mut all = params.to_vec();
        all.extend([("limit", "100".to_string()), ("start", out.len().to_string())]);
        let (chunk, total) = web_get(path, &all)?;
        let chunk = rows(chunk);
        let last = chunk.is_empty();
        out.extend(chunk);
        if last || out.len() >= total {
            return Ok(out);
        }
    }
}

pub fn web_collections() -> Res<Vec<Value>> {
    web_pages("/collections", &[("format", "json".into())])
}

/// Write through the web API. `version`: stop when Zotero has a newer one by now.
pub fn web_send(method: &str, path: &str, data: Option<&Value>, version: Option<&Value>) -> Res<String> {
    let (key, uid) = credentials();
    let body = data.map(dumps_ascii);
    let version = version.map(pytext::str_of);
    let mut headers = vec![("Zotero-API-Key", key.as_str()), ("Zotero-API-Version", "3")];
    if body.is_some() {
        headers.push(("Content-Type", "application/json"));
    }
    if let Some(v) = &version {
        headers.push(("If-Unmodified-Since-Version", v));
    }
    let url = format!("{}/users/{uid}{path}", web());
    send(method, &url, &headers, body.as_deref(), TIMEOUT, RETRIES).map(|a| a.text).map_err(|e| match e {
        Fail::Http(403) => Fail::Refused(t(
            "the Zotero API key cannot write. At zotero.org/settings/keys, allow \"Allow write access\" for the key",
            &[],
        )),
        Fail::Http(412) => Fail::Zotero(t("changed in Zotero meanwhile; run octavo bib tidy again", &[])),
        _ => web_fail(e),
    })
}

/// The .bib text of a collection (or the library), and how many entries have no pinned key.
fn web_bib(collection: Option<&str>, fmt: &str) -> Res<(String, usize)> {
    let path = collection.map_or("/items/top".to_string(), |k| format!("/collections/{k}/items/top"));
    let items = web_pages(&path, &[("format", "json".into()), ("include", format!("data,{fmt}"))])?;
    let got: Vec<(String, bool)> =
        items.iter().map(|it| pinned(it, fmt)).filter(|(e, _)| e.starts_with('@')).collect();
    let unpinned = got.iter().filter(|(_, p)| !p).count();
    Ok((joined(&got.iter().map(|(e, _)| e).collect::<Vec<_>>()), unpinned))
}

// ---------------------------------------------------------------- items, with a copy kept here

fn cache_path() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".cache"));
    let uid = credentials().1;
    base.join("octavo").join(format!("zotero-{}.json", if uid.is_empty() { "unknown" } else { &uid }))
}

/// The copy's shape, shared with the Python Octavo (`CACHE_FORMAT`).
const CACHE_FORMAT: i64 = 2;

/// What is kept of an item; `None` for notes, attachments and what is in the trash.
fn entry(it: &Map<String, Value>) -> Option<Value> {
    static DOI_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^\s*DOI:\s*(\S+)").unwrap());
    static DOI_HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\A(?:https?://(?:dx\.)?doi\.org/|doi:\s*)").unwrap());
    let empty = Map::new();
    let data = it.get("data").and_then(Value::as_object).unwrap_or(&empty);
    if matches!(text_of(data, "itemType"), "note" | "attachment" | "annotation")
        || data.get("deleted").is_some_and(py_truthy)
    {
        return None;
    }
    let stable = stable_key(data);
    let doi = match text_of(data, "DOI") {
        "" => DOI_LINE.captures(text_of(data, "extra")).map(|m| m[1].to_string()).unwrap_or_default(),
        d => d.to_string(),
    };
    let doi = DOI_HEAD.replace(py_strip(&doi), "").to_lowercase();
    Some(json!({
        "item": get_or(it, "key", data.get("key").cloned().unwrap_or("".into())),
        "version": get_or(it, "version", get_or(data, "version", json!(0))),
        "collections": get_or(data, "collections", json!([])),
        "cite": stable, "pinned": !stable.is_empty(), "title": get_or(data, "title", "".into()), "doi": doi,
    }))
}

struct Copy {
    items: Map<String, Value>,
    newest: i64,
    /// Items without a pinned key among those just read, in the order they first came.
    loose: Vec<String>,
}

impl Copy {
    fn take(&mut self, raw: &[Value]) {
        for it in raw.iter().filter_map(Value::as_object) {
            self.newest = self.newest.max(it.get("version").and_then(Value::as_i64).unwrap_or(0));
            let key = text_of(it, "key").to_string();
            match entry(it) {
                None => {
                    self.items.shift_remove(&key);
                }
                Some(e) => {
                    if e["pinned"] == false && !self.loose.contains(&key) {
                        self.loose.push(key.clone());
                    }
                    self.items.insert(key, e);
                }
            }
        }
    }
}

/// The items of these collections (or the whole library). A copy is kept in `~/.cache/octavo/`: a
/// collection is read whole once, afterwards only what changed in the library since.
pub fn synced_items(collections: &[&str], whole_library: bool) -> Res<Vec<Value>> {
    let path = cache_path();
    let kept = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let kept = kept.as_ref().and_then(|c| {
        (c.get("format")?.as_i64()? == CACHE_FORMAT).then_some(())?;
        Some((c.get("version")?.as_i64()?, c.get("items")?.as_object()?.clone(), c.get("read"), c.get("whole")))
    });
    let (since, items, mut read, mut whole) = match kept {
        Some((since, items, read, whole)) => {
            let read: BTreeSet<String> = read
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|k| k.as_str().map(str::to_string))
                .collect();
            (since, items, read, whole.is_some_and(py_truthy))
        }
        None => (0, Map::new(), BTreeSet::new(), false),
    };
    let mut copy = Copy { items, newest: since, loose: Vec::new() };
    let data = || vec![("format", "json".to_string()), ("include", "data".to_string())];
    if since != 0 {
        let mut params = vec![("since", since.to_string())];
        params.extend(data());
        copy.take(&web_pages("/items/top", &params)?);
        let (gone, _) = web_get("/deleted", &[("since", since.to_string())])?;
        for key in gone.get("items").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            copy.items.shift_remove(key);
        }
    }
    if whole_library && !whole {
        copy.take(&web_pages("/items/top", &data())?);
        whole = true;
    }
    for key in collections {
        if !whole && !read.contains(*key) {
            copy.take(&web_pages(&format!("/collections/{key}/items/top"), &data())?);
        }
        read.insert(key.to_string());
    }
    // without a pinned key an item has the one Zotero gives it when it exports: read those, 50 at a time
    for batch in copy.loose.chunks(50) {
        let (got, _) = web_get(
            "/items",
            &[
                ("format", "json".into()),
                ("include", "biblatex".into()),
                ("limit", "50".into()),
                ("itemKey", batch.join(",")),
            ],
        )?;
        static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s*@\w+\s*\{\s*([^,\s]+)").unwrap());
        let mut keys: Map<String, Value> = Map::new();
        for it in rows(got).iter().filter_map(Value::as_object) {
            if let Some(m) = KEY.captures(text_of(it, "biblatex")) {
                keys.insert(text_of(it, "key").into(), m[1].into());
            }
        }
        for item in batch {
            if let Some(e) = copy.items.get_mut(item).filter(|e| e["pinned"] == false) {
                e["cite"] = keys.get(item).cloned().unwrap_or("".into());
            }
        }
    }
    let text = py_json_dumps(&json!({
        "format": CACHE_FORMAT, "version": copy.newest, "read": read, "whole": whole, "items": copy.items,
    }));
    // without the copy this run still has what it needs
    let tmp = path.with_extension("tmp");
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))
        .and_then(|()| std::fs::write(&tmp, text))
        .and_then(|()| std::fs::rename(&tmp, &path));
    Ok(copy.items.into_iter().map(|(_, v)| v).collect())
}

// ---------------------------------------------------------------- the ways in

/// A setting or option that names collections: one name or a list.
pub fn as_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        Some(Value::Array(a)) => {
            a.iter().filter_map(Value::as_str).filter(|s| !py_strip(s).is_empty()).map(str::to_string).collect()
        }
        _ => Vec::new(),
    }
}

/// The host of the Zotero running here, or `None` for the web API.
fn source(source: &str) -> Res<Option<String>> {
    if source != "web" {
        if let Some(host) = alive() {
            return Ok(Some(host));
        }
        if source == "local" || !have_credentials() {
            let at: Vec<String> = hosts().iter().map(|h| format!("{h}:{PORT}")).collect();
            let lines = [
                t("Zotero is not answering ({where}).", &[("where", &at.join(" / "))]),
                t("is Zotero running?", &[]),
                t(
                    "is Settings -> Advanced -> \"Allow other applications on this computer to communicate with Zotero\" on?",
                    &[],
                ),
                t(
                    "are you reaching for a Windows Zotero from inside WSL? (then either put WSL2 in mirrored networking mode, or export the library from Zotero by hand and put it at bib_file)",
                    &[],
                ),
                t("on a server without Zotero, use the Zotero web API: octavo bib login", &[]),
            ];
            return Err(Fail::Zotero(lines.join("\n  - ")));
        }
    }
    if !have_credentials() {
        return Err(Fail::Zotero(t("the Zotero web API needs an API key and your user ID: octavo bib login", &[])));
    }
    Ok(None)
}

/// The .bib text of these collections (none: the whole library), and where it came from.
fn fetch(names: &[String], fmt: &str, from: &str) -> Res<(String, String)> {
    let shown = names.join(", ");
    let Some(host) = source(from)? else {
        let (text, unpinned) = if names.is_empty() {
            web_bib(None, fmt)?
        } else {
            let cols = tree(&web_collections()?);
            let (mut parts, mut unpinned) = (Vec::new(), 0);
            for c in targets(names, &cols)? {
                let (part, n) = web_bib(Some(&c.key), fmt)?;
                parts.push(part);
                unpinned += n;
            }
            (merge_bib(&parts), unpinned)
        };
        let what = if shown.is_empty() { t("the whole library", &[]) } else { shown };
        let mut src = t("Zotero web API / {what}", &[("what", &what)]);
        if unpinned > 0 {
            src += " — ";
            src += &t(
                "{n} {n|entry has|entries have} no pinned citation key (pin keys in Better BibTeX to keep them stable)",
                &[("n", &unpinned.to_string())],
            );
        }
        return Ok((text, src));
    };

    // only the local API lists the collections; without it a name goes to Better BibTeX as it is
    let mut cols: Option<Vec<Collection>> =
        if names.is_empty() { None } else { api_collections(&host).ok().map(|raw| tree(&raw)) };
    let wanted: Vec<Collection> = match &cols {
        Some(cols) => targets(names, cols)?.into_iter().cloned().collect(),
        None => Vec::new(),
    };
    if bbt_available(&host) {
        // Not Zotero's own API when Better BibTeX fails: the keys not pinned would change, and the
        // citations in the manuscripts with them
        let export = |kind: &str, name: &str, key: &str| {
            first_answer(&bbt_urls(&host, kind, &name.replace(" / ", "/"), fmt, key), BBT_TIMEOUT)
        };
        let texts: Res<Vec<String>> = if !wanted.is_empty() {
            wanted.iter().map(|c| export("collection", &c.path, &c.key)).collect()
        } else if !names.is_empty() {
            names.iter().map(|n| export("collection", n, "")).collect()
        } else {
            export("library", "library", "").map(|x| vec![x])
        };
        let texts = texts.map_err(|e| {
            Fail::Zotero(format!(
                "{}\n  {}",
                t("Better BibTeX did not export the references ({why}).", &[("why", &e.to_string())]),
                t(
                    "Octavo does not switch to another way of reading Zotero here, because the citation keys could change. Try again (a large collection can take a while the first time), or use --source web.",
                    &[]
                )
            ))
        })?;
        if let Some(bad) = texts.iter().find(|x| !py_strip(x).is_empty() && !lstrip(x).starts_with('@')) {
            let start: String = py_strip(bad).chars().take(120).collect();
            return Err(Fail::Zotero(t(
                "Better BibTeX answered with something that is not BibTeX: {start}",
                &[("start", &start)],
            )));
        }
        let what = if names.is_empty() {
            t("the whole library", &[])
        } else if !wanted.is_empty() && wanted.len() != names.len() {
            let n = wanted.len() as i64 - names.len() as i64;
            t("{path} and {n} subcollections", &[("path", &shown), ("n", &n.to_string())])
        } else {
            shown
        };
        return Ok((merge_bib(&texts), format!("Better BibTeX ({what})")));
    }

    let own = (|| -> Res<(String, String)> {
        if names.is_empty() {
            let text = local_bib(&host, "/items/top", fmt)?;
            return Ok((text, t("Zotero local API / the whole library", &[])));
        }
        if cols.is_none() {
            cols = Some(tree(&api_collections(&host)?));
        }
        let mut parts = Vec::new();
        for c in targets(names, cols.as_deref().unwrap_or_default())? {
            parts.push(local_bib(&host, &format!("/collections/{}/items/top", c.key), fmt)?);
        }
        Ok((merge_bib(&parts), t("Zotero local API / collection {name}", &[("name", &shown)])))
    })();
    let (text, src) = own.map_err(|e| match e {
        Fail::Http(_) => Fail::Zotero(format!(
            "{}\n  {}",
            t("the Zotero local API is unavailable ({why}).", &[("why", &e.to_string())]),
            t(
                "it needs Zotero 7 or newer, with Settings -> Advanced -> \"Allow other applications\" turned on",
                &[]
            )
        )),
        other => other,
    })?;
    if !py_strip(&text).is_empty() && !py_strip(&text).starts_with('@') {
        return Err(Fail::Zotero(t("no BibTeX came back (check the Zotero version and settings)", &[])));
    }
    Ok((text, src))
}

/// Fetch the .bib into `dest`, the version before kept as `.bak`: (how many entries, from where).
pub fn pull(dest: &Path, names: &[String], fmt: &str, from: &str) -> Res<(usize, String)> {
    let (text, src) = fetch(names, fmt, from)?;
    let n = count_entries(&text);
    let old = std::fs::read(dest).ok().map(|b| pytext::fold_newlines(String::from_utf8_lossy(&b).into_owned()));
    if n == 0 && old.as_deref().is_some_and(|o| count_entries(o) > 0) {
        // a passing failure or a wrong setting must not empty the .bib that is there
        return Err(Fail::Zotero(t(
            "Zotero gave no references ({source}), so {path} was left as it is. If the collection really is empty now, delete the file and pull again.",
            &[("source", &src), ("path", &shown(dest))],
        )));
    }
    let failed = |p: &Path, e: std::io::Error| Fail::Net(pytext::os_error(&e, p));
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| failed(dir, e))?;
    }
    if let Some(old) = old {
        let mut name = dest.file_name().unwrap_or_default().to_os_string();
        name.push(".bak");
        let bak = dest.with_file_name(name);
        pytext::write_text(&bak, &old).map_err(|e| failed(&bak, e))?;
    }
    pytext::write_text(dest, &text).map_err(|e| failed(dest, e))?;
    Ok((n, src))
}

/// The tree of collections, from the Zotero here or the web API.
pub fn collections(from: &str) -> Res<Vec<Collection>> {
    match source(from)? {
        None => Ok(tree(&web_collections()?)),
        Some(host) => Ok(tree(&api_collections(&host).map_err(|e| match e {
            Fail::Http(_) => Fail::Zotero(t("cannot list the collections ({why})", &[("why", &e.to_string())])),
            other => other,
        })?)),
    }
}

impl Collection {
    pub fn depth(&self) -> usize {
        self.depth
    }

    pub fn as_json(&self) -> Value {
        json!({"key": self.key, "name": self.name, "parent": self.parent, "path": self.path,
               "depth": self.depth, "items": self.items, "version": self.version})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_raw() -> Vec<Value> {
        vec![
            json!({"key": "P", "data": {"name": "Make or buy", "parentCollection": false}, "meta": {"numItems": 2}}),
            json!({"key": "T", "data": {"name": "Theory", "parentCollection": "P"}, "meta": {"numItems": 1}}),
            json!({"key": "M", "data": {"name": "Methods", "parentCollection": "P"}, "meta": {"numItems": 0}}),
            json!({"key": "Q", "data": {"name": "Another", "parentCollection": false}, "meta": {"numItems": 0}}),
            json!({"key": "Q2", "data": {"name": "Theory", "parentCollection": "Q"}, "meta": {"numItems": 0}}),
        ]
    }

    #[test]
    fn collections_form_a_tree() {
        let raw = sample_raw();
        let cols = tree(&raw);
        let paths: Vec<(&str, usize)> = cols.iter().map(|c| (c.path.as_str(), c.depth)).collect();
        assert_eq!(
            paths,
            [
                ("Another", 0),
                ("Another / Theory", 1),
                ("Make or buy", 0),
                ("Make or buy / Methods", 1),
                ("Make or buy / Theory", 1),
            ]
        );
        assert_eq!(resolve("make or buy/theory", &cols).unwrap().key, "T");
        assert!(resolve("Theory", &cols).is_err());
        let sub: Vec<&str> = targets(&["Make or buy".into()], &cols).unwrap().iter().map(|c| c.key.as_str()).collect();
        assert_eq!(sub, ["P", "M", "T"]);

        let mut with_trash = raw;
        with_trash.push(json!({"key": "X", "data": {"name": "Old", "parentCollection": "P", "deleted": true}}));
        with_trash.push(json!({"key": "X1", "data": {"name": "Older", "parentCollection": "X"}}));
        let cols2 = tree(&with_trash);
        let sub2: Vec<&str> = targets(&["Make or buy".into()], &cols2).unwrap().iter().map(|c| c.key.as_str()).collect();
        assert_eq!(sub2, ["P", "M", "T"]);
    }

    #[test]
    fn count_entries_ignores_meta_and_at_in_values() {
        assert_eq!(count_entries("@comment{x}\n@article{a,\n t={x@y.z}}\n@book{b,\n t={B}}\n"), 2);
    }
}
