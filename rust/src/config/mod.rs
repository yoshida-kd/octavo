//! Port of Octavo's settings reading (`octavo/config.py::load`).
//!
//! Handles clean `octavo.toml` (and `*.toml`) loads only. Whenever Python would print a warning,
//! exit with an error, or require unported validation (such as `octavo.config.py`, custom
//! `japanese_citation_forms`, custom `poster_*` layout settings, or invalid `inputs`), this module
//! refuses (`{"refused": true}`) so Python handles the load instead.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Component, MAIN_SEPARATOR, Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::prepare::md as mdlib;

#[cfg(test)]
mod cases;

/// Marker returned when the Rust port declines to load a config and hands it back to Python.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused;

const OLD_CONFIG_FILE: &str = "octavo.config.py";
const DEFAULT_JA_FORMS: &[&str] = &["standard", "fullwidth", "period"];
const DICT_MERGE_KEYS: &[&str] = &["out_dirs", "figure_ext", "meta", "theorem_envs"];
const LIST_VALIDATE_KEYS: &[&str] = &[
    "analysis",
    "analysis_deps",
    "analysis_args",
    "lint_accepted",
    "anonymous_drop_meta",
    "replication_exclude",
];

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct BackendAttrs {
    pub always_standalone: bool,
    pub anonymous_guard: String,
    pub binary: bool,
    pub default_figure_ext: String,
    pub ext: String,
    #[serde(default)]
    pub figure_box: Option<String>,
    pub fixed_numbering: bool,
    pub handout_layout: bool,
    pub is_slides: bool,
    pub keeps_notes: bool,
    pub label: String,
    pub main_name: String,
    pub makes_reference_sheet: bool,
    pub min_pandoc: (u32, u32),
    pub name: String,
    pub name_suffix: String,
    pub notes_mark: Option<String>,
    pub notes_wrap: Option<(String, String)>,
    pub numbers_itself: bool,
    pub on_screen: bool,
    pub pandoc_to: String,
    pub places_bibliography: bool,
    pub select_mark: Option<(String, String, Vec<String>)>,
    pub session_tag: String,
    pub table_ext: String,
    pub tidy_headings: bool,
    pub wants_abstract_file: bool,
}

#[derive(Debug, Deserialize)]
struct Tables {
    defaults: Map<String, Value>,
    backends: Vec<String>,
    profiles: Vec<String>,
    outputs: Map<String, Value>,
    slide_outputs: Vec<String>,
    key_aliases: Map<String, Value>,
    path_keys: Vec<String>,
    doc_keys: Vec<String>,
    slide_bib: Vec<String>,
    translation_shared_keys: Vec<String>,
    translation_langs: Vec<String>,
    lang_derived: Vec<String>,
    list_doc_keys: Vec<String>,
    int_doc_keys: Vec<String>,
    bool_doc_keys: Vec<String>,
    always_standalone: Vec<String>,
    backend_attrs: HashMap<String, BackendAttrs>,
    config_file: String,
}

struct TableIndex {
    raw: Tables,
    outputs: HashMap<String, String>,
    output_of: HashMap<String, String>,
    key_aliases: HashMap<String, String>,
    backends: HashSet<String>,
    profiles: HashSet<String>,
    slide_outputs: HashSet<String>,
    doc_keys_set: HashSet<String>,
    slide_bib: HashSet<String>,
    translation_shared_keys: HashSet<String>,
    list_doc_keys: HashSet<String>,
    int_doc_keys: HashSet<String>,
    bool_doc_keys: HashSet<String>,
    always_standalone: HashSet<String>,
}

static TABLES: LazyLock<TableIndex> = LazyLock::new(|| {
    let raw: Tables =
        serde_json::from_str(include_str!("tables.json")).expect("valid tables.json");
    let mut outputs = HashMap::new();
    let mut output_of = HashMap::new();
    for (k, v) in &raw.outputs {
        let b = v.as_str().expect("outputs value is string").to_string();
        output_of.insert(b.clone(), k.clone());
        outputs.insert(k.clone(), b);
    }
    let key_aliases = raw
        .key_aliases
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("alias value is string").to_string()))
        .collect();
    let backends = raw.backends.iter().cloned().collect();
    let profiles = raw.profiles.iter().cloned().collect();
    let slide_outputs = raw.slide_outputs.iter().cloned().collect();
    let doc_keys_set = raw.doc_keys.iter().cloned().collect();
    let slide_bib = raw.slide_bib.iter().cloned().collect();
    let translation_shared_keys = raw.translation_shared_keys.iter().cloned().collect();
    let list_doc_keys = raw.list_doc_keys.iter().cloned().collect();
    let int_doc_keys = raw.int_doc_keys.iter().cloned().collect();
    let bool_doc_keys = raw.bool_doc_keys.iter().cloned().collect();
    let always_standalone = raw.always_standalone.iter().cloned().collect();
    TableIndex {
        raw,
        outputs,
        output_of,
        key_aliases,
        backends,
        profiles,
        slide_outputs,
        doc_keys_set,
        slide_bib,
        translation_shared_keys,
        list_doc_keys,
        int_doc_keys,
        bool_doc_keys,
        always_standalone,
    }
});

static FONTSIZE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\d+(?:\.\d+)?pt\z").unwrap());
static ACCENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A#[0-9A-Fa-f]{6}\z").unwrap());
static INPUT_NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z][A-Za-z0-9_-]+\z").unwrap());

fn tables() -> &'static TableIndex {
    &TABLES
}

/// Output name (`pdf`) or backend name (`typst`) -> backend name, or `None` if unknown.
pub fn backend_of(name: &str) -> Option<&'static str> {
    let t = tables();
    if let Some(b) = t.outputs.get(name) {
        return Some(b.as_str());
    }
    t.backends.get(name).map(String::as_str)
}

/// Backend name (`typst`) -> output name (`pdf`), or `None` if not mapped.
pub fn output_of(backend: &str) -> Option<&'static str> {
    tables().output_of.get(backend).map(String::as_str)
}

/// Default value for a config key from `config.DEFAULTS` (`tables.json`).
pub fn default_value(key: &str) -> Option<&'static Value> {
    tables().raw.defaults.get(key)
}

/// User-facing output names in `config.OUTPUTS` order (`tables.json`).
pub fn output_names() -> Vec<&'static str> {
    tables().raw.outputs.keys().map(String::as_str).collect()
}

/// Backend names in `config.BACKENDS` order (`tables.json`).
pub fn backend_names() -> Vec<&'static str> {
    tables().raw.backends.iter().map(String::as_str).collect()
}

/// Plain attributes for a backend from `tables.json` (`backend_attrs`).
pub fn backend_attrs(name: &str) -> Option<&'static BackendAttrs> {
    tables().raw.backend_attrs.get(name)
}

/// Crossref numbering mode (`octavo/config.py::numbering`).
pub fn numbering(value: Option<&str>, profile: &str) -> String {
    match value {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => {
            if profile == "paper" {
                "document".to_string()
            } else {
                "section".to_string()
            }
        }
    }
}

/// Rename deprecated keys via `KEY_ALIASES`. If both old and new are present, the new key wins.
pub fn renamed(values: &Map<String, Value>) -> Map<String, Value> {
    let aliases = &tables().key_aliases;
    let mut out = Map::new();
    for (k, v) in values {
        match aliases.get(k) {
            None => {
                out.insert(k.clone(), v.clone());
            }
            Some(new_k) => {
                if !values.contains_key(new_k) {
                    out.insert(new_k.clone(), v.clone());
                }
            }
        }
    }
    out
}

/// Language-derived defaults (`ja` | `en`) for the requested keys.
pub fn lang_defaults<'a>(
    lang: &str,
    keys: impl IntoIterator<Item = &'a str>,
) -> Map<String, Value> {
    let ja = lang == "ja";
    let mut out = Map::new();
    for k in keys {
        let val = match k {
            "latex_documentclass" => {
                if ja {
                    "ltjsarticle"
                } else {
                    "article"
                }
            }
            "csl_locale" => {
                if ja {
                    "ja-JP"
                } else {
                    "en-US"
                }
            }
            "reference_section_title" => {
                if ja {
                    "参考文献"
                } else {
                    "References"
                }
            }
            _ => continue,
        };
        out.insert(k.to_string(), Value::String(val.to_string()));
    }
    out
}

/// Normalize `slides_bibliography` as Python's `slide_bib()` does.
pub fn slide_bib(val: &Value) -> Option<String> {
    match slide_bib_value(val) {
        Value::Null => None,
        Value::String(s) => Some(s),
        other => Some(fm_py_str(&other)),
    }
}

