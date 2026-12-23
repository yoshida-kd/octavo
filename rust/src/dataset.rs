//! The record of the data's hashes (`data/HASHES.json`) and `octavo data`: port of
//! `octavo/dataset.py`. `octavo check` compares through here too.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::analysis::which;
use crate::audit::fmt_commas;
use crate::cli_json::{
    analysis_units, hex_sha256, load_config, py_json_dumps_ascii, py_json_dumps_indent, read_text_universal, slot_map,
    tr, tr_pairs, tr_slots,
};
use crate::cliargs;
use crate::config::{Config, py_resolve};
use crate::i18n;
use crate::inputs::{self, Input};
use crate::prepare::preprocess::{py_str, py_truthy};

/// The two texts Octavo has written into the record; an older Japanese one is kept.
const NOTE_JA: &str =
    "octavo data hash が作る。data/ は git に入らないので、これが「そのとき使ったデータ」の唯一の記録になる。";
pub const NOTE_EN: &str =
    "Written by octavo data hash. data/ is not in git, so this is the only record of the data that was used.";

// ---------------------------------------------------------------- the hashes kept in ~/.cache

fn cache_path(cfg: &Config) -> Result<PathBuf, &'static str> {
    let base = env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .or_else(|| env::var_os("USERPROFILE"))
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".cache"))
        })
        .ok_or("cannot determine cache directory")?;
    let resolved = py_resolve(&cfg.root).map_err(|_| "cannot resolve project root")?;
    let hash = hex_sha256(resolved.to_string_lossy().as_bytes());
    Ok(base.join("octavo").join("hashes").join(format!("{}.json", &hash[..16])))
}

fn metadata_mtime_ns(meta: &fs::Metadata) -> Option<i64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.mtime().saturating_mul(1_000_000_000).saturating_add(meta.mtime_nsec()))
    }
    #[cfg(not(unix))]
    {
        let modified = meta.modified().ok()?;
        match modified.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_nanos()).ok(),
            Err(e) => i64::try_from(e.duration().as_nanos()).ok().map(|n| -n),
        }
    }
}

pub fn sha256_file(path: &Path) -> Result<String, &'static str> {
    let mut f = fs::File::open(path).map_err(|_| "cannot open data file")?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(_) => return Err("cannot read data file"),
        }
    }
    let digest = h.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

/// A file's SHA-256 and size.
pub type Entry = (String, u64);
/// Files by their path under data/ or under the input's folder.
type Entries = Vec<(String, Entry)>;

/// `{path: [size, mtime (ns), sha256]}`: believed only when `fast`, always written.
pub struct Cache {
    path: PathBuf,
    fast: bool,
    dirty: bool,
    data: Map<String, Value>,
    seen: Map<String, Value>,
}

impl Cache {
    pub fn open(cfg: &Config, fast: bool) -> Result<Self, &'static str> {
        let path = cache_path(cfg)?;
        let data = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        Ok(Self {
            path,
            fast,
            dirty: false,
            data,
            seen: Map::new(),
        })
    }

    pub fn entry(&mut self, p: &Path) -> Result<Entry, &'static str> {
        let st = fs::metadata(p).map_err(|_| "cannot stat data file")?;
        let size = st.len();
        let mtime_ns = metadata_mtime_ns(&st).ok_or("cannot read mtime_ns")?;
        let key = p.to_string_lossy().into_owned();
        let old = self.data.get(&key);

        let cached_digest = if self.fast
            && let Some(Value::Array(arr)) = old
            && arr.len() == 3
            && arr[0].as_u64() == Some(size)
            && arr[1].as_i64() == Some(mtime_ns)
            && let Some(d) = arr[2].as_str()
        {
            Some(d.to_string())
        } else {
            None
        };

        let digest = match cached_digest {
            Some(d) => d,
            None => sha256_file(p)?,
        };
        let new_val = Value::Array(vec![
            Value::from(size),
            Value::from(mtime_ns),
            Value::String(digest.clone()),
        ]);
        if old != Some(&new_val) {
            self.dirty = true;
        }
        self.seen.insert(key, new_val);
        Ok((digest, size))
    }

    pub fn save(&self) {
        let same_keys = self.seen.len() == self.data.len()
            && self.seen.keys().all(|k| self.data.contains_key(k));
        if !self.dirty && same_keys {
            return;
        }
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = py_json_dumps_ascii(&Value::Object(self.seen.clone()));
        let _ = fs::write(&self.path, body);
    }
}