/// Ratcliff/Obershelp ratio matching Python's `difflib.SequenceMatcher(None, a, b).ratio()`.
fn difflib_ratio(a: &str, b: &str) -> f64 {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    let total = av.len() + bv.len();
    if total == 0 {
        return 1.0;
    }
    fn longest_match(a: &[char], b: &[char], alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
        let mut best_i = alo;
        let mut best_j = blo;
        let mut best_size = 0;
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for (i, &ac) in a.iter().enumerate().take(ahi).skip(alo) {
            let mut new_j2len: HashMap<usize, usize> = HashMap::new();
            for (j, &bc) in b.iter().enumerate().take(bhi).skip(blo) {
                if ac == bc {
                    let k = j2len.get(&j.wrapping_sub(1)).copied().unwrap_or(0) + 1;
                    new_j2len.insert(j, k);
                    if k > best_size {
                        best_i = i + 1 - k;
                        best_j = j + 1 - k;
                        best_size = k;
                    }
                }
            }
            j2len = new_j2len;
        }
        (best_i, best_j, best_size)
    }
    let mut queue = vec![(0usize, av.len(), 0usize, bv.len())];
    let mut matches = 0usize;
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = longest_match(&av, &bv, alo, ahi, blo, bhi);
        if k > 0 {
            matches += k;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    (2.0 * matches as f64) / (total as f64)
}

/// Port of `octavo/config.py::doc_setting_typos` on already-read text.
pub fn doc_setting_typos_text(text: &str) -> Vec<(String, String)> {
    let meta = mdlib::parse_front_matter(text);
    let t = tables();
    let mut out = Vec::new();
    for k in meta.keys() {
        if t.doc_keys_set.contains(k) || t.key_aliases.contains_key(k) {
            continue;
        }
        let needle = k.replace('-', "_").to_lowercase();
        let mut best: Option<(f64, &str)> = None;
        for cand in &t.raw.doc_keys {
            let r = difflib_ratio(&needle, cand);
            if r >= 0.7 && best.is_none_or(|(br, bc)| r > br || (r == br && cand.as_str() > bc)) {
                best = Some((r, cand.as_str()));
            }
        }
        if let Some((_, near)) = best {
            out.push((k.clone(), near.to_string()));
        }
    }
    out
}

/// Port of `octavo/config.py::doc_setting_typos`.
pub fn doc_setting_typos(src: &Path) -> Vec<(String, String)> {
    let Ok(Some(text)) = read_text_opt(src) else {
        return Vec::new();
    };
    doc_setting_typos_text(&text)
}

/// Normalize `slides_bibliography` as Python's `slide_bib()` does.
fn slide_bib_value(val: &Value) -> Value {
    match val {
        Value::Bool(true) => Value::String("slide".to_string()),
        Value::Bool(false) => Value::String("off".to_string()),
        Value::String(s) => {
            let v = py_strip(s).to_lowercase();
            let mapped = match v.as_str() {
                "true" | "yes" => "slide",
                "false" | "no" | "none" => "off",
                _ => v.as_str(),
            };
            Value::String(mapped.to_string())
        }
        other => other.clone(),
    }
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '\x1c'..='\x1f'))
}

fn normalize_newlines(s: String) -> String {
    if !s.contains('\r') {
        return s;
    }
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Read a UTF-8 text file with Python universal newline translation.
/// Returns `Ok(None)` on filesystem errors (matching Python's `except OSError`), and
/// `Err(Refused)` on invalid UTF-8.
fn read_text_opt(path: &Path) -> Result<Option<String>, Refused> {
    match fs::read(path) {
        Ok(bytes) => {
            let s = String::from_utf8(bytes).map_err(|_| Refused)?;
            Ok(Some(normalize_newlines(s)))
        }
        Err(_) => Ok(None),
    }
}

/// Format a front-matter value as Python's `str(v)` does.
fn fm_py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(arr) => {
            let items: Vec<String> = arr
                .iter()
                .map(|x| match x {
                    Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
                    other => fm_py_str(other),
                })
                .collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(_) => v.to_string(),
    }
}

fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().map(|i| i != 0).or_else(|| n.as_f64().map(|f| f != 0.0)).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// Document-level settings from a manuscript's YAML front matter (`DOC_KEYS` only, coerced).
pub fn doc_settings(src: &Path, text: Option<&str>) -> Result<Map<String, Value>, Refused> {
    let owned: String;
    let body = match text {
        Some(t) => t,
        None => match read_text_opt(src)? {
            Some(s) => {
                owned = s;
                &owned
            }
            None => return Ok(Map::new()),
        },
    };
    let meta_raw = mdlib::parse_front_matter(body);
    let meta_renamed = renamed(&meta_raw);
    let t = tables();
    let mut meta = Map::new();
    for (k, v) in meta_renamed {
        let underscored = k.replace('-', "_");
        let key = if t.doc_keys_set.contains(&underscored) {
            underscored
        } else {
            k
        };
        meta.insert(key, v);
    }

    let mut out = Map::new();
    for k in &t.raw.doc_keys {
        let Some(v) = meta.get(k) else {
            continue;
        };
        if k == "outputs" || k == "targets" {
            let raw_items: Vec<String> = match v {
                Value::String(s) => vec![s.clone()],
                Value::Array(arr) => arr.iter().map(fm_py_str).collect(),
                _ => return Err(Refused),
            };
            let items: Vec<String> = raw_items
                .into_iter()
                .map(|x| py_strip(&x).to_string())
                .filter(|x| !x.is_empty())
                .collect();
            if items.is_empty() {
                return Err(Refused);
            }
            let mut dedup = Vec::new();
            let mut seen = HashSet::new();
            for x in &items {
                let Some(b) = backend_of(x) else {
                    return Err(Refused);
                };
                if seen.insert(b) {
                    dedup.push(Value::String(b.to_string()));
                }
            }
            out.insert(k.clone(), Value::Array(dedup));
            continue;
        }
        if k == "writing" || k == "writing_off" {
            let raw_items: Vec<String> = match v {
                Value::String(s) => vec![s.clone()],
                Value::Array(arr) => arr.iter().map(fm_py_str).collect(),
                _ => return Err(Refused),
            };
            let items: Vec<String> = raw_items
                .into_iter()
                .map(|x| py_strip(&x).to_string())
                .filter(|x| !x.is_empty())
                .collect();
            let lower: Vec<String> = items.iter().map(|x| x.to_lowercase()).collect();
            if k == "writing"
                && (lower.is_empty()
                    || matches!(
                        lower.as_slice(),
                        [single] if matches!(single.as_str(), "none" | "null" | "~")
                    ))
            {
                out.insert(k.clone(), Value::Null);
            } else {
                let filtered: Vec<Value> = items
                    .into_iter()
                    .filter(|x| !matches!(x.to_lowercase().as_str(), "none" | "null" | "~"))
                    .map(Value::String)
                    .collect();
                out.insert(k.clone(), Value::Array(filtered));
            }
            continue;
        }
        if t.list_doc_keys.contains(k)
            && let Value::Array(arr) = v
        {
            let items = arr
                .iter()
                .map(|x| Value::String(py_strip(&fm_py_str(x)).to_string()))
                .collect();
            out.insert(k.clone(), Value::Array(items));
            continue;
        }
        let s = py_strip(&fm_py_str(v)).to_string();
        if k == "lang" {
            let head: String = s.chars().take(2).collect::<String>().to_lowercase();
            if head == "ja" || head == "en" {
                out.insert(k.clone(), Value::String(head));
            }
            continue;
        }
        if k == "slides_bibliography" {
            if s.is_empty() {
                out.insert(k.clone(), Value::Null);
            } else {
                out.insert(k.clone(), slide_bib_value(&Value::String(s)));
            }
            continue;
        }
        let low = s.to_lowercase();
        if matches!(low.as_str(), "none" | "null" | "~" | "") {
            out.insert(k.clone(), Value::Null);
        } else if t.int_doc_keys.contains(k) {
            let cleaned = s.replace(',', "");
            let n: i64 = cleaned.parse().map_err(|_| Refused)?;
            out.insert(k.clone(), Value::Number(n.into()));
        } else if t.bool_doc_keys.contains(k) {
            match low.as_str() {
                "true" | "yes" => {
                    out.insert(k.clone(), Value::Bool(true));
                }
                "false" | "no" => {
                    out.insert(k.clone(), Value::Bool(false));
                }
                _ => return Err(Refused),
            }
        } else {
            out.insert(k.clone(), Value::String(s));
        }
    }
    Ok(out)
}

/// Derive a document's profile from its targets and sibling `main.typ` / `main.tex`.
pub fn derive_profile(src: &Path, targets: &[String]) -> String {
    let t = tables();
    if !targets.is_empty()
        && targets.iter().all(|b| {
            t.output_of
                .get(b)
                .is_some_and(|o| t.slide_outputs.contains(o))
        })
    {
        return "slides".to_string();
    }
    if !targets.is_empty()
        && targets
            .iter()
            .all(|b| t.output_of.get(b).is_some_and(|o| o == "poster"))
    {
        return "poster".to_string();
    }
    if let Some(folder) = src.parent()
        && (folder.join("main.typ").is_file() || folder.join("main.tex").is_file())
    {
        return "paper".to_string();
    }
    "handout".to_string()
}

/// Captures matched by `*` in `pattern` against a POSIX relative path (`rel`).
pub fn glob_captures(pattern: &str, rel_posix: &str) -> Vec<String> {
    let mut rx = String::from(r"\A");
    for c in pattern.chars() {
        match c {
            '*' => rx.push_str("([^/]*)"),
            '?' => rx.push_str("[^/]"),
            other => rx.push_str(&regex::escape(&other.to_string())),
        }
    }
    rx.push_str(r"\z");
    let Ok(re) = Regex::new(&rx) else {
        return Vec::new();
    };
    let Some(caps) = re.captures(rel_posix) else {
        return Vec::new();
    };
    caps.iter()
        .skip(1)
        .map(|m| m.map_or_else(String::new, |x| x.as_str().to_string()))
        .collect()
}

/// Replace `*` placeholders in `pattern` sequentially with `stars`.
pub fn fill_stars(pattern: &str, stars: &[String]) -> String {
    let mut it = stars.iter();
    let mut out = String::with_capacity(pattern.len());
    for c in pattern.chars() {
        if c == '*' {
            if let Some(s) = it.next() {
                out.push_str(s);
            } else {
                out.push('*');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Resolve a path like Python's `Path.resolve(strict=False)`: absolutize, resolve symlinks along
/// existing prefixes, and lexically normalize `.` and `..` even for non-existent tails.
pub fn py_resolve(path: &Path) -> Result<PathBuf, Refused> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir().map_err(|_| Refused)?.join(path)
    };

    enum Step {
        Prefix(OsString),
        Root,
        Parent,
        Normal(OsString),
    }

    fn push_components(stack: &mut Vec<Step>, p: &Path) {
        let mut steps = Vec::new();
        for c in p.components() {
            match c {
                Component::Prefix(pre) => steps.push(Step::Prefix(pre.as_os_str().to_os_string())),
                Component::RootDir => steps.push(Step::Root),
                Component::CurDir => {}
                Component::ParentDir => steps.push(Step::Parent),
                Component::Normal(s) => steps.push(Step::Normal(s.to_os_string())),
            }
        }
        steps.reverse();
        stack.extend(steps);
    }

    let mut stack = Vec::new();
    push_components(&mut stack, &abs);

    let mut resolved = PathBuf::new();
    let mut symlinks = 0usize;

    while let Some(step) = stack.pop() {
        match step {
            Step::Prefix(pre) => {
                resolved = PathBuf::from(pre);
            }
            Step::Root => {
                if resolved.as_os_str().is_empty() {
                    resolved = PathBuf::from(MAIN_SEPARATOR.to_string());
                } else {
                    resolved.push(MAIN_SEPARATOR.to_string());
                }
            }
            Step::Parent => {
                resolved.pop();
            }
            Step::Normal(name) => {
                let cand = resolved.join(&name);
                match fs::symlink_metadata(&cand) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        symlinks += 1;
                        if symlinks > 40 {
                            return Err(Refused);
                        }
                        let target = fs::read_link(&cand).map_err(|_| Refused)?;
                        if target.is_absolute() {
                            resolved.clear();
                        }
                        push_components(&mut stack, &target);
                    }
                    _ => {
                        resolved = cand;
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    {
        resolved = windows_long_path(&resolved);
    }
    Ok(resolved)
}

/// Windows: what `os.path.realpath` (so `Path.resolve`) gives there — the longest existing
/// ancestor as the file system names it (long names for 8.3 short ones such as `RUNNER~1`, the
/// stored letter case), without the `\\?\` prefix, with the rest of the path appended.
#[cfg(windows)]
fn windows_long_path(p: &Path) -> PathBuf {
    let mut base = p.to_path_buf();
    let mut rest: Vec<OsString> = Vec::new();
    loop {
        if let Ok(found) = fs::canonicalize(&base) {
            let s = found.to_string_lossy();
            let s = match s.strip_prefix(r"\\?\UNC\") {
                Some(unc) => format!(r"\\{unc}"),
                None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(),
            };
            let mut out = PathBuf::from(s);
            for r in rest.iter().rev() {
                out.push(r);
            }
            return out;
        }
        match (base.file_name().map(|n| n.to_os_string()), base.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                base = parent.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

fn fnmatch_regex(pat: &str) -> Result<Regex, Refused> {
    let chars: Vec<char> = pat.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut rx = String::from(r"(?s)\A");
    while i < n {
        let c = chars[i];
        i += 1;
        match c {
            '*' => rx.push_str(".*"),
            '?' => rx.push('.'),
            '[' => {
                let mut j = i;
                if j < n && chars[j] == '!' {
                    j += 1;
                }
                if j < n && chars[j] == ']' {
                    j += 1;
                }
                while j < n && chars[j] != ']' {
                    j += 1;
                }
                if j >= n {
                    rx.push_str(r"\[");
                } else {
                    rx.push('[');
                    let mut k = i;
                    if k < j && chars[k] == '!' {
                        rx.push('^');
                        k += 1;
                    }
                    for (idx, &sc) in chars.iter().enumerate().take(j).skip(k) {
                        if sc == '\\'
                            || sc == '['
                            || sc == ']'
                            || (sc == '^' && idx == k)
                            || (sc == '-' && (idx == k || idx + 1 == j))
                        {
                            rx.push('\\');
                        }
                        rx.push(sc);
                    }
                    rx.push(']');
                    i = j + 1;
                }
            }
            other => rx.push_str(&regex::escape(&other.to_string())),
        }
    }
    rx.push_str(r"\z");
    Regex::new(&rx).map_err(|_| Refused)
}

fn has_glob_magic(s: &str) -> bool {
    s.contains('*') || s.contains('?') || s.contains('[')
}

/// Python-compatible `Path(root).glob(pattern)`, sorted component-by-component.
pub fn py_glob(root: &Path, pattern: &str) -> Result<Vec<PathBuf>, Refused> {
    if pattern.is_empty() || pattern.starts_with('/') {
        return Err(Refused);
    }
    let parts: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return Err(Refused);
    }

    let mut current: Vec<PathBuf> = vec![root.to_path_buf()];
    for (idx, part) in parts.iter().enumerate() {
        let is_last = idx + 1 == parts.len();
        let mut next: Vec<PathBuf> = Vec::new();
        if *part == "**" {
            let mut stack: Vec<PathBuf> = current;
            while let Some(dir) = stack.pop() {
                if !dir.is_dir() {
                    continue;
                }
                next.push(dir.clone());
                let Ok(entries) = fs::read_dir(&dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        stack.push(p);
                    }
                }
            }
        } else if *part == "." {
            for dir in current {
                if dir.is_dir() {
                    next.push(dir);
                }
            }
        } else if !has_glob_magic(part) {
            for dir in current {
                let cand = dir.join(part);
                if is_last {
                    if fs::symlink_metadata(&cand).is_ok() {
                        next.push(cand);
                    }
                } else if cand.is_dir() {
                    next.push(cand);
                }
            }
        } else {
            let re = fnmatch_regex(part)?;
            for dir in current {
                let Ok(entries) = fs::read_dir(&dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let fname = entry.file_name();
                    let Some(name_str) = fname.to_str() else {
                        continue;
                    };
                    if !re.is_match(name_str) {
                        continue;
                    }
                    let p = entry.path();
                    if is_last || p.is_dir() {
                        next.push(p);
                    }
                }
            }
        }
        current = next;
    }

    // Deduplicate (relevant when `**` is used) and sort component-by-component as Python's `Path` does.
    let mut seen: HashSet<PathBuf> = HashSet::new();
    current.retain(|p| seen.insert(p.clone()));
    current.sort_by_key(|a| path_cmp_key(a));
    Ok(current)
}

fn path_cmp_key(p: &Path) -> Vec<String> {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect()
}

fn toml_to_json(val: toml::Value) -> Result<Value, Refused> {
    match val {
        toml::Value::String(s) => {
            if s.eq_ignore_ascii_case("none") {
                Ok(Value::Null)
            } else {
                Ok(Value::String(s))
            }
        }
        toml::Value::Integer(i) => Ok(Value::Number(i.into())),
        toml::Value::Float(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .ok_or(Refused),
        toml::Value::Boolean(b) => Ok(Value::Bool(b)),
        toml::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for x in arr {
                out.push(toml_to_json(x)?);
            }
            Ok(Value::Array(out))
        }
        toml::Value::Table(tbl) => {
            let mut map = Map::new();
            for (k, v) in tbl {
                map.insert(k, toml_to_json(v)?);
            }
            Ok(Value::Object(map))
        }
        toml::Value::Datetime(_) => Err(Refused),
    }
}

/// Find the config file in `folder` (`octavo.toml` first, then `octavo.config.py`).
pub fn find(folder: &Path) -> Option<PathBuf> {
    let primary = &tables().raw.config_file;
    for name in [primary.as_str(), OLD_CONFIG_FILE] {
        let p = folder.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Resolve a config file or folder path as `octavo/config.py::resolve` does.
pub fn resolve(path: Option<&Path>) -> Result<PathBuf, Refused> {
    let p = py_resolve(path.unwrap_or_else(|| Path::new(".")))?;
    let primary = &tables().raw.config_file;
    if p.is_dir() {
        return Ok(find(&p).unwrap_or_else(|| p.join(primary)));
    }
    let name = p.file_name().and_then(|n| n.to_str());
    if !p.exists() && matches!(name, Some(n) if n == primary || n == OLD_CONFIG_FILE) {
        if let Some(parent) = p.parent()
            && let Some(found) = find(parent)
        {
            return Ok(found);
        }
        return Ok(p);
    }
    Ok(p)
}

#[derive(Debug, Clone)]
pub struct Document {
    pub name: String,
    pub src: PathBuf,
    pub profile: String,
    pub targets: Vec<String>,
    pub appendix: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub meta: Map<String, Value>,
    pub sessions: bool,
    pub part: Option<String>,
    pub config_targets: Vec<String>,
    pub derived: bool,
    pub translation_of: Option<String>,
    pub lang: Option<String>,
}

impl Document {
    /// User-facing output names for this document (`Document.outputs`).
    pub fn outputs(&self) -> Vec<String> {
        self.targets
            .iter()
            .map(|b| output_of(b).unwrap_or(b.as_str()).to_string())
            .collect()
    }

    /// User-facing output names configured in `octavo.toml` (`Document.config_outputs`).
    pub fn config_outputs(&self) -> Vec<String> {
        self.config_targets
            .iter()
            .map(|b| output_of(b).unwrap_or(b.as_str()).to_string())
            .collect()
    }

    fn to_fields_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("name".into(), Value::String(self.name.clone()));
        m.insert("src".into(), Value::String(self.src.to_string_lossy().into_owned()));
        m.insert("profile".into(), Value::String(self.profile.clone()));
        m.insert(
            "targets".into(),
            Value::Array(self.targets.iter().cloned().map(Value::String).collect()),
        );
        m.insert(
            "appendix".into(),
            self.appendix
                .as_ref()
                .map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())),
        );
        m.insert(
            "out".into(),
            self.out
                .as_ref()
                .map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())),
        );
        m.insert("meta".into(), Value::Object(self.meta.clone()));
        m.insert("sessions".into(), Value::Bool(self.sessions));
        m.insert(
            "part".into(),
            self.part.as_ref().map_or(Value::Null, |s| Value::String(s.clone())),
        );
        m.insert(
            "config_targets".into(),
            Value::Array(
                self.config_targets
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
        m.insert("derived".into(), Value::Bool(self.derived));
        m.insert(
            "translation_of".into(),
            self.translation_of
                .as_ref()
                .map_or(Value::Null, |s| Value::String(s.clone())),
        );
        m.insert(
            "lang".into(),
            self.lang.as_ref().map_or(Value::Null, |s| Value::String(s.clone())),
        );
        m
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub root: PathBuf,
    pub source: Option<PathBuf>,
    pub values: Map<String, Value>,
    pub explicit: BTreeSet<String>,
    pub doc_explicit: BTreeSet<String>,
    derived_lang_keys: HashSet<String>,
    pub documents: Vec<Document>,
}

impl Config {
    pub fn from_values(root: PathBuf, raw_values: Map<String, Value>) -> Result<Self, Refused> {
        let t = tables();
        let values = renamed(&raw_values);
        let explicit: BTreeSet<String> = values.keys().cloned().collect();

        // Unknown keys cause Python to print a warning -> refuse.
        for k in values.keys() {
            if !t.raw.defaults.contains_key(k) {
                return Err(Refused);
            }
        }

        let mut v = t.raw.defaults.clone();
        for (k, val) in &values {
            v.insert(k.clone(), val.clone());
        }

        for &k in DICT_MERGE_KEYS {
            let mut own = match values.get(k) {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(m)) => m.clone(),
                Some(Value::Array(a)) if a.is_empty() => Map::new(),
                _ => return Err(Refused),
            };
            if k == "out_dirs" || k == "figure_ext" {
                let mut mapped = Map::new();
                for (ok, ov) in own {
                    let key = backend_of(&ok).map_or(ok, str::to_string);
                    mapped.insert(key, ov);
                }
                own = mapped;
            }
            let mut merged = t.raw.defaults[k].as_object().expect("default dict").clone();
            for (ok, ov) in own {
                merged.insert(ok, ov);
            }
            v.insert(k.to_string(), Value::Object(merged));
        }

        for k in &t.raw.path_keys {
            if let Some(val) = v.get(k)
                && !val.is_null()
            {
                let Some(s) = val.as_str() else {
                    return Err(Refused);
                };
                let resolved = py_resolve(&root.join(s))?;
                v.insert(
                    k.clone(),
                    Value::String(resolved.to_string_lossy().into_owned()),
                );
            }
        }

        let mut resolved_out_dirs = Map::new();
        let out_dirs_obj = v["out_dirs"].as_object().ok_or(Refused)?;
        for (k, pval) in out_dirs_obj {
            let Some(pstr) = pval.as_str() else {
                return Err(Refused);
            };
            let resolved = py_resolve(&root.join(pstr))?;
            resolved_out_dirs.insert(
                k.clone(),
                Value::String(resolved.to_string_lossy().into_owned()),
            );
        }
        v.insert("out_dirs".to_string(), Value::Object(resolved_out_dirs));

        let derived_lang_keys: HashSet<String> = t
            .raw
            .lang_derived
            .iter()
            .filter(|k| v.get(*k).is_none_or(Value::is_null))
            .cloned()
            .collect();
        let lang_str = v.get("lang").and_then(Value::as_str).unwrap_or("");
        for (dk, dv) in lang_defaults(lang_str, derived_lang_keys.iter().map(String::as_str)) {
            v.insert(dk, dv);
        }

        let doc_spec = match values.get("documents") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(Value::Array(a)) if a.is_empty() => Map::new(),
            _ => return Err(Refused),
        };

        let mut cfg = Self {
            root,
            source: None,
            values: v,
            explicit,
            doc_explicit: BTreeSet::new(),
            derived_lang_keys,
            documents: Vec::new(),
        };
        cfg.validate()?;
        cfg.documents = cfg.build_documents(&doc_spec)?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<(), Refused> {
        let v = &self.values;
        let t = tables();

        // lang
        if !matches!(v.get("lang").and_then(Value::as_str), Some("ja" | "en")) {
            return Err(Refused);
        }

        // crossref_numbering
        match v.get("crossref_numbering") {
            Some(Value::Null) | None => {}
            Some(Value::String(s)) if s == "section" || s == "document" => {}
            _ => return Err(Refused),
        }

        // ai_url
        match v.get("ai_url") {
            Some(Value::Null) | None => {}
            Some(Value::String(s)) if s.starts_with("http://") || s.starts_with("https://") => {}
            _ => return Err(Refused),
        }

        // ai_timeout
        if !v
            .get("ai_timeout")
            .and_then(Value::as_i64)
            .is_some_and(|n| n > 0)
        {
            return Err(Refused);
        }

        // revise_sentence_words, revise_sentence_chars
        for k in ["revise_sentence_words", "revise_sentence_chars"] {
            if !v.get(k).and_then(Value::as_i64).is_some_and(|n| n >= 0) {
                return Err(Refused);
            }
        }

        // ai_allow, ai_private
        for k in ["ai_allow", "ai_private"] {
            let Some(arr) = v.get(k).and_then(Value::as_array) else {
                return Err(Refused);
            };
            if !arr.iter().all(Value::is_string) {
                return Err(Refused);
            }
        }

        // typst_citations
        if !matches!(
            v.get("typst_citations").and_then(Value::as_str),
            Some("csl" | "native")
        ) {
            return Err(Refused);
        }

        // slides_aspect
        if !matches!(
            v.get("slides_aspect").and_then(Value::as_str),
            Some("16-9" | "4-3")
        ) {
            return Err(Refused);
        }

        // slides_numbering
        if !matches!(
            v.get("slides_numbering"),
            None | Some(Value::Null) | Some(Value::String(_))
        ) {
            return Err(Refused);
        }

        // hyphenated_initials
        if !matches!(
            v.get("hyphenated_initials").and_then(Value::as_str),
            Some("first" | "style")
        ) {
            return Err(Refused);
        }

        // hyphenated_initials_by_entry
        match v.get("hyphenated_initials_by_entry") {
            Some(Value::Object(m))
                if m.values()
                    .all(|x| matches!(x.as_str(), Some("first" | "style"))) => {}
            _ => return Err(Refused),
        }

        // first_section
        if !v
            .get("first_section")
            .and_then(Value::as_i64)
            .is_some_and(|n| n >= 0)
        {
            return Err(Refused);
        }

        // slides_bibliography
        if let Some(sb) = v.get("slides_bibliography")
            && !sb.is_null()
        {
            let norm = slide_bib_value(sb);
            let Some(s) = norm.as_str() else {
                return Err(Refused);
            };
            if !t.slide_bib.contains(s) {
                return Err(Refused);
            }
        }

        // japanese_citation_forms / japanese-forms.json override (refusal rule)
        match v.get("japanese_citation_forms") {
            None | Some(Value::Null) => {}
            Some(Value::Object(m)) if m.is_empty() => {}
            _ => return Err(Refused),
        }
        if self
            .root
            .join("templates/citations/japanese-forms.json")
            .is_file()
        {
            return Err(Refused);
        }
        let Some(jcf) = v.get("japanese_citation_form").and_then(Value::as_str) else {
            return Err(Refused);
        };
        if !DEFAULT_JA_FORMS.contains(&jcf) {
            return Err(Refused);
        }

        // slide_level
        match v.get("slide_level") {
            None | Some(Value::Null) => {}
            Some(val) => {
                if !val.as_i64().is_some_and(|n| (1..=6).contains(&n)) {
                    return Err(Refused);
                }
            }
        }

        // slide_deeper_headings
        if !matches!(
            v.get("slide_deeper_headings").and_then(Value::as_str),
            Some("subheading" | "slide")
        ) {
            return Err(Refused);
        }

        // slides_select, poster_select
        for k in ["slides_select", "poster_select"] {
            if !matches!(v.get(k).and_then(Value::as_str), Some("all" | "marked")) {
                return Err(Refused);
            }
        }

        // poster_*: the checks config.py makes with typst_poster's paper_mm / grid_shape /
        // row_ratios. Values Python accepts pass (the poster build itself stays in Python);
        // anything doubtful is refused, as Python would warn
        if !poster_settings_valid(v) {
            return Err(Refused);
        }

        // pagebreak
        match v.get("pagebreak") {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if s == "session" || s == "section" => {}
            _ => return Err(Refused),
        }

        // fontsize
        let Some(fs_str) = v.get("fontsize").and_then(Value::as_str) else {
            return Err(Refused);
        };
        if !FONTSIZE_RE.is_match(fs_str) {
            return Err(Refused);
        }

        // slides_accent
        match v.get("slides_accent") {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if ACCENT_RE.is_match(s) => {}
            _ => return Err(Refused),
        }

        // out_dirs and figure_ext keys
        for k in ["out_dirs", "figure_ext"] {
            let Some(obj) = v.get(k).and_then(Value::as_object) else {
                return Err(Refused);
            };
            for bk in obj.keys() {
                if !t.backends.contains(bk) {
                    return Err(Refused);
                }
            }
        }

        // list keys
        for &k in LIST_VALIDATE_KEYS {
            if !v.get(k).is_some_and(Value::is_array) {
                return Err(Refused);
            }
        }

        // inputs (matches inputs.problems)
        if let Some(raw_inputs) = v.get("inputs")
            && is_truthy(raw_inputs)
        {
            let Some(obj) = raw_inputs.as_object() else {
                return Err(Refused);
            };
            for (name, where_val) in obj {
                if !INPUT_NAME_RE.is_match(name) {
                    return Err(Refused);
                }
                let Some(w) = where_val.as_str() else {
                    return Err(Refused);
                };
                if py_strip(w).is_empty() {
                    return Err(Refused);
                }
            }
        }

        Ok(())
    }

    fn build_documents(&self, spec: &Map<String, Value>) -> Result<Vec<Document>, Refused> {
        let t = tables();
        let mut docs: Vec<Document> = Vec::new();
        let mut by_name: HashMap<String, usize> = HashMap::new();

        if !spec.is_empty() {
            for (name, val) in spec {
                let Some(d) = val.as_object() else {
                    return Err(Refused);
                };
                let Some(src_pat) = d.get("src").and_then(Value::as_str) else {
                    return Err(Refused);
                };

                let derived = !d.contains_key("profile");
                let prof = match d.get("profile") {
                    None => "paper",
                    Some(p) => {
                        let Some(ps) = p.as_str() else {
                            return Err(Refused);
                        };
                        if !t.profiles.contains(ps) {
                            return Err(Refused);
                        }
                        ps
                    }
                };

                let listed_val = d.get("outputs").or_else(|| d.get("targets"));
                let common_targets: Vec<String> = match listed_val {
                    None => vec!["typst".to_string()],
                    Some(Value::Array(arr)) => {
                        let mut out = Vec::new();
                        let mut seen = HashSet::new();
                        for item in arr {
                            let Some(s) = item.as_str() else {
                                return Err(Refused);
                            };
                            let Some(b) = backend_of(s) else {
                                return Err(Refused);
                            };
                            if seen.insert(b) {
                                out.push(b.to_string());
                            }
                        }
                        out
                    }
                    Some(_) => return Err(Refused),
                };

                let ap: Option<&str> = match d.get("appendix") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) if s.is_empty() => None,
                    Some(Value::String(s)) => Some(s.as_str()),
                    Some(_) => return Err(Refused),
                };

                let common_out: Option<PathBuf> = match d.get("out") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) if s.is_empty() => None,
                    Some(Value::String(s)) => Some(py_resolve(&self.root.join(s))?),
                    Some(_) => return Err(Refused),
                };

                let common_meta: Map<String, Value> = match d.get("meta") {
                    None | Some(Value::Null) => Map::new(),
                    Some(Value::Object(m)) => m.clone(),
                    Some(Value::Array(a)) if a.is_empty() => Map::new(),
                    Some(_) => return Err(Refused),
                };

                let split = d
                    .get("sessions")
                    .or_else(|| d.get("split_slides"))
                    .is_some_and(is_truthy);

                let add_doc = |docs: &mut Vec<Document>,
                               by_name: &mut HashMap<String, usize>,
                               nm: String,
                               src: PathBuf,
                               appendix: Option<PathBuf>,
                               of: Option<String>,
                               lang: Option<String>|
                 -> Result<(), Refused> {
                    if by_name.contains_key(&nm) {
                        return Err(Refused);
                    }
                    let text = read_text_opt(&src)?.unwrap_or_default();
                    let mut own = doc_settings(&src, Some(&text))?;
                    if let Some(ref of_name) = of {
                        let main_src = &docs[by_name[of_name]].src;
                        let main_own = doc_settings(main_src, None)?;
                        let mut merged = Map::new();
                        for (mk, mv) in main_own {
                            if t.translation_shared_keys.contains(&mk) {
                                merged.insert(mk, mv);
                            }
                        }
                        for (ok, ov) in own {
                            merged.insert(ok, ov);
                        }
                        own = merged;
                    }
                    if let (Some(o), Some(tg)) = (own.get("outputs"), own.get("targets"))
                        && o != tg
                    {
                        // Python prints a warning to stderr -> refuse.
                        return Err(Refused);
                    }
                    let targets = extract_targets(own.get("outputs"))
                        .or_else(|| extract_targets(own.get("targets")))
                        .unwrap_or_else(|| common_targets.clone());
                    let sessions = match own.get("sessions") {
                        Some(Value::Bool(b)) => *b,
                        Some(Value::Null) | None => {
                            if split {
                                true
                            } else {
                                mdlib::has_session_markers_raw(&text)
                            }
                        }
                        Some(other) => is_truthy(other),
                    };
                    let profile = if derived {
                        derive_profile(&src, &targets)
                    } else {
                        prof.to_string()
                    };
                    let idx = docs.len();
                    by_name.insert(nm.clone(), idx);
                    docs.push(Document {
                        name: nm,
                        src,
                        profile,
                        targets,
                        appendix,
                        out: common_out.clone(),
                        meta: common_meta.clone(),
                        sessions,
                        part: None,
                        config_targets: common_targets.clone(),
                        derived,
                        translation_of: of,
                        lang,
                    });
                    Ok(())
                };

                if src_pat.ends_with('/') {
                    let trimmed = src_pat.trim_end_matches('/');
                    for folder in py_glob(&self.root, trimmed)? {
                        let Some(folder_name) = folder.file_name().and_then(|s| s.to_str()) else {
                            continue;
                        };
                        let main = folder.join(format!("{folder_name}.md"));
                        if !folder.is_dir() || !main.is_file() {
                            continue;
                        }
                        let nm = if name.contains('*') {
                            name.replace('*', folder_name)
                        } else {
                            folder_name.to_string()
                        };
                        let apx = folder.join(ap.unwrap_or("appendix.md"));
                        let resolved_apx = if apx.is_file() {
                            Some(py_resolve(&apx)?)
                        } else {
                            None
                        };
                        add_doc(
                            &mut docs,
                            &mut by_name,
                            nm.clone(),
                            py_resolve(&main)?,
                            resolved_apx,
                            None,
                            None,
                        )?;
                        for lg in &t.raw.translation_langs {
                            let other = folder.join(format!("{folder_name}.{lg}.md"));
                            if !other.is_file() {
                                continue;
                            }
                            let oapx = with_lang_suffix(&apx, lg);
                            let resolved_oapx = if oapx.is_file() {
                                Some(py_resolve(&oapx)?)
                            } else {
                                None
                            };
                            add_doc(
                                &mut docs,
                                &mut by_name,
                                format!("{nm}.{lg}"),
                                py_resolve(&other)?,
                                resolved_oapx,
                                Some(nm.clone()),
                                Some(lg.clone()),
                            )?;
                        }
                    }
                } else if has_glob_magic(src_pat) {
                    for p in py_glob(&self.root, src_pat)? {
                        let rel = p.strip_prefix(&self.root).map_err(|_| Refused)?;
                        let rel_posix = rel
                            .components()
                            .map(|c| c.as_os_str().to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("/");
                        let stars = glob_captures(src_pat, &rel_posix);
                        let stem = if let Some(first) = stars.first() {
                            first.clone()
                        } else {
                            p.file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("")
                                .to_string()
                        };
                        let nm = if name.contains('*') {
                            name.replace('*', &stem)
                        } else {
                            stem
                        };
                        let apx = if let Some(ap_pat) = ap {
                            let cand = self.root.join(fill_stars(ap_pat, &stars));
                            if cand.is_file() || !ap_pat.contains('*') {
                                Some(py_resolve(&cand)?)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        add_doc(&mut docs, &mut by_name, nm, py_resolve(&p)?, apx, None, None)?;
                    }
                } else {
                    let src = py_resolve(&self.root.join(src_pat))?;
                    let apx = match ap {
                        Some(a) => Some(py_resolve(&self.root.join(a))?),
                        None => None,
                    };
                    add_doc(&mut docs, &mut by_name, name.clone(), src, apx, None, None)?;
                }
            }
            return Ok(docs);
        }

        // No `documents` spec: fall back to draft / slides / handout.
        let path_of = |key: &str| -> Option<PathBuf> {
            self.values
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        };
        let draft = path_of("draft");
        let appendix = path_of("appendix");
        let slides = path_of("slides");
        let handout = path_of("handout");

        let make_default_doc =
            |name: &str, src: PathBuf, profile: &str, target: &str, apx: Option<PathBuf>| {
                Document {
                    name: name.to_string(),
                    src,
                    profile: profile.to_string(),
                    targets: vec![target.to_string()],
                    appendix: apx,
                    out: None,
                    meta: Map::new(),
                    sessions: false,
                    part: None,
                    // Python's Document dataclass defaults config_targets to ('typst',)
                    config_targets: vec!["typst".to_string()],
                    derived: false,
                    translation_of: None,
                    lang: None,
                }
            };

        if let Some(ref d) = draft
            && d.is_file()
        {
            docs.push(make_default_doc("paper", d.clone(), "paper", "typst", appendix.clone()));
        }
        if let Some(ref s) = slides
            && s.is_file()
        {
            docs.push(make_default_doc("slides", s.clone(), "slides", "typst-slides", None));
        }
        if let Some(ref h) = handout
            && h.is_file()
        {
            docs.push(make_default_doc("handout", h.clone(), "handout", "typst", None));
        }
        if docs.is_empty()
            && let Some(d) = draft
        {
            docs.push(make_default_doc("paper", d, "paper", "typst", appendix));
        }
        Ok(docs)
    }

    /// Document-specific view (`Config.for_document`) with optional pre-read text of `doc.src`.
    pub fn for_document_with_text(
        &self,
        doc: &Document,
        src_text: Option<&str>,
    ) -> Result<Self, Refused> {
        let t = tables();
        let mut own = doc_settings(&doc.src, src_text)?;
        if let Some(ref of_name) = doc.translation_of
            && let Some(main_doc) = self.documents.iter().find(|d| d.name == *of_name)
        {
            let main_own = doc_settings(&main_doc.src, None)?;
            let mut merged = Map::new();
            for (mk, mv) in main_own {
                if t.translation_shared_keys.contains(&mk) {
                    merged.insert(mk, mv);
                }
            }
            for (ok, ov) in own {
                merged.insert(ok, ov);
            }
            own = merged;
            own.entry("lang".to_string()).or_insert_with(|| {
                doc.lang
                    .as_ref()
                    .map_or(Value::Null, |s| Value::String(s.clone()))
            });
        }

        let mut view = self.clone();
        for (k, v) in &own {
            view.values.insert(k.clone(), v.clone());
        }
        if let Some(Value::String(lang)) = own.get("lang")
            && !lang.is_empty()
        {
            let update_keys: Vec<&str> = self
                .derived_lang_keys
                .iter()
                .filter(|k| !own.contains_key(*k))
                .map(String::as_str)
                .collect();
            for (dk, dv) in lang_defaults(lang, update_keys) {
                view.values.insert(dk, dv);
            }
        }
        view.doc_explicit = own.keys().cloned().collect();
        view.validate()?;
        Ok(view)
    }

    /// Document-specific view (`Config.for_document`).
    pub fn for_document(&self, doc: &Document) -> Result<Self, Refused> {
        self.for_document_with_text(doc, None)
    }

    /// Path relative to `self.root` as POSIX string, or full path if outside (`Config.rel`).
    pub fn rel(&self, p: &Path) -> String {
        match p.strip_prefix(&self.root) {
            Ok(rel) => rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
            Err(_) => p.to_string_lossy().into_owned(),
        }
    }

    /// Output directory for `backend` and optional `doc` (`Config.out_dir`).
    pub fn out_dir(&self, backend: &str, doc: Option<&Document>) -> Result<PathBuf, Refused> {
        if let Some(d) = doc
            && let Some(ref out) = d.out
        {
            return Ok(out.clone());
        }
        let base_str = self.values["out_dirs"]
            .as_object()
            .and_then(|m| m.get(backend))
            .and_then(Value::as_str)
            .ok_or(Refused)?;
        let base = PathBuf::from(base_str);
        if let Some(d) = doc
            && d.profile == "paper"
            && !tables().always_standalone.contains(backend)
        {
            return Ok(base.join(&d.name));
        }
        Ok(base)
    }

    /// Look up a document by name, including per-session parts (`Config.document`).
    pub fn document(&self, name: &str) -> Result<Document, Refused> {
        if let Some(doc) = self.documents.iter().find(|d| d.name == name) {
            return Ok(doc.clone());
        }
        for d in &self.documents {
            if d.sessions && name.starts_with(&format!("{}-", d.name)) {
                for part in self.parts(d)? {
                    if part.name == name {
                        return Ok(part);
                    }
                }
            }
        }
        Err(Refused)
    }

    /// Split a sessions document into per-session parts (`Config.parts`).
    pub fn parts(&self, doc: &Document) -> Result<Vec<Document>, Refused> {
        if !doc.src.is_file() {
            return Ok(Vec::new());
        }
        let Some(text) = read_text_opt(&doc.src)? else {
            return Ok(Vec::new());
        };
        Ok(self.parts_from_text(doc, &text))
    }

    /// Split a sessions document into per-session parts using already-read manuscript text.
    pub(crate) fn parts_from_text(&self, doc: &Document, text: &str) -> Vec<Document> {
        let body = match mdlib::front_matter_end(text) {
            Some(end) => &text[end..],
            None => text,
        };
        let (_, secs, _) = mdlib::sections(body);
        let mut out = Vec::with_capacity(secs.len());
        for (key, _, _, _) in secs {
            out.push(Document {
                name: format!("{}-{key}", doc.name),
                src: doc.src.clone(),
                profile: doc.profile.clone(),
                targets: doc.targets.clone(),
                appendix: None,
                out: doc.out.clone(),
                meta: doc.meta.clone(),
                sessions: doc.sessions,
                part: Some(key),
                config_targets: doc.config_targets.clone(),
                derived: doc.derived,
                translation_of: doc.translation_of.clone(),
                lang: doc.lang.clone(),
            });
        }
        out
    }

    /// Existing manuscript and appendix source files (`Config.sources`).
    pub fn sources(&self) -> Vec<(String, PathBuf, bool)> {
        let mut out = Vec::new();
        for d in &self.documents {
            if d.src.is_file() {
                out.push((d.name.clone(), d.src.clone(), false));
            }
            if let Some(ref apx) = d.appendix
                && apx.is_file()
            {
                out.push((d.name.clone(), apx.clone(), true));
            }
        }
        out
    }
}

fn extract_targets(v: Option<&Value>) -> Option<Vec<String>> {
    let arr = v?.as_array()?;
    if arr.is_empty() {
        return None;
    }
    arr.iter()
        .map(|x| x.as_str().map(str::to_string))
        .collect()
}

fn with_lang_suffix(apx: &Path, lg: &str) -> PathBuf {
    let stem = apx
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let new_name = match apx.extension().and_then(|s| s.to_str()) {
        Some(ext) => format!("{stem}.{lg}.{ext}"),
        None => format!("{stem}.{lg}"),
    };
    apx.with_file_name(new_name)
}

/// Load a project configuration from `path` (file or folder), or refuse.
pub fn load(path: Option<&Path>) -> Result<Config, Refused> {
    let p = resolve(path)?;
    if !p.is_file() {
        return Err(Refused);
    }
    // Only TOML config files are handled in Rust (refuse old `octavo.config.py`).
    if p.extension().and_then(|e| e.to_str()) != Some("toml") {
        return Err(Refused);
    }
    let text = read_text_opt(&p)?.ok_or(Refused)?;
    let parsed: toml::Table = toml::from_str(&text).map_err(|_| Refused)?;
    let mut raw = Map::new();
    for (k, v) in parsed {
        raw.insert(k, toml_to_json(v)?);
    }
    let root = p.parent().ok_or(Refused)?.to_path_buf();
    let mut cfg = Config::from_values(root, raw)?;
    cfg.source = Some(p);
    Ok(cfg)
}

fn encode_str(s: &str, root: &str) -> String {
    if s == root {
        "<root>".to_string()
    } else if let Some(rest) = s.strip_prefix(root)
        && rest.starts_with(MAIN_SEPARATOR)
    {
        format!("<root>{}", rest.replace(MAIN_SEPARATOR, "/"))
    } else {
        s.to_string()
    }
}

fn encode_root(val: Value, root: &str) -> Value {
    match val {
        Value::String(s) => Value::String(encode_str(&s, root)),
        Value::Array(arr) => Value::Array(arr.into_iter().map(|v| encode_root(v, root)).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, encode_root(v, root)))
                .collect(),
        ),
        other => other,
    }
}

/// Produce the exact JSON object that `tools/rust-compare/record_config.py::dump()` prints,
/// or `{"refused": true}` under the refusal rule.
pub fn dump(path: Option<&Path>) -> Value {
    match dump_inner(path) {
        Ok(val) => val,
        Err(Refused) => json!({"refused": true}),
    }
}

fn dump_inner(path: Option<&Path>) -> Result<Value, Refused> {
    let cfg = load(path)?;
    let root = cfg.root.to_string_lossy().into_owned();
    let t = tables();

    let mut docs = Vec::with_capacity(cfg.documents.len());
    for d in &cfg.documents {
        let mut entry = d.to_fields_map();
        let parts = if d.sessions {
            cfg.parts(d)?
                .into_iter()
                .map(|p| Value::Object(p.to_fields_map()))
                .collect()
        } else {
            Vec::new()
        };
        entry.insert("parts".into(), Value::Array(parts));

        let view = cfg.for_document(d)?;
        let mut changed = Map::new();
        for (k, v) in &view.values {
            if cfg.values.get(k) != Some(v) {
                changed.insert(k.clone(), v.clone());
            }
        }
        let mut fd = Map::new();
        fd.insert("changed".into(), Value::Object(changed));
        fd.insert(
            "explicit".into(),
            Value::Array(
                view.doc_explicit
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
        fd.insert("warnings".into(), Value::Array(Vec::new()));
        entry.insert("for_document".into(), Value::Object(fd));

        let mut out_dirs = Map::new();
        for b in &t.raw.backends {
            let od = view.out_dir(b, Some(d))?;
            out_dirs.insert(b.clone(), Value::String(od.to_string_lossy().into_owned()));
        }
        entry.insert("out_dirs".into(), Value::Object(out_dirs));
        docs.push(Value::Object(entry));
    }

    let sources: Vec<Value> = cfg
        .sources()
        .into_iter()
        .map(|(n, p, a)| {
            Value::Array(vec![
                Value::String(n),
                Value::String(p.to_string_lossy().into_owned()),
                Value::Bool(a),
            ])
        })
        .collect();

    let mut top = Map::new();
    top.insert("values".into(), Value::Object(cfg.values));
    top.insert(
        "explicit".into(),
        Value::Array(cfg.explicit.into_iter().map(Value::String).collect()),
    );
    top.insert("warnings".into(), Value::Array(Vec::new()));
    top.insert("documents".into(), Value::Array(docs));
    top.insert("sources".into(), Value::Array(sources));

    Ok(encode_root(Value::Object(top), &root))
}

/// Entry point for the internal `octavo config-dump [<path>]` command.
pub fn command(args: &[String]) -> ExitCode {
    let val = if args.len() > 1 {
        json!({"refused": true})
    } else {
        dump(args.first().map(|s| Path::new(s.as_str())))
    };
    println!("{}", serde_json::to_string(&val).expect("serialize JSON"));
    ExitCode::SUCCESS
}

static POSTER_SIZE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+(?:\.\d+)?)\s*x\s*(\d+(?:\.\d+)?)\s*(mm|cm|in)$").unwrap());
static POSTER_GRID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[x×,]\s*").unwrap());
static POSTER_RATIO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+(?:\.\d+)?$").unwrap());
static POSTER_ROWS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s,]+").unwrap());

/// `config.py`'s poster checks: true only for values Python accepts without a warning.
fn poster_settings_valid(v: &Map<String, Value>) -> bool {
    let Some(orientation) = v.get("poster_orientation").and_then(Value::as_str) else {
        return false;
    };
    if orientation != "portrait" && orientation != "landscape" {
        return false;
    }
    let Some(size) = v.get("poster_size").and_then(Value::as_str) else {
        return false;
    };
    let size = size.trim().to_lowercase();
    if !["a0", "a1", "a2", "b0", "b1"].contains(&size.as_str()) && !POSTER_SIZE_RE.is_match(&size) {
        return false;
    }
    let Some(rows) = poster_grid_rows(v.get("poster_grid")) else {
        return false;
    };
    if !poster_rows_valid(v.get("poster_rows"), rows) {
        return false;
    }
    match v.get("poster_font") {
        None | Some(Value::Null | Value::String(_)) => true,
        Some(Value::Array(a)) => a.iter().all(Value::is_string),
        _ => false,
    }
}

/// `grid_shape`: `2x3` / `[2, 3]` -> the number of rows; None where Python raises (or might).
fn poster_grid_rows(value: Option<&Value>) -> Option<usize> {
    let whole = |s: &str| -> Option<usize> {
        let s = s.trim();
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<usize>().ok().filter(|&n| n > 0)
    };
    let parts: Vec<usize> = match value? {
        Value::String(s) => POSTER_GRID_RE
            .split(s.trim())
            .map(whole)
            .collect::<Option<_>>()?,
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => whole(s),
                Value::Number(n) => n.as_u64().filter(|&n| n > 0).map(|n| n as usize),
                _ => None,
            })
            .collect::<Option<_>>()?,
        _ => return None,
    };
    (parts.len() == 2).then(|| parts[1])
}