/// Whether the record takes this path (from data/).
fn counted(cfg: &Config, rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.len() == 1 && parts[0] == "HASHES.json" {
        return false;
    }
    if parts.iter().any(|p| p.starts_with('.')) {
        return false;
    }
    cfg.values
        .get("data_hash_derived")
        .is_some_and(py_truthy)
        || parts[0] != "derived"
}

/// Every file under `dir` as `Path.rglob('*')` gives them: a linked folder is not gone into.
pub fn walk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.filter_map(Result::ok) {
        let p = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            walk_files(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

/// `(path under data/, entry)` in the order of the paths' components, which is the record's order.
pub fn scan(cfg: &Config, cache: &mut Cache) -> Result<Entries, &'static str> {
    let root = cfg.root.join("data");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    walk_files(&root, &mut files);
    files.sort_by_cached_key(|p| p.components().map(|c| c.as_os_str().to_os_string()).collect::<Vec<OsString>>());
    let mut out = Vec::new();
    for p in files {
        let Ok(rel) = p.strip_prefix(&root) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if counted(cfg, &rel) {
            let resolved = py_resolve(&p).map_err(|_| "cannot resolve data file")?;
            out.push((rel, cache.entry(&resolved)?));
        }
    }
    Ok(out)
}

/// The files of the declared inputs that the analyses name in `deps`; an input's other files are not read.
pub fn scan_inputs(cfg: &Config, cache: &mut Cache) -> Result<Vec<(Input, Entries)>, &'static str> {
    let known = inputs::declared(cfg)?;
    if known.is_empty() {
        return Ok(Vec::new());
    }
    let mut files: Vec<BTreeMap<String, PathBuf>> = vec![BTreeMap::new(); known.len()];
    for u in analysis_units(cfg)? {
        for p in u.deps {
            for (inp, found) in known.iter().zip(&mut files) {
                if let Ok(rel) = p.strip_prefix(&inp.path) {
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    found.insert(if rel.is_empty() { ".".into() } else { rel }, p.clone());
                    break;
                }
            }
        }
    }
    let mut out = Vec::new();
    for (inp, found) in known.into_iter().zip(files) {
        let mut rows = Vec::new();
        for (rel, p) in found {
            if p.is_file() {
                rows.push((rel, cache.entry(&p)?));
            }
        }
        out.push((inp, rows));
    }
    Ok(out)
}

// ---------------------------------------------------------------- the record

fn manifest_path(cfg: &Config) -> PathBuf {
    cfg.root.join("data").join("HASHES.json")
}

/// What `HASHES.json` holds (empty when there is none).
#[derive(Default)]
pub struct Record {
    pub when: String,
    pub files: Map<String, Value>,
    pub inputs: Map<String, Value>,
}

impl Record {
    pub fn read(cfg: &Config) -> Self {
        let Some(Value::Object(d)) =
            fs::read_to_string(manifest_path(cfg)).ok().and_then(|s| serde_json::from_str(&s).ok())
        else {
            return Self::default();
        };
        let (when, files) = match d.get("files") {
            Some(Value::Object(f)) => (d.get("_recorded").map_or_else(String::new, py_str), f.clone()),
            _ => Default::default(),
        };
        let inputs = match d.get("inputs") {
            Some(Value::Object(m)) => m
                .iter()
                .filter(|(_, v)| v.get("files").is_some_and(Value::is_object))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            _ => Map::new(),
        };
        Self { when, files, inputs }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.inputs.is_empty()
    }