/// `row_ratios`: nothing written, or one positive number per row (`1`, `2fr`, `1.5`).
fn poster_rows_valid(value: Option<&Value>, rows: usize) -> bool {
    let positive = |s: &str| -> bool {
        let s = s.trim();
        let s = s.strip_suffix("fr").unwrap_or(s);
        POSTER_RATIO_RE.is_match(s) && s.parse::<f64>().is_ok_and(|x| x > 0.0)
    };
    let items: Vec<bool> = match value {
        None | Some(Value::Null) => return true,
        Some(Value::String(s)) if s.is_empty() => return true,
        Some(Value::Array(a)) if a.is_empty() => return true,
        Some(Value::String(s)) => POSTER_ROWS_RE
            .split(s.trim())
            .map(positive)
            .collect(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => positive(s),
                Value::Number(n) => n.as_f64().is_some_and(|x| x > 0.0),
                _ => false,
            })
            .collect(),
        _ => return false,
    };
    items.len() == rows && items.iter().all(|&ok| ok)
}

#[cfg(test)]
mod tests {
    #[test]
    fn poster_settings_pass_only_what_python_accepts() {
        let base = |k: &str, v: Value| {
            let mut m = Map::new();
            m.insert("poster_orientation".into(), json!("portrait"));
            m.insert("poster_size".into(), json!("a0"));
            m.insert("poster_grid".into(), json!("2x3"));
            m.insert("poster_rows".into(), Value::Null);
            m.insert("poster_font".into(), Value::Null);
            m.insert(k.into(), v);
            super::poster_settings_valid(&m)
        };
        assert!(base("poster_rows", json!(["1", "2", "1"])));
        assert!(base("poster_rows", json!([1, 2.5, "1fr"])));
        assert!(base("poster_rows", json!("1, 2 1")));
        assert!(base("poster_size", json!(" 1189x841mm ")));
        assert!(base("poster_size", json!("B1")));
        assert!(base("poster_grid", json!([3, 2])));
        assert!(base("poster_grid", json!("3 × 2")));
        assert!(!base("poster_rows", json!([1, 2])));
        assert!(!base("poster_rows", json!([1, 0, 1])));
        assert!(!base("poster_size", json!("a5")));
        assert!(!base("poster_grid", json!("2x0")));
        assert!(!base("poster_grid", json!([2.0, 3])));
        assert!(!base("poster_orientation", json!("wide")));
        assert!(!base("poster_font", json!(3)));
    }

    use super::*;

    #[test]
    fn glob_captures_extracts_stars_and_ignores_question_marks() {
        assert_eq!(
            glob_captures("papers/*/paper.md", "papers/example-paper/paper.md"),
            vec!["example-paper"]
        );
        assert_eq!(
            glob_captures("a/*/b/*/c.md", "a/one/b/two/c.md"),
            vec!["one", "two"]
        );
        assert_eq!(
            glob_captures("slides/??-*.md", "slides/01-intro.md"),
            vec!["intro"]
        );
        assert!(glob_captures("papers/*/paper.md", "papers/a/b/paper.md").is_empty());
        assert_eq!(
            glob_captures("notes/[0-9]/*.md", "notes/[0-9]/hi.md"),
            vec!["hi"]
        );
    }

    #[test]
    fn fill_stars_replaces_in_order_and_keeps_extras() {
        let s = |xs: &[&str]| xs.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert_eq!(
            fill_stars("papers/*/appendix.md", &s(&["my-paper"])),
            "papers/my-paper/appendix.md"
        );
        assert_eq!(
            fill_stars("a/*/b/*/c/*", &s(&["one", "two"])),
            "a/one/b/two/c/*"
        );
        assert_eq!(fill_stars("plain/appendix.md", &s(&["ignored"])), "plain/appendix.md");
    }