    fn input_files(&self, name: &str) -> Option<&Map<String, Value>> {
        self.inputs.get(name)?.get("files")?.as_object()
    }
}

pub struct Drift {
    kind: &'static str,
    pub path: String,
    /// `was -> is bytes`, for a file whose contents differ.
    detail: String,
}

impl Drift {
    pub fn label(&self, lang: &str) -> &str {
        match self.kind {
            "changed" => tr("contents differ", lang),
            "missing" => tr("recorded but gone", lang),
            _ => tr("not recorded", lang),
        }
    }
}

fn diff(
    was: &Map<String, Value>,
    got: &[(String, Entry)],
    prefix: &str,
    out: &mut Vec<Drift>,
) -> Result<(), &'static str> {
    let got: BTreeMap<&str, &Entry> = got.iter().map(|(rel, e)| (rel.as_str(), e)).collect();
    let was_keys: BTreeSet<&str> = was.keys().map(String::as_str).collect();
    let mut push = |kind, rel: &str, detail| out.push(Drift { kind, path: format!("{prefix}{rel}"), detail });
    for rel in &was_keys {
        let Some((sha, bytes)) = got.get(rel) else {
            push("missing", rel, String::new());
            continue;
        };
        let old = was[*rel].as_object().ok_or("malformed HASHES.json entry")?;
        if old.get("sha256").and_then(Value::as_str) != Some(sha) {
            let old_bytes = match old.get("bytes") {
                None => 0,
                Some(v) => v.as_i64().ok_or("malformed HASHES.json entry")?,
            };
            push("changed", rel, format!("{} -> {} bytes", fmt_commas(old_bytes), fmt_commas(*bytes as i64)));
        }
    }
    for rel in got.keys() {
        if !was_keys.contains(rel) {
            push("untracked", rel, String::new());
        }
    }
    Ok(())
}

/// Where the record and the present contents differ. An input's files come as `name:path`; one that is
/// no longer declared is not compared.
pub fn compare(cfg: &Config, record: &Record, fast: bool) -> Result<Vec<Drift>, &'static str> {
    if record.is_empty() {
        return Ok(Vec::new());
    }
    let recorded: Map<String, Value> =
        record.files.iter().filter(|(rel, _)| counted(cfg, rel)).map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut cache = Cache::open(cfg, fast)?;
    let now = scan(cfg, &mut cache)?;
    let mut now_in = scan_inputs(cfg, &mut cache)?;
    cache.save();
    let mut out = Vec::new();
    diff(&recorded, &now, "", &mut out)?;
    now_in.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    let none = Map::new();
    for (inp, files) in &now_in {
        diff(record.input_files(&inp.name).unwrap_or(&none), files, &format!("{}:", inp.name), &mut out)?;
    }
    Ok(out)
}

fn entries(rows: Entries) -> Value {
    let row = |(rel, (sha, bytes))| {
        (rel, Value::Object(slot_map(&[("sha256", Value::String(sha)), ("bytes", Value::from(bytes))])))
    };
    Value::Object(rows.into_iter().map(row).collect())
}

/// Text written as Python's text mode writes it.
pub fn write_text(p: &Path, text: &str) -> std::io::Result<()> {
    if cfg!(windows) { fs::write(p, text.replace('\n', "\r\n")) } else { fs::write(p, text) }
}

/// Record the present contents: how many files, and where.
pub fn write(cfg: &Config) -> Result<(usize, PathBuf), String> {
    let mut cache = Cache::open(cfg, false)?;
    let files = scan(cfg, &mut cache)?;
    let inputs = scan_inputs(cfg, &mut cache)?;
    cache.save();
    let p = manifest_path(cfg);
    let kept = fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("_note")?.as_str().map(str::to_string))
        .filter(|n| n == NOTE_JA || n == NOTE_EN);
    let n = files.len() + inputs.iter().map(|(_, f)| f.len()).sum::<usize>();
    let mut body = slot_map(&[
        ("_recorded", Value::String(chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string())),
        ("_note", Value::String(kept.unwrap_or_else(|| NOTE_EN.to_string()))),
        ("files", entries(files)),
    ]);
    if !inputs.is_empty() {
        let mut rows = Map::new();
        for (inp, files) in inputs {
            let mut row = slot_map(&[("path", Value::String(inp.declared))]);
            row.extend(inputs::commit(&inp.path));
            row.insert("files".into(), entries(files));
            rows.insert(inp.name, Value::Object(row));
        }
        body.insert("inputs".into(), Value::Object(rows));
    }
    let text = py_json_dumps_indent(&Value::Object(body)) + "\n";
    let made = p.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| write_text(&p, &text));
    made.map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    Ok((n, p))
}