    #[test]
    fn doc_settings_coerces_types_aliases_and_hyphens() {
        let md = "\
---
title: Ignored
outputs: [pdf, word, pdf]
word_limit: 8,000
first-section: 0
sessions: yes
toc: no
slides_accent: none
reference-section-title: \"\"
slides_bibliography: none
writing: [pack1, none, pack2]
writing_off: pack1/rule
poster_rows: [1, 2, 1]
lang: en-US
handout_pagebreak: section
---
Body text.
";
        let got = doc_settings(Path::new("doc.md"), Some(md)).unwrap();
        assert_eq!(got["outputs"], json!(["typst", "docx"]));
        assert_eq!(got["word_limit"], json!(8000));
        assert_eq!(got["first_section"], json!(0));
        assert_eq!(got["sessions"], json!(true));
        assert_eq!(got["toc"], json!(false));
        assert_eq!(got["slides_accent"], Value::Null);
        assert_eq!(got["reference_section_title"], Value::Null);
        assert_eq!(got["slides_bibliography"], json!("off"));
        assert_eq!(got["writing"], json!(["pack1", "pack2"]));
        assert_eq!(got["writing_off"], json!(["pack1/rule"]));
        assert_eq!(got["poster_rows"], json!(["1", "2", "1"]));
        assert_eq!(got["lang"], json!("en"));
        assert_eq!(got["pagebreak"], json!("section"));
        assert!(!got.contains_key("title"));
    }