// ---------------------------------------------------------------- octavo data

/// `octavo data track`: let git take files under data/raw or data/derived, which .gitignore leaves out.
fn track(cfg: &Config, files: &[String], lang: &str) -> Result<ExitCode, String> {
    if files.is_empty() {
        eprintln!("{}", tr("usage: octavo data track data/raw/<file> …", lang));
        return Ok(ExitCode::from(2));
    }
    let gi = cfg.root.join(".gitignore");
    let mut lines: Vec<String> = if gi.is_file() {
        read_text_universal(&gi)?.split('\n').map(str::to_string).collect()
    } else {
        Vec::new()
    };
    let resolve = |p: &Path| py_resolve(p).map_err(|_| "cannot resolve a path".to_string());
    let root = resolve(&cfg.root)?;
    let mut paths = Vec::new();
    for f in files {
        let mut full = resolve(Path::new(f))?;
        if !full.is_file() {
            full = resolve(&cfg.root.join(f))?;
        }
        paths.push(full);
    }
    let mut added: Vec<String> = Vec::new();
    let mut failed = false;
    let mut refuse = |text: &str, path: &str| {
        eprintln!("{}", tr_pairs(text, lang, &[("path", path)]));
        failed = true;
    };
    for (f, full) in files.iter().zip(paths) {
        let Ok(rel) = full.strip_prefix(&root) else {
            refuse("{path} is not inside the project", f);
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let rel = if rel.is_empty() { ".".to_string() } else { rel };
        let parts: Vec<&str> = rel.split('/').collect();
        if !(parts.len() >= 3 && parts[0] == "data" && matches!(parts[1], "raw" | "derived")) {
            refuse("{path} is not under data/raw or data/derived (only those are ignored)", &rel);
            continue;
        }
        if !full.is_file() {
            refuse("no such file: {path}", &rel);
            continue;
        }
        let mut want = Vec::new();
        for depth in 3..parts.len() {
            // let the parent folder through, and leave out what is in it again
            let d = parts[..depth].join("/");
            want.push(format!("!{d}/"));
            want.push(format!("{d}/*"));
        }
        want.push(format!("!{rel}"));
        for w in want {
            if lines.contains(&w) {
                continue;
            }
            // after the lines that leave data/ out and the other "!" lines
            let ours = |l: &String| ["data/raw", "data/derived", "!data/"].iter().any(|p| l.starts_with(p));
            let at = lines.iter().rposition(ours).map_or(lines.len(), |i| i + 1);
            lines.insert(at, w.clone());
            added.push(w);
        }
    }
    if added.is_empty() {
        println!("{}", tr(".gitignore already lets these through", lang));
    } else {
        let text = lines.join("\n");
        if let Err(e) = write_text(&gi, &format!("{}\n", text.trim_end_matches('\n'))) {
            eprintln!("{}: {e}", gi.display());
            return Ok(ExitCode::from(1));
        }
        println!("{}", tr("added to .gitignore:", lang));
        for w in &added {
            println!("  {w}");
        }
    }
    if let Some(git) = which("git").filter(|_| cfg.root.join(".git").exists()) {
        for f in files {
            let r = ProcessCommand::new(&git).args(["check-ignore", "-q"]).arg(cfg.root.join(f)).current_dir(&cfg.root).status();
            if r.is_ok_and(|s| s.code() == Some(0)) {
                refuse("{path} is still ignored — check .gitignore", f);
            }
        }
    }
    Ok(ExitCode::from(u8::from(failed)))
}

fn status(cfg: &Config, lang: &str) -> Result<ExitCode, String> {
    let count = |n: usize| slot_map(&[("n", Value::from(n))]);
    let record = Record::read(cfg);
    if record.is_empty() {
        let mut cache = Cache::open(cfg, false)?;
        let n = scan(cfg, &mut cache)?.len();
        cache.save();
        println!("{}", tr("Nothing recorded yet. Make it with: octavo data hash", lang));
        println!("  {}", tr_slots("files under data/ right now: {n}", lang, &count(n)));
        return Ok(ExitCode::SUCCESS);
    }
    let drift = compare(cfg, &record, false)?;
    let inputs: BTreeMap<&String, &Value> = record.inputs.iter().collect();
    let len = |row: &Value| row.get("files").and_then(Value::as_object).map_or(0, Map::len);
    let n = record.files.len() + inputs.values().map(|row| len(row)).sum::<usize>();
    let slots = slot_map(&[("when", Value::String(record.when.clone())), ("n", Value::from(n))]);
    println!("{}", tr_slots("Recorded {when}: {n} {n|file|files}", lang, &slots));
    for (name, row) in inputs {
        let slots = slot_map(&[("name", Value::String(name.clone())), ("n", Value::from(len(row)))]);
        let mut line = format!("  {}", tr_slots("input {name}: {n} {n|file|files}", lang, &slots));
        if let Some(c) = row.get("commit").filter(|c| py_truthy(c)) {
            let c: String = py_str(c).chars().take(12).collect();
            let _ = write!(line, " · {}", tr_pairs("commit {commit}", lang, &[("commit", &c)]));
        }
        if row.get("modified").is_some_and(py_truthy) {
            let _ = write!(line, "  {}", tr("(with uncommitted changes)", lang));
        }
        println!("{line}");
    }
    if drift.is_empty() {
        println!("{}", tr("No drift. This is the same data as when it was recorded", lang));
        return Ok(ExitCode::SUCCESS);
    }
    println!("\n{}", tr_slots("{n} {n|difference|differences}:", lang, &count(drift.len())));
    for d in &drift {
        let detail = if d.detail.is_empty() { String::new() } else { format!("   {}", d.detail) };
        println!("  [{}] {}{detail}", d.label(lang), d.path);
    }
    println!(
        "\n  {}",
        tr(
            "If you replaced the data on purpose: octavo analysis run --force, then octavo data hash to record it again",
            lang
        )
    );
    println!("  {}", tr("If you did not, something went wrong — the raw data has been overwritten", lang));
    Ok(ExitCode::from(1))
}

const SPEC: cliargs::Spec =
    cliargs::Spec { flags: &["--json"], values: &[cliargs::CONFIG], optional: &[], positional: (0, usize::MAX) };

/// `octavo data [status|hash|track|inputs]`.
pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = cliargs::parse(&args[1..], &SPEC)?;
    let action = a.positional.first().map_or("status", String::as_str);
    if !matches!(action, "status" | "hash" | "track" | "inputs") {
        return Err(format!("no such action: {action}"));
    }
    let files = a.positional.get(1..).unwrap_or_default();
    let cfg = load_config(a.config(), None)?;
    let lang = i18n::language();
    match action {
        "inputs" => inputs::run(&cfg, files.first().map(String::as_str), a.flag("--json"), lang),
        "track" => track(&cfg, files, lang),
        "hash" => {
            let (n, p) = write(&cfg)?;
            let slots = slot_map(&[("n", Value::from(n)), ("path", Value::String(p.to_string_lossy().into_owned()))]);
            println!("{}", tr_slots("Recorded fingerprints for {n} {n|file|files} in {path}", lang, &slots));
            println!(
                "  {}",
                tr("Keep this file in git — data/ itself is not, so this is the only record there will be", lang)
            );
            Ok(ExitCode::SUCCESS)
        }
        _ => status(&cfg, lang),
    }
}