    #[test]
    fn doc_settings_handles_writing_none_and_unknown_lang() {
        let md = "\
---
writing: none
lang: fr
slides_bibliography: true
---
";
        let got = doc_settings(Path::new("doc.md"), Some(md)).unwrap();
        assert_eq!(got["writing"], Value::Null);
        assert!(!got.contains_key("lang"));
        assert_eq!(got["slides_bibliography"], json!("slide"));
    }

    #[test]
    fn doc_settings_refuses_bad_values() {
        let bad_int = "---\nword_limit: abc\n---\n";
        assert_eq!(doc_settings(Path::new("a.md"), Some(bad_int)), Err(Refused));

        let bad_bool = "---\ntoc: maybe\n---\n";
        assert_eq!(doc_settings(Path::new("a.md"), Some(bad_bool)), Err(Refused));

        let bad_out = "---\noutputs: [html]\n---\n";
        assert_eq!(doc_settings(Path::new("a.md"), Some(bad_out)), Err(Refused));
    }

    #[test]
    fn renamed_keeps_new_key_when_both_exist() {
        let mut m = Map::new();
        m.insert("handout_font".into(), json!("old"));
        m.insert("font".into(), json!("new"));
        m.insert("handout_fontsize".into(), json!("12pt"));
        let r = renamed(&m);
        assert_eq!(r["font"], json!("new"));
        assert_eq!(r["fontsize"], json!("12pt"));
        assert!(!r.contains_key("handout_font"));
        assert!(!r.contains_key("handout_fontsize"));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "octavo-config-test-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn py_glob_sorts_component_wise_and_matches_dotfiles() {
        let dir = temp_dir("glob");
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join("a-b")).unwrap();
        fs::create_dir_all(dir.join(".dot")).unwrap();
        fs::write(dir.join("a/p.md"), "").unwrap();
        fs::write(dir.join("a-b/p.md"), "").unwrap();
        fs::write(dir.join(".dot/p.md"), "").unwrap();
        fs::write(dir.join("s1.md"), "").unwrap();
        fs::write(dir.join("s2.md"), "").unwrap();
        fs::write(dir.join("sa.md"), "").unwrap();

        let got = py_glob(&dir, "*/p.md").unwrap();
        let rels: Vec<String> = got
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/"))
            .collect();
        // Component order: ".dot" < "a" < "a-b" (whereas full-string order puts "a-b/p.md" before "a/p.md")
        assert_eq!(rels, vec![".dot/p.md", "a/p.md", "a-b/p.md"]);

        let num = py_glob(&dir, "s[0-9].md").unwrap();
        let num_names: Vec<String> = num
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(num_names, vec!["s1.md", "s2.md"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_and_refusal_rules() {
        let dir = temp_dir("refuse");
        let toml_path = dir.join("octavo.toml");
        fs::write(&toml_path, "lang = \"en\"\n").unwrap();

        // Resolving directory or missing octavo.config.py finds sibling octavo.toml
        let resolved_dir = resolve(Some(&dir)).unwrap();
        assert_eq!(resolved_dir, py_resolve(&toml_path).unwrap());
        let resolved_old = resolve(Some(&dir.join("octavo.config.py"))).unwrap();
        assert_eq!(resolved_old, py_resolve(&toml_path).unwrap());

        // Existing octavo.config.py is refused
        let py_cfg = dir.join("octavo.config.py");
        fs::write(&py_cfg, "CONFIG = {}\n").unwrap();
        assert_eq!(dump(Some(&py_cfg)), json!({"refused": true}));
        let _ = fs::remove_file(&py_cfg);

        // templates/citations/japanese-forms.json override triggers refusal
        let jf = dir.join("templates/citations/japanese-forms.json");
        fs::create_dir_all(jf.parent().unwrap()).unwrap();
        fs::write(&jf, "{}").unwrap();
        assert_eq!(dump(Some(&toml_path)), json!({"refused": true}));
        let _ = fs::remove_file(&jf);

        // Clean load succeeds once override is removed
        let ok = dump(Some(&toml_path));
        assert!(ok.get("refused").is_none());
        assert_eq!(ok["values"]["lang"], json!("en"));
        assert_eq!(ok["values"]["csl_locale"], json!("en-US"));

        // hyphenated_initials and hyphenated_initials_by_entry validation
        fs::write(
            &toml_path,
            "lang = \"en\"\nhyphenated_initials = \"style\"\n[hyphenated_initials_by_entry]\nchen2020 = \"first\"\n",
        )
        .unwrap();
        let ok = dump(Some(&toml_path));
        assert_eq!(ok["values"]["hyphenated_initials"], json!("style"));
        assert_eq!(
            ok["values"]["hyphenated_initials_by_entry"],
            json!({"chen2020": "first"})
        );

        fs::write(&toml_path, "lang = \"en\"\nhyphenated_initials = \"bogus\"\n").unwrap();
        assert_eq!(dump(Some(&toml_path)), json!({"refused": true}));

        fs::write(
            &toml_path,
            "lang = \"en\"\n[hyphenated_initials_by_entry]\nchen2020 = \"bogus\"\n",
        )
        .unwrap();
        assert_eq!(dump(Some(&toml_path)), json!({"refused": true}));

        fs::write(
            &toml_path,
            "lang = \"en\"\nhyphenated_initials_by_entry = [\"chen2020\"]\n",
        )
        .unwrap();
        assert_eq!(dump(Some(&toml_path)), json!({"refused": true}));

        // Unknown key triggers refusal
        fs::write(&toml_path, "unknown_setting = 1\n").unwrap();
        assert_eq!(dump(Some(&toml_path)), json!({"refused": true}));

        let _ = fs::remove_dir_all(&dir);
    }
}

