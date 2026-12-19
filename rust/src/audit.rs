//! `octavo check` (whole-project audit): port of `octavo/audit.py` and the parts of
//! `diagrams.py`, `handtables.py`, `crossref.py`, `dataset.py`, `check.py` (`self_citations`),
//! and `values.py` (`session_info`) that it calls.
//!
//! Everything is collected before any output is formatted; any unsupported feature (config
//! refusal, pinned writing packs, translation pairs, non-empty `bib_accepted`, unreadable
//! value JSON, invalid Flag/Count regex) returns `Err(reason)` so `main.rs` hands the command
//! unchanged to Python.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::bib;
use crate::cli_json::{
    analysis_key, analysis_units, declared_inputs, hex_sha256, input_env_name, is_stale,
    load_config, mtime_secs, orphan_results, py_json_dumps, read_stamp, read_text_universal,
    render_values_warning, slot_map, tr, tr_slots,
};
use crate::config::{self, Config, py_resolve};
use crate::lint;
use crate::prepare::crossref;
use crate::prepare::md;
use crate::prepare::preprocess::{py_str, py_strip, py_truthy};
use crate::prepare::values as prep_values;
use crate::values as val_loader;
use crate::writing;

const PLACEHOLDER_MARK: &[u8] = b"octavo:placeholder";
const HANDTABLE_FORMATS: [&str; 3] = [".typ", ".tex", ".md"];
const HANDTABLE_MADE_BY: &str = "octavo build";
const LIMIT_KEYS: [&str; 4] = [
    "word_limit",
    "char_limit",
    "abstract_word_limit",
    "abstract_char_limit",
];

struct AuditItem {
    ok: bool,
    fatal: bool,
    label: String,
    detail: String,
    lines: Vec<String>,
    hint: String,
}

fn marks(lang: &str) -> (&'static str, &'static str, &'static str) {
    (tr("  ok  ", lang), tr(" note ", lang), tr("fatal ", lang))
}

fn fmt_commas(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + usize::from(neg));
    if neg {
        out.push('-');
    }
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn path_sort_key(p: &Path) -> Vec<OsString> {
    p.components().map(|c| c.as_os_str().to_os_string()).collect()
}

fn backend_figure_ext(cfg: &Config, target: &str) -> Result<String, &'static str> {
    let name = config::backend_of(target).unwrap_or(target);
    let ba = config::backend_attrs(name).ok_or("unknown backend")?;
    if let Some(ext) = cfg
        .values
        .get("figure_ext")
        .and_then(Value::as_object)
        .and_then(|m| m.get(name))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Ok(ext.to_string())
    } else {
        Ok(ba.default_figure_ext.clone())
    }
}

fn backend_table_ext(target: &str) -> Result<String, &'static str> {
    let name = config::backend_of(target).unwrap_or(target);
    let ba = config::backend_attrs(name).ok_or("unknown backend")?;
    Ok(ba.table_ext.clone())
}

// ---------------------------------------------------------------- figures & tables

fn figure_problems(cfg: &Config) -> Result<Vec<PathBuf>, &'static str> {
    let fig_dir_str = cfg
        .values
        .get("figure_dir")
        .and_then(Value::as_str)
        .ok_or("missing figure_dir")?;
    let fig_dir = py_resolve(Path::new(fig_dir_str)).map_err(|_| "cannot resolve figure_dir")?;

    let mut need: HashMap<PathBuf, BTreeSet<String>> = HashMap::new();
    for (name, src, _) in cfg.sources() {
        let Some(doc) = cfg.documents.iter().find(|d| d.name == name) else {
            return Err("missing document for source");
        };
        let mut exts: BTreeSet<String> = BTreeSet::new();
        for t in &doc.targets {
            exts.insert(backend_figure_ext(cfg, t)?);
        }
        let text = read_text_universal(&src)?;
        let src_dir = src.parent().unwrap_or_else(|| Path::new(""));
        for (_, line) in crossref::lines_outside_code(&text) {
            let Some(m) = crossref::IMAGE.captures(py_strip(&line)) else {
                continue;
            };
            let raw_path = m.name("path").map_or("", |x| x.as_str());
            if raw_path.contains("://") {
                continue;
            }
            let cleaned = raw_path.trim_matches(['<', '>']);
            let p = py_resolve(&src_dir.join(cleaned)).map_err(|_| "cannot resolve figure path")?;
            if p.parent() == Some(fig_dir.as_path()) {
                let stem = p.with_extension("");
                need.entry(stem).or_default().extend(exts.iter().cloned());
            } else {
                need.entry(p).or_default().insert(String::new());
            }
        }
    }

    let mut stems: Vec<PathBuf> = need.keys().cloned().collect();
    stems.sort_by_key(|p| path_sort_key(p));

    let mut missing = Vec::new();
    for stem in stems {
        if let Some(exts) = need.get(&stem) {
            for ext in exts {
                let p = if ext.is_empty() {
                    stem.clone()
                } else {
                    PathBuf::from(format!("{}{ext}", stem.to_string_lossy()))
                };
                if !p.exists() {
                    missing.push(p);
                }
            }
        }
    }
    Ok(missing)
}

fn is_placeholder(path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 4096];
    let mut filled = 0usize;
    while filled < buf.len() {
        match f.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return false,
        }
    }
    buf[..filled]
        .windows(PLACEHOLDER_MARK.len())
        .any(|w| w == PLACEHOLDER_MARK)
}

fn placeholder_figures(cfg: &Config) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["figure_dir", "table_dir"] {
        let Some(dir_str) = cfg.values.get(key).and_then(Value::as_str) else {
            continue;
        };
        let d = Path::new(dir_str);
        if !d.is_dir() {
            continue;
        }
        let Ok(rd) = fs::read_dir(d) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
        entries.sort_by_key(|p| path_sort_key(p));
        for p in entries {
            if p.is_file() && is_placeholder(&p) {
                out.push(cfg.rel(&p));
            }
        }
    }
    out
}

fn external_tables(cfg: &Config) -> Result<Vec<(String, PathBuf, String)>, &'static str> {
    let numbering_val = cfg.values.get("crossref_numbering").and_then(Value::as_str);
    let mut out = Vec::new();
    for (name, src, is_app) in cfg.sources() {
        let Some(doc) = cfg.documents.iter().find(|d| d.name == name) else {
            return Err("missing document for source");
        };
        let mode = config::numbering(numbering_val, &doc.profile);
        let text = read_text_universal(&src)?;
        let num = crossref::number(&text, &mode, is_app, None, None, 1, None);
        for it in num.items {
            if it.external
                && let Some(ref lab) = it.label
                && let Some(stem) = lab.strip_prefix("tbl-")
            {
                out.push((name.clone(), src.clone(), stem.to_string()));
            }
        }
    }
    Ok(out)
}

fn table_problems(cfg: &Config) -> Result<Vec<PathBuf>, &'static str> {
    let table_dir_str = cfg
        .values
        .get("table_dir")
        .and_then(Value::as_str)
        .ok_or("missing table_dir")?;
    let table_dir = Path::new(table_dir_str);
    let mut missing: Vec<PathBuf> = Vec::new();
    for (name, _, stem) in external_tables(cfg)? {
        let Some(doc) = cfg.documents.iter().find(|d| d.name == name) else {
            return Err("missing document for table");
        };
        let mut exts: BTreeSet<String> = BTreeSet::new();
        for t in &doc.targets {
            exts.insert(backend_table_ext(t)?);
        }
        for ext in exts {
            let p = table_dir.join(format!("{stem}{ext}"));
            if !missing.contains(&p) && !p.exists() {
                missing.push(p);
            }
        }
    }
    Ok(missing)
}

// ---------------------------------------------------------------- diagrams & handtables

fn diagram_sources(cfg: &Config) -> Vec<PathBuf> {
    let Some(dir) = cfg.values.get("figure_src_dir").and_then(Value::as_str) else {
        return Vec::new();
    };
    let folder = Path::new(dir);
    if !folder.is_dir() {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            name.ends_with(".typ") && !name.starts_with(['_', '.'])
        })
        .collect();
    out.sort_by_key(|p| path_sort_key(p));
    out
}

fn diagram_shared_mtime(cfg: &Config) -> f64 {
    let Some(dir) = cfg.values.get("figure_src_dir").and_then(Value::as_str) else {
        return 0.0;
    };
    let folder = Path::new(dir);
    let Ok(rd) = fs::read_dir(folder) else {
        return 0.0;
    };
    let mut best = 0.0f64;
    for p in rd.filter_map(Result::ok).map(|e| e.path()) {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.starts_with('_')
            && name.ends_with(".typ")
            && let Some(ts) = mtime_secs(&p)
            && ts > best
        {
            best = ts;
        }
    }
    best
}

fn diagram_stale(cfg: &Config, srcs: &[PathBuf]) -> Vec<PathBuf> {
    let Some(fig_dir_str) = cfg.values.get("figure_dir").and_then(Value::as_str) else {
        return Vec::new();
    };
    let fig_dir = Path::new(fig_dir_str);
    let shared = diagram_shared_mtime(cfg);
    let mut out = Vec::new();
    for src in srcs {
        let newest = mtime_secs(src).unwrap_or(0.0).max(shared);
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let outs = [
            fig_dir.join(format!("{stem}.pdf")),
            fig_dir.join(format!("{stem}.png")),
        ];
        if outs
            .iter()
            .any(|o| !o.exists() || mtime_secs(o).unwrap_or(0.0) < newest)
        {
            out.push(src.clone());
        }
    }
    out
}

fn handtable_sources(cfg: &Config) -> Vec<PathBuf> {
    let Some(dir) = cfg.values.get("table_src_dir").and_then(Value::as_str) else {
        return Vec::new();
    };
    let folder = Path::new(dir);
    if !folder.is_dir() {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            name.ends_with(".csv") && !name.starts_with(['_', '.'])
        })
        .collect();
    out.sort_by_key(|p| path_sort_key(p));
    out
}

fn handtable_outputs(cfg: &Config, src: &Path) -> Vec<PathBuf> {
    let Some(table_dir_str) = cfg.values.get("table_dir").and_then(Value::as_str) else {
        return Vec::new();
    };
    let table_dir = Path::new(table_dir_str);
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    HANDTABLE_FORMATS
        .iter()
        .map(|ext| table_dir.join(format!("{stem}{ext}")))
        .collect()
}

fn handtable_is_foreign(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return false;
    };
    let first = text.split('\n').next().unwrap_or("");
    !first.contains(HANDTABLE_MADE_BY) && !first.contains("octavo:placeholder")
}

fn handtable_conflicts(cfg: &Config, srcs: &[PathBuf]) -> Vec<PathBuf> {
    srcs.iter()
        .filter(|src| {
            handtable_outputs(cfg, src)
                .iter()
                .any(|o| o.exists() && handtable_is_foreign(o))
        })
        .cloned()
        .collect()
}

fn handtable_stale(cfg: &Config, srcs: &[PathBuf]) -> Vec<PathBuf> {
    srcs.iter()
        .filter(|src| {
            let m = mtime_secs(src).unwrap_or(0.0);
            handtable_outputs(cfg, src)
                .iter()
                .any(|o| !o.exists() || mtime_secs(o).unwrap_or(0.0) < m)
        })
        .cloned()
        .collect()
}

// ---------------------------------------------------------------- crossref::collect

struct CrossrefReport {
    missing: Vec<(String, String)>,
    duplicate: Vec<(String, String)>,
    unused: Vec<(String, String)>,
}

fn collect_crossrefs(cfg: &Config) -> Result<CrossrefReport, &'static str> {
    let cfg_lang = cfg
        .values
        .get("lang")
        .and_then(Value::as_str)
        .unwrap_or("ja");
    let cfg_envs = cfg.values.get("theorem_envs").and_then(Value::as_object);
    let envs = crossref::theorem_envs(cfg_envs, cfg_lang).ok_or("invalid theorem_envs")?;
    let kind_strings = crossref::kinds_of(Some(&envs));
    let kind_refs: Vec<&str> = kind_strings.iter().map(String::as_str).collect();
    let numbering_val = cfg.values.get("crossref_numbering").and_then(Value::as_str);

    let mut by_doc: Vec<(String, Vec<(PathBuf, bool)>)> = Vec::new();
    for (name, src, is_app) in cfg.sources() {
        if let Some(entry) = by_doc.iter_mut().find(|(n, _)| n == &name) {
            entry.1.push((src, is_app));
        } else {
            by_doc.push((name, vec![(src, is_app)]));
        }
    }

    let mut missing = Vec::new();
    let mut duplicate = Vec::new();
    let mut unused = Vec::new();

    for (name, files) in by_doc {
        let profile = cfg
            .documents
            .iter()
            .find(|d| d.name == name)
            .map_or("paper", |d| d.profile.as_str());
        let mode = config::numbering(numbering_val, profile);

        let mut labels: Vec<(String, crossref::Item, String)> = Vec::new();
        let mut label_set: HashSet<String> = HashSet::new();
        let mut refs: Vec<(String, String)> = Vec::new();

        for (src, is_app) in files {
            let text = read_text_universal(&src)?;
            let where_ = cfg.rel(&src);
            for it in crossref::number(&text, &mode, is_app, None, None, 1, Some(&envs)).items {
                let Some(lab) = it.label.clone().filter(|l| !l.is_empty()) else {
                    continue;
                };
                let at = format!("{where_}:{}", it.line + 1);
                if label_set.contains(&lab) {
                    duplicate.push((at, format!("#{lab}")));
                } else {
                    label_set.insert(lab.clone());
                    labels.push((lab, it, at));
                }
            }
            for (lab, _short, line) in crossref::references(&text, Some(&kind_refs)) {
                refs.push((format!("{where_}:{}", line + 1), lab));
            }
        }

        let mut cited: HashSet<String> = HashSet::new();
        for (at, lab) in refs {
            cited.insert(lab.clone());
            if !label_set.contains(&lab) {
                missing.push((at, format!("@{lab}")));
            }
        }
        for (lab, it, at) in labels {
            if matches!(it.kind.as_str(), "fig" | "tbl" | "eq") && !cited.contains(&lab) {
                unused.push((at, format!("#{lab}")));
            }
        }
    }

    Ok(CrossrefReport {
        missing,
        duplicate,
        unused,
    })
}

// ---------------------------------------------------------------- length_problems

fn py_limit_int(v: &Value) -> Result<i64, &'static str> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(f) = n.as_f64() {
                Ok(f as i64)
            } else {
                Err("invalid length limit")
            }
        }
        Value::String(s) => py_strip(s).parse::<i64>().map_err(|_| "invalid length limit"),
        Value::Bool(b) => Ok(i64::from(*b)),
        _ => Err("invalid length limit"),
    }
}

fn length_problems(
    cfg: &Config,
    vals_map: &BTreeMap<String, prep_values::Value>,
    lang: &str,
) -> Result<Vec<(String, i64, i64, String)>, &'static str> {
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or("missing values_dir")?;
    let val_cfg = prep_values::Config {
        values_dir: PathBuf::from(values_dir),
        value_thousands_sep: cfg
            .values
            .get("value_thousands_sep")
            .is_some_and(py_truthy),
        value_float_format: cfg
            .values
            .get("value_float_format")
            .and_then(Value::as_str)
            .unwrap_or(".2f")
            .to_string(),
    };

    let mut out = Vec::new();
    for (name, src, is_app) in cfg.sources() {
        if is_app {
            continue;
        }
        let Some(doc) = cfg.documents.iter().find(|d| d.name == name) else {
            return Err("missing document for length check");
        };
        let lim = cfg
            .for_document(doc)
            .map_err(|_| "config::for_document refused")?;
        let has_own_limit = LIMIT_KEYS.iter().any(|k| lim.doc_explicit.contains(*k));
        if doc.profile != "paper" && !has_own_limit {
            continue;
        }
        let text = read_text_universal(&src)?;
        let (subbed, _) = prep_values::substitute(&text, vals_map, &val_cfg, None);
        let raw = md::drop_math_macros(&subbed);
        let (abstract_text, mut body) = md::split_abstract(&md::drop_references(&raw));
        if !doc.derived {
            body = md::strip_title_block(&body);
        }

        let pairs: [(&str, i64, &str, &str); 4] = [
            (
                tr("body word count", lang),
                md::word_count(&body).0 as i64,
                "word_limit",
                tr(" words", lang),
            ),
            (
                tr("body character count", lang),
                md::char_count(&body) as i64,
                "char_limit",
                tr(" characters", lang),
            ),
            (
                tr("abstract word count", lang),
                if abstract_text.is_empty() {
                    0
                } else {
                    md::word_count(&abstract_text).0 as i64
                },
                "abstract_word_limit",
                tr(" words", lang),
            ),
            (
                tr("abstract character count", lang),
                if abstract_text.is_empty() {
                    0
                } else {
                    md::char_count(&abstract_text) as i64
                },
                "abstract_char_limit",
                tr(" characters", lang),
            ),
        ];

        for (label, got, key, unit) in pairs {
            let allowed = doc.profile == "paper" || lim.doc_explicit.contains(key);
            if !allowed {
                continue;
            }
            if let Some(val) = lim.values.get(key)
                && py_truthy(val)
            {
                let limit_n = py_limit_int(val)?;
                if limit_n != 0 {
                    let full_label = tr_slots(
                        "{doc}: {what}",
                        lang,
                        &slot_map(&[
                            ("doc", Value::String(name.clone())),
                            ("what", Value::String(label.to_string())),
                        ]),
                    );
                    out.push((full_label, got, limit_n, unit.to_string()));
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- dataset (with ~/.cache/octavo/hashes/)

fn dataset_cache_path(cfg: &Config) -> Result<PathBuf, &'static str> {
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
    Ok(base
        .join("octavo")
        .join("hashes")
        .join(format!("{}.json", &hash[..16])))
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

fn sha256_file(path: &Path) -> Result<String, &'static str> {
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

struct HashCache {
    path: PathBuf,
    fast: bool,
    dirty: bool,
    data: Map<String, Value>,
    seen: Map<String, Value>,
}

impl HashCache {
    fn open(cfg: &Config, fast: bool) -> Result<Self, &'static str> {
        let path = dataset_cache_path(cfg)?;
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

    fn entry(&mut self, p: &Path) -> Result<(String, u64), &'static str> {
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

    fn save(&self) {
        let same_keys = self.seen.len() == self.data.len()
            && self.seen.keys().all(|k| self.data.contains_key(k));
        if !self.dirty && same_keys {
            return;
        }
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = py_json_dumps(&Value::Object(self.seen.clone()));
        let _ = fs::write(&self.path, body);
    }
}

fn dataset_counted(cfg: &Config, rel: &str) -> bool {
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

fn walk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.filter_map(Result::ok) {
        let p = entry.path();
        if p.is_dir() {
            walk_files(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

type ScannedFiles = BTreeMap<String, (String, u64)>;

fn dataset_scan(cfg: &Config, cache: &mut HashCache) -> Result<ScannedFiles, &'static str> {
    let root = cfg.root.join("data");
    if !root.is_dir() {
        return Ok(BTreeMap::new());
    }
    let mut files = Vec::new();
    walk_files(&root, &mut files);
    files.sort_by_key(|p| path_sort_key(p));

    let mut out = BTreeMap::new();
    for p in files {
        let Ok(rel_path) = p.strip_prefix(&root) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        if dataset_counted(cfg, &rel) {
            let resolved = py_resolve(&p).map_err(|_| "cannot resolve data file")?;
            out.insert(rel, cache.entry(&resolved)?);
        }
    }
    Ok(out)
}

fn dataset_scan_inputs(
    cfg: &Config,
    cache: &mut HashCache,
) -> Result<BTreeMap<String, ScannedFiles>, &'static str> {
    let known = declared_inputs(cfg)?;
    let mut grouped: BTreeMap<String, BTreeMap<String, PathBuf>> = known
        .keys()
        .map(|k| (k.clone(), BTreeMap::new()))
        .collect();
    if known.is_empty() {
        return Ok(BTreeMap::new());
    }
    for u in analysis_units(cfg)? {
        for p in u.deps {
            for (name, inp_path) in &known {
                if let Ok(rel_p) = p.strip_prefix(inp_path) {
                    let rel = rel_p.to_string_lossy().replace('\\', "/");
                    grouped
                        .entry(name.clone())
                        .or_default()
                        .insert(rel, p.clone());
                    break;
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    for (name, files) in grouped {
        let mut scanned = BTreeMap::new();
        for (rel, p) in files {
            if p.is_file() {
                scanned.insert(rel, cache.entry(&p)?);
            }
        }
        out.insert(name, scanned);
    }
    Ok(out)
}

struct Drift {
    kind: &'static str,
    path: String,
}

impl Drift {
    fn label<'a>(&self, lang: &str) -> &'a str {
        match self.kind {
            "changed" => tr("contents differ", lang),
            "missing" => tr("recorded but gone", lang),
            "untracked" => tr("not recorded", lang),
            other => other,
        }
    }
}

fn diff_fingerprints(
    was: &Map<String, Value>,
    got: &BTreeMap<String, (String, u64)>,
    prefix: &str,
    out: &mut Vec<Drift>,
) -> Result<(), &'static str> {
    let mut was_keys: Vec<&String> = was.keys().collect();
    was_keys.sort();
    for rel in was_keys {
        match got.get(rel) {
            None => out.push(Drift {
                kind: "missing",
                path: format!("{prefix}{rel}"),
            }),
            Some((got_sha, _)) => {
                let Some(was_obj) = was.get(rel).and_then(Value::as_object) else {
                    return Err("malformed HASHES.json entry");
                };
                let was_sha = was_obj.get("sha256").and_then(Value::as_str);
                if was_sha != Some(got_sha.as_str()) {
                    out.push(Drift {
                        kind: "changed",
                        path: format!("{prefix}{rel}"),
                    });
                }
            }
        }
    }
    for rel in got.keys() {
        if !was.contains_key(rel) {
            out.push(Drift {
                kind: "untracked",
                path: format!("{prefix}{rel}"),
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- self-citations & session_info

fn self_citations(cfg: &Config) -> Result<Vec<String>, &'static str> {
    let raw_author = cfg
        .values
        .get("meta")
        .and_then(Value::as_object)
        .and_then(|m| m.get("author"));
    let names: Vec<String> = match raw_author {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::String(s)) => {
            if s.is_empty() {
                Vec::new()
            } else {
                vec![s.clone()]
            }
        }
        Some(Value::Array(arr)) => arr.iter().map(py_str).collect(),
        Some(other) => {
            if py_truthy(other) {
                vec![py_str(other)]
            } else {
                Vec::new()
            }
        }
    };
    let mut mine: HashSet<String> = HashSet::new();
    for full in names {
        let replaced = full.replace('\u{3000}', " ");
        let parts: Vec<&str> = replaced.split_whitespace().collect();
        if let Some(&first) = parts.first() {
            mine.insert(first.to_string());
        }
        if let Some(&last) = parts.last() {
            mine.insert(last.to_string());
        }
    }
    if mine.is_empty() {
        return Ok(Vec::new());
    }

    let bib_file_str = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .ok_or("missing bib_file")?;
    let entries = bib::parse(Path::new(bib_file_str));

    let cfg_lang = cfg
        .values
        .get("lang")
        .and_then(Value::as_str)
        .unwrap_or("ja");
    let cfg_envs = cfg.values.get("theorem_envs").and_then(Value::as_object);
    let envs = crossref::theorem_envs(cfg_envs, cfg_lang).ok_or("invalid theorem_envs")?;
    let kind_strings = crossref::kinds_of(Some(&envs));
    let kind_refs: Vec<&str> = kind_strings.iter().map(String::as_str).collect();

    let mut cited: BTreeSet<String> = BTreeSet::new();
    for (_, src, _) in cfg.sources() {
        let text = read_text_universal(&src)?;
        cited.extend(md::cited_keys(&text, Some(&kind_refs)));
    }

    let mut out = Vec::new();
    for key in cited {
        if let Some(e) = entries.get(&key).and_then(Value::as_object)
            && bib::surnames(e).iter().any(|s| mine.contains(s))
        {
            out.push(key);
        }
    }
    Ok(out)
}

fn session_info(values_dir: &Path) -> Vec<(String, Map<String, Value>)> {
    let mut out = Vec::new();
    for p in val_loader::files(values_dir) {
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if let Some(Value::Object(sess)) = raw.get("_session") {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.push((name, sess.clone()));
        }
    }
    out
}

fn unmatched_note(dep: &str, why: &str, lang: &str) -> String {
    if why == "no-input" {
        return tr_slots(
            "{dep}: no input of that name is declared (inputs in octavo.toml)",
            lang,
            &slot_map(&[("dep", Value::String(dep.to_string()))]),
        );
    }
    if why == "no-folder" {
        let name = dep.split(':').next().unwrap_or(dep);
        return tr_slots(
            "{dep}: the folder of input {name} is not there (set {env}, or fix inputs in octavo.toml)",
            lang,
            &slot_map(&[
                ("dep", Value::String(dep.to_string())),
                ("name", Value::String(name.to_string())),
                ("env", Value::String(input_env_name(name))),
            ]),
        );
    }
    tr_slots(
        "{dep}: matches no file",
        lang,
        &slot_map(&[("dep", Value::String(dep.to_string()))]),
    )
}

// ---------------------------------------------------------------- main audit collector & runner

fn has_translation_pairs(cfg: &Config) -> bool {
    let names: HashSet<&str> = cfg.documents.iter().map(|d| d.name.as_str()).collect();
    cfg.documents.iter().any(|d| {
        d.translation_of
            .as_deref()
            .is_some_and(|parent| names.contains(parent))
    })
}

fn collect(cfg: &Config, anonymous: bool, lang: &str) -> Result<Vec<AuditItem>, &'static str> {
    if has_translation_pairs(cfg) {
        return Err("translation pairs not ported");
    }

    let mut items: Vec<AuditItem> = Vec::new();
    let srcs = cfg.sources();

    // -- manuscript
    let analysis_truthy = cfg.values.get("analysis").is_some_and(py_truthy);
    let units = if analysis_truthy {
        analysis_units(cfg)?
    } else {
        Vec::new()
    };
    if !srcs.is_empty() || units.is_empty() {
        let detail = if srcs.is_empty() {
            tr("none found", lang).to_string()
        } else {
            srcs.iter()
                .map(|(_, p, _)| cfg.rel(p))
                .collect::<Vec<_>>()
                .join(", ")
        };
        items.push(AuditItem {
            ok: !srcs.is_empty(),
            fatal: true,
            label: tr("manuscript", lang).to_string(),
            detail,
            lines: Vec::new(),
            hint: tr(
                "add one with octavo new paper|slides|lecture <name>, or check documents in octavo.toml",
                lang,
            )
            .to_string(),
        });
    } else {
        items.push(AuditItem {
            ok: true,
            fatal: false,
            label: tr("manuscript", lang).to_string(),
            detail: tr(
                "none — the .qmd files are the work (each one's output is beside it)",
                lang,
            )
            .to_string(),
            lines: Vec::new(),
            hint: String::new(),
        });
    }

    // -- where manuscripts live
    let older: Vec<&config::Document> = cfg
        .documents
        .iter()
        .filter(|d| !d.derived && d.src.is_file())
        .collect();
    if !older.is_empty() {
        let mut files = older
            .iter()
            .take(3)
            .map(|d| cfg.rel(&d.src))
            .collect::<Vec<_>>()
            .join(", ");
        if older.len() > 3 {
            files.push_str(", …");
        }
        items.push(AuditItem {
            ok: true,
            fatal: false,
            label: tr("where manuscripts live", lang).to_string(),
            detail: tr_slots(
                "{n} {n|manuscript is|manuscripts are} in the older places ({files}); octavo migrate --docs moves them into docs/<name>/",
                lang,
                &slot_map(&[("n", Value::from(older.len())), ("files", Value::String(files))]),
            ),
            lines: Vec::new(),
            hint: String::new(),
        });
    }

    // -- writing rules
    let wr = writing::audit_collect(cfg, lang)?;
    if !wr.pack_names.is_empty() {
        let detail = if !wr.warnings.is_empty() {
            wr.warnings.join("; ")
        } else {
            tr_slots(
                "{n} {n|pack|packs}: {names}",
                lang,
                &slot_map(&[
                    ("n", Value::from(wr.pack_names.len())),
                    ("names", Value::String(wr.pack_names.join(", "))),
                ]),
            )
        };
        items.push(AuditItem {
            ok: wr.warnings.is_empty(),
            fatal: false,
            label: tr("writing rules", lang).to_string(),
            detail,
            lines: Vec::new(),
            hint: String::new(),
        });
        if !wr.reread.is_empty() {
            let detail = wr
                .reread
                .iter()
                .map(|(doc, n)| {
                    tr_slots(
                        "{doc}: {n} {n|line matches|lines match} a Flag of the writing rules (octavo revise {doc})",
                        lang,
                        &slot_map(&[
                            ("doc", Value::String(doc.clone())),
                            ("n", Value::from(*n)),
                        ]),
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            items.push(AuditItem {
                ok: true,
                fatal: false,
                label: tr("places to reread", lang).to_string(),
                detail,
                lines: Vec::new(),
                hint: String::new(),
            });
        }
    }

    // -- analysis
    let values_dir_str = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or("missing values_dir")?;
    let values_dir = Path::new(values_dir_str);
    let val_files = val_loader::files(values_dir);

    let stamp = if analysis_truthy {
        read_stamp(cfg)
    } else {
        Map::new()
    };
    let rows: Vec<(&crate::cli_json::AnalysisUnit, bool, bool)> = units
        .iter()
        .map(|u| {
            let exists = u.src.is_file();
            let old = if exists { is_stale(cfg, u, &stamp) } else { true };
            (u, exists, old)
        })
        .collect();
    let has_analysis = !rows.is_empty() || !val_files.is_empty();
    if has_analysis {
        let stale: Vec<&crate::cli_json::AnalysisUnit> = rows
            .iter()
            .filter(|&&(_, exists, old)| !exists || old)
            .map(|&(u, _, _)| u)
            .collect();
        let detail = if !stale.is_empty() {
            tr_slots(
                "{stale} of {n} {stale|is|are} stale",
                lang,
                &slot_map(&[
                    ("stale", Value::from(stale.len())),
                    ("n", Value::from(rows.len())),
                ]),
            )
        } else {
            tr_slots(
                "{n|the one is|all # are} up to date",
                lang,
                &slot_map(&[("n", Value::from(rows.len()))]),
            )
        };
        items.push(AuditItem {
            ok: stale.is_empty(),
            fatal: false,
            label: tr("analysis freshness", lang).to_string(),
            detail,
            lines: stale.iter().map(|u| analysis_key(cfg, &u.src)).collect(),
            hint: "octavo analysis run".to_string(),
        });

        let gone: Vec<(String, &str, &str)> = units
            .iter()
            .flat_map(|u| {
                let k = analysis_key(cfg, &u.src);
                u.unmatched
                    .iter()
                    .map(move |(d, why)| (k.clone(), d.as_str(), *why))
            })
            .collect();
        if !gone.is_empty() || rows.iter().any(|(u, _, _)| !u.deps.is_empty()) {
            let detail = if !gone.is_empty() {
                tr_slots(
                    "{n} of the deps {n|matches|match} no file",
                    lang,
                    &slot_map(&[("n", Value::from(gone.len()))]),
                )
            } else {
                tr("every one of the deps matches a file", lang).to_string()
            };
            items.push(AuditItem {
                ok: gone.is_empty(),
                fatal: false,
                label: tr("analysis inputs", lang).to_string(),
                detail,
                lines: gone
                    .iter()
                    .map(|(k, d, why)| format!("{k}: {}", unmatched_note(d, why, lang)))
                    .collect(),
                hint: tr(
                    "check the spelling, or run the analysis that makes the file",
                    lang,
                )
                .to_string(),
            });
        }

        let orphans = orphan_results(cfg, values_dir)?;
        let detail = if !orphans.is_empty() {
            tr_slots(
                "{n} with no matching .qmd",
                lang,
                &slot_map(&[("n", Value::from(orphans.len()))]),
            )
        } else {
            tr("every one matches a .qmd", lang).to_string()
        };
        items.push(AuditItem {
            ok: orphans.is_empty(),
            fatal: false,
            label: tr("value files", lang).to_string(),
            detail,
            lines: orphans,
            hint: tr(
                "if you deleted or renamed a .qmd, delete its .json too",
                lang,
            )
            .to_string(),
        });
    }

    // -- values ({{…}} in the text)
    let loaded =
        val_loader::load_ordered_strict(values_dir).map_err(|()| "unreadable/malformed values json")?;
    let vals_map: BTreeMap<String, prep_values::Value> = loaded.values.into_iter().collect();
    let warn_lines: Vec<String> = loaded
        .warnings
        .iter()
        .map(|m| render_values_warning(m, lang))
        .collect();
    let mut refs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, src, is_app) in &srcs {
        let label = if *is_app {
            format!("{name}({})", tr("appendix", lang))
        } else {
            name.clone()
        };
        let text = read_text_universal(src)?;
        for k in prep_values::referenced(&text) {
            refs.entry(k).or_default().push(label.clone());
        }
    }
    let missing_vals: Vec<String> = refs
        .keys()
        .filter(|k| !vals_map.contains_key(*k))
        .cloned()
        .collect();
    let mut val_lines: Vec<String> = missing_vals
        .iter()
        .map(|k| format!("{{{{{k}}}}}  {}", refs[k].join("、")))
        .collect();
    val_lines.extend(warn_lines.iter().cloned());
    items.push(AuditItem {
        ok: missing_vals.is_empty() && warn_lines.is_empty(),
        fatal: !missing_vals.is_empty(),
        label: tr("{{…}} in the text", lang).to_string(),
        detail: if !missing_vals.is_empty() {
            tr_slots(
                "{n} unresolved",
                lang,
                &slot_map(&[("n", Value::from(missing_vals.len()))]),
            )
        } else {
            tr_slots(
                "{n|the one resolves|all # resolve}",
                lang,
                &slot_map(&[("n", Value::from(refs.len()))]),
            )
        },
        lines: val_lines,
        hint: tr("octavo analysis run, or check the spelling of the name", lang).to_string(),
    });

    // -- placeholder values & bibliography
    let accepted_map: HashMap<(String, String), String> = match cfg.values.get("bib_accepted") {
        None | Some(Value::Null) => HashMap::new(),
        Some(Value::Object(m)) if m.is_empty() => HashMap::new(),
        _ => return Err("non-empty bib_accepted"),
    };
    let bib_file_str = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .ok_or("missing bib_file")?;
    let bib_entries = bib::parse(Path::new(bib_file_str));
    let cfg_lang = cfg
        .values
        .get("lang")
        .and_then(Value::as_str)
        .unwrap_or("ja");
    let cfg_envs = cfg.values.get("theorem_envs").and_then(Value::as_object);
    let envs = crossref::theorem_envs(cfg_envs, cfg_lang).ok_or("invalid theorem_envs")?;
    let kind_strings = crossref::kinds_of(Some(&envs));
    let kind_refs: Vec<&str> = kind_strings.iter().map(String::as_str).collect();
    let mut cited: BTreeSet<String> = BTreeSet::new();
    for (_, src, _) in &srcs {
        let text = read_text_universal(src)?;
        cited.extend(md::cited_keys(&text, Some(&kind_refs)));
    }
    let bib_missing: Vec<String> = cited
        .iter()
        .filter(|k| !bib_entries.contains_key(*k))
        .cloned()
        .collect();
    let bib_dups = bib::duplicates(&bib_entries);
    let (bib_bad, _) = bib::problems(&bib_entries, &cited, &accepted_map, lang);

    if has_analysis {
        let ph = val_loader::placeholder_files(values_dir);
        let detail = if !ph.is_empty() {
            tr_slots(
                "the analysis has never run: {files} {n|is|are} the starter values octavo wrote",
                lang,
                &slot_map(&[
                    ("files", Value::String(ph.join(", "))),
                    ("n", Value::from(ph.len())),
                ]),
            )
        } else if !val_files.is_empty() {
            tr("these are real values", lang).to_string()
        } else {
            tr("no values yet (the analysis writes them)", lang).to_string()
        };
        items.push(AuditItem {
            ok: ph.is_empty(),
            fatal: true,
            label: tr("placeholder values", lang).to_string(),
            detail,
            lines: ph,
            hint: tr(
                "run the analysis with octavo analysis run — as it is, the numbers that get typeset are fake",
                lang,
            )
            .to_string(),
        });
    }

    items.push(AuditItem {
        ok: bib_missing.is_empty(),
        fatal: true,
        label: tr("citation keys", lang).to_string(),
        detail: if !bib_missing.is_empty() {
            tr_slots(
                "{n} {n|key is|keys are} not in the .bib",
                lang,
                &slot_map(&[("n", Value::from(bib_missing.len()))]),
            )
        } else {
            tr_slots(
                "{n|the one is|all # are} in the .bib",
                lang,
                &slot_map(&[("n", Value::from(cited.len()))]),
            )
        },
        lines: bib_missing,
        hint: "octavo checkbib / octavo bib pull".to_string(),
    });

    items.push(AuditItem {
        ok: bib_bad.is_empty() && bib_dups.is_empty(),
        fatal: false,
        label: tr("bib contents", lang).to_string(),
        detail: if !bib_bad.is_empty() || !bib_dups.is_empty() {
            let mut d = tr_slots(
                "{n} to look at",
                lang,
                &slot_map(&[("n", Value::from(bib_bad.len()))]),
            );
            if !bib_dups.is_empty() {
                d.push_str(&tr_slots(
                    " / {n} duplicate {n|pair|pairs}",
                    lang,
                    &slot_map(&[("n", Value::from(bib_dups.len()))]),
                ));
            }
            d
        } else {
            tr("nothing wrong", lang).to_string()
        },
        lines: bib_bad
            .iter()
            .map(|(k, w, _)| format!("{k}: {}", tr(w, lang)))
            .collect(),
        hint: tr(
            "octavo checkbib (what you decide not to fix goes in bib_accepted)",
            lang,
        )
        .to_string(),
    });

    // -- figures & tables
    let figs = figure_problems(cfg)?;
    items.push(AuditItem {
        ok: figs.is_empty(),
        fatal: true,
        label: tr("figure files", lang).to_string(),
        detail: if !figs.is_empty() {
            tr_slots(
                "{n} missing",
                lang,
                &slot_map(&[("n", Value::from(figs.len()))]),
            )
        } else {
            tr("every figure the text uses is there", lang).to_string()
        },
        lines: figs
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        hint: tr(
            "octavo analysis run (or octavo build, for a figure drawn in Typst)",
            lang,
        )
        .to_string(),
    });

    let drawn = diagram_sources(cfg);
    if !drawn.is_empty() {
        let old_figs = diagram_stale(cfg, &drawn);
        items.push(AuditItem {
            ok: old_figs.is_empty(),
            fatal: false,
            label: tr("figures drawn in Typst", lang).to_string(),
            detail: if !old_figs.is_empty() {
                tr_slots(
                    "{n} not drawn since {n|its .typ|their .typ} changed",
                    lang,
                    &slot_map(&[("n", Value::from(old_figs.len()))]),
                )
            } else {
                tr_slots(
                    "{n|the one is|all # are} up to date",
                    lang,
                    &slot_map(&[("n", Value::from(drawn.len()))]),
                )
            },
            lines: old_figs.iter().map(|p| cfg.rel(p)).collect(),
            hint: tr("octavo build draws them", lang).to_string(),
        });
    }

    let tbls = table_problems(cfg)?;
    items.push(AuditItem {
        ok: tbls.is_empty(),
        fatal: true,
        label: tr("table files", lang).to_string(),
        detail: if !tbls.is_empty() {
            tr_slots(
                "{n} missing",
                lang,
                &slot_map(&[("n", Value::from(tbls.len()))]),
            )
        } else {
            tr("every table the text uses is there", lang).to_string()
        },
        lines: tbls
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        hint: tr(
            "octavo analysis run (or octavo build, for a table made by hand)",
            lang,
        )
        .to_string(),
    });

    let made = handtable_sources(cfg);
    if !made.is_empty() {
        let clash = handtable_conflicts(cfg, &made);
        let old_tbls = handtable_stale(cfg, &made);
        let chosen = if !clash.is_empty() { &clash } else { &old_tbls };
        items.push(AuditItem {
            ok: clash.is_empty() && old_tbls.is_empty(),
            fatal: !clash.is_empty(),
            label: tr("tables made by hand", lang).to_string(),
            detail: if !clash.is_empty() {
                tr_slots(
                    "{n} also made by the analysis",
                    lang,
                    &slot_map(&[("n", Value::from(clash.len()))]),
                )
            } else if !old_tbls.is_empty() {
                tr_slots(
                    "{n} not made since {n|its .csv|their .csv} changed",
                    lang,
                    &slot_map(&[("n", Value::from(old_tbls.len()))]),
                )
            } else {
                tr_slots(
                    "{n|the one is|all # are} up to date",
                    lang,
                    &slot_map(&[("n", Value::from(made.len()))]),
                )
            },
            lines: chosen.iter().map(|p| cfg.rel(p)).collect(),
            hint: if !clash.is_empty() {
                tr("rename the .csv or the ov_table() name", lang).to_string()
            } else {
                tr("octavo build makes them", lang).to_string()
            },
        });
    }

    // -- cross-references
    let xr = collect_crossrefs(cfg)?;
    let mut bad_xr = xr.missing.clone();
    bad_xr.extend(xr.duplicate.iter().cloned());
    items.push(AuditItem {
        ok: bad_xr.is_empty(),
        fatal: true,
        label: tr("cross-references", lang).to_string(),
        detail: if !bad_xr.is_empty() {
            let mut d = tr_slots(
                "{n} {n|reference points|references point} at no label",
                lang,
                &slot_map(&[("n", Value::from(xr.missing.len()))]),
            );
            if !xr.duplicate.is_empty() {
                d.push_str(" / ");
                d.push_str(&tr_slots(
                    "{n} {n|label is|labels are} used twice",
                    lang,
                    &slot_map(&[("n", Value::from(xr.duplicate.len()))]),
                ));
            }
            d
        } else {
            tr("every @fig- / @tbl- / @eq- / @sec- has its label", lang).to_string()
        },
        lines: bad_xr
            .iter()
            .map(|(at, what)| format!("{at}  {what}"))
            .collect(),
        hint: tr_slots(
            "write the label on the figure, table, equation or heading: {example}",
            lang,
            &slot_map(&[("example", Value::String("{#fig-name}".to_string()))]),
        ),
    });

    items.push(AuditItem {
        ok: xr.unused.is_empty(),
        fatal: false,
        label: tr("unused labels", lang).to_string(),
        detail: if !xr.unused.is_empty() {
            tr_slots(
                "{n} {n|figure, table or equation is|figures, tables or equations are} never referred to",
                lang,
                &slot_map(&[("n", Value::from(xr.unused.len()))]),
            )
        } else {
            tr(
                "every labelled figure, table and equation is referred to",
                lang,
            )
            .to_string()
        },
        lines: xr
            .unused
            .iter()
            .map(|(at, what)| format!("{at}  {what}"))
            .collect(),
        hint: tr("refer to it with @label, or drop the label", lang).to_string(),
    });

    // -- placeholders, leftovers, asks, ::: blocks, hand-typed numbers
    let found = lint::collect(cfg)?;
    let phf = placeholder_figures(cfg);
    items.push(AuditItem {
        ok: phf.is_empty(),
        fatal: false,
        label: tr("placeholder figures and tables", lang).to_string(),
        detail: if !phf.is_empty() {
            tr_slots(
                "{n} {n|is still a placeholder|are still the placeholders} octavo wrote",
                lang,
                &slot_map(&[("n", Value::from(phf.len()))]),
            )
        } else {
            tr("no placeholders left", lang).to_string()
        },
        lines: phf,
        hint: tr(
            "octavo analysis run (ov_figure() / ov_table() in the .qmd rewrite them)",
            lang,
        )
        .to_string(),
    });

    let left = lint::leftovers(cfg)?;
    items.push(AuditItem {
        ok: left.is_empty(),
        fatal: false,
        label: tr("template leftovers", lang).to_string(),
        detail: if !left.is_empty() {
            tr_slots(
                "{n} octavo:example {n|mark|marks}",
                lang,
                &slot_map(&[("n", Value::from(left.len()))]),
            )
        } else {
            tr("no marks left", lang).to_string()
        },
        lines: left
            .iter()
            .map(|lo| format!("{}:{}  {}", lo.file, lo.line, lo.excerpt))
            .collect(),
        hint: tr("replace them with your own content, comment mark and all", lang).to_string(),
    });

    let mut asked: Vec<String> = Vec::new();
    for (_, src, _) in &srcs {
        let text = read_text_universal(src)?;
        let rel = cfg.rel(src);
        for (line, body) in writing::asks(&text) {
            asked.push(format!("{rel}:{line}  {body}"));
        }
    }
    if !asked.is_empty() {
        items.push(AuditItem {
            ok: false,
            fatal: false,
            label: tr("questions for the author", lang).to_string(),
            detail: tr_slots(
                "{n} <!-- ask: --> {n|comment|comments} left",
                lang,
                &slot_map(&[("n", Value::from(asked.len()))]),
            ),
            lines: asked,
            hint: tr(
                "answer each one (write the sentence, or tell the assistant), then delete the comment",
                lang,
            )
            .to_string(),
        });
    }

    let divs = lint::div_issues(cfg)?;
    items.push(AuditItem {
        ok: divs.is_empty(),
        fatal: false,
        label: tr("::: blocks", lang).to_string(),
        detail: if !divs.is_empty() {
            tr_slots(
                "{n} {n|is|are} not read as meant",
                lang,
                &slot_map(&[("n", Value::from(divs.len()))]),
            )
        } else {
            tr("every ::: block is read as a block", lang).to_string()
        },
        lines: divs
            .iter()
            .map(|d| {
                format!(
                    "{}:{}  {}  [{}]",
                    d.file,
                    d.line,
                    d.excerpt,
                    lint::div_issue_text(d, lang)
                )
            })
            .collect(),
        hint: tr("octavo lint", lang).to_string(),
    });

    items.push(AuditItem {
        ok: found.is_empty(),
        fatal: false,
        label: tr("hand-typed numbers", lang).to_string(),
        detail: if !found.is_empty() {
            tr_slots(
                "{n} found",
                lang,
                &slot_map(&[("n", Value::from(found.len()))]),
            )
        } else {
            tr("none found", lang).to_string()
        },
        lines: found
            .iter()
            .map(|f| {
                format!(
                    "{}:{}  {}  [{}]",
                    f.file,
                    f.line,
                    f.text,
                    lint::kind_label(f.kind, lang)
                )
            })
            .collect(),
        hint: tr(
            "octavo lint (what is not a result: [40%]{.no-lint} in the text, or lint_accepted)",
            lang,
        )
        .to_string(),
    });

    // -- length
    let lengths = length_problems(cfg, &vals_map, lang)?;
    if !lengths.is_empty() {
        let over: Vec<&(String, i64, i64, String)> =
            lengths.iter().filter(|(_, got, lim, _)| got > lim).collect();
        let lines = if !over.is_empty() {
            over.iter()
                .map(|(lab, got, lim, u)| {
                    tr_slots(
                        "{label}: {got}{unit} (limit {limit}{unit}, over by {excess}{unit})",
                        lang,
                        &slot_map(&[
                            ("label", Value::String(lab.clone())),
                            ("got", Value::String(fmt_commas(*got))),
                            ("limit", Value::String(fmt_commas(*lim))),
                            ("excess", Value::String(fmt_commas(*got - *lim))),
                            ("unit", Value::String(u.clone())),
                        ]),
                    )
                })
                .collect()
        } else {
            lengths
                .iter()
                .map(|(lab, got, lim, u)| {
                    format!("{lab}: {}{u} / {}{u}", fmt_commas(*got), fmt_commas(*lim))
                })
                .collect()
        };
        items.push(AuditItem {
            ok: over.is_empty(),
            fatal: !over.is_empty(),
            label: tr("length", lang).to_string(),
            detail: if !over.is_empty() {
                tr_slots(
                    "{n} {n|is|are} over the limit",
                    lang,
                    &slot_map(&[("n", Value::from(over.len()))]),
                )
            } else {
                tr("within the limits", lang).to_string()
            },
            lines,
            hint: tr("cut it down, or check the journal rules", lang).to_string(),
        });
    }

    // -- data fingerprints
    let data_dir = cfg.root.join("data");
    if data_dir.is_dir() {
        let manifest: Map<String, Value> = fs::read_to_string(data_dir.join("HASHES.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default();
        let (recorded_at, recorded_files) = match manifest.get("files") {
            Some(Value::Object(f)) => (
                manifest.get("_recorded").map_or_else(String::new, py_str),
                f.clone(),
            ),
            _ => (String::new(), Map::new()),
        };
        let was_in: Map<String, Value> = match manifest.get("inputs") {
            Some(Value::Object(m)) => m
                .iter()
                .filter(|(_, v)| {
                    v.as_object()
                        .and_then(|o| o.get("files"))
                        .is_some_and(Value::is_object)
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            _ => Map::new(),
        };
        let has_record = !recorded_files.is_empty() || !was_in.is_empty();

        let drift = if !has_record {
            Vec::new()
        } else {
            let filtered_rec: Map<String, Value> = recorded_files
                .iter()
                .filter(|(rel, _)| dataset_counted(cfg, rel))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let mut cache = HashCache::open(cfg, true)?;
            let now = dataset_scan(cfg, &mut cache)?;
            let now_in = dataset_scan_inputs(cfg, &mut cache)?;
            cache.save();
            let mut d = Vec::new();
            diff_fingerprints(&filtered_rec, &now, "", &mut d)?;
            for (name, got_files) in &now_in {
                let empty = Map::new();
                let was_files = was_in
                    .get(name)
                    .and_then(Value::as_object)
                    .and_then(|o| o.get("files"))
                    .and_then(Value::as_object)
                    .unwrap_or(&empty);
                diff_fingerprints(was_files, got_files, &format!("{name}:"), &mut d)?;
            }
            d
        };

        let detail = if !has_record {
            let mut cache = HashCache::open(cfg, true)?;
            let scanned = dataset_scan(cfg, &mut cache)?;
            cache.save();
            tr_slots(
                "nothing recorded ({n} {n|file|files} under data/)",
                lang,
                &slot_map(&[("n", Value::from(scanned.len()))]),
            )
        } else if !drift.is_empty() {
            tr_slots(
                "{n} {n|differs|differ} from the record",
                lang,
                &slot_map(&[("n", Value::from(drift.len()))]),
            )
        } else {
            tr_slots(
                "matches the record from {when} ({n} {n|file|files})",
                lang,
                &slot_map(&[
                    ("when", Value::String(recorded_at)),
                    ("n", Value::from(recorded_files.len())),
                ]),
            )
        };

        items.push(AuditItem {
            ok: has_record && drift.is_empty(),
            fatal: false,
            label: tr("data fingerprints", lang).to_string(),
            detail,
            lines: drift
                .iter()
                .map(|d| format!("[{}] {}", d.label(lang), d.path))
                .collect(),
            hint: tr("octavo data hash to record / status to check", lang).to_string(),
        });
    }

    // -- self-citations (--anonymous)
    if anonymous {
        let mine = self_citations(cfg)?;
        items.push(AuditItem {
            ok: mine.is_empty(),
            fatal: false,
            label: tr("self-citations", lang).to_string(),
            detail: if !mine.is_empty() {
                tr_slots(
                    "{n} {n|candidate|candidates}",
                    lang,
                    &slot_map(&[("n", Value::from(mine.len()))]),
                )
            } else {
                tr("none found", lang).to_string()
            },
            lines: mine,
            hint: tr(
                "for blind review, decide whether to mask them as Author (year) — it depends on the journal",
                lang,
            )
            .to_string(),
        });
    }

    // -- environment record
    if has_analysis && !val_files.is_empty() {
        let sess = session_info(values_dir);
        let detail = if !sess.is_empty() {
            sess.iter()
                .map(|(k, v)| {
                    let eng = v
                        .get("engine")
                        .map_or_else(|| "?".to_string(), py_str);
                    let ver = v.get("version").map_or_else(String::new, py_str);
                    format!("{k}: {eng} {ver}")
                })
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            tr("no _session in the value files", lang).to_string()
        };
        items.push(AuditItem {
            ok: !sess.is_empty(),
            fatal: false,
            label: tr("environment record", lang).to_string(),
            detail,
            lines: Vec::new(),
            hint: tr(
                "running the analysis once records it (for the replication package)",
                lang,
            )
            .to_string(),
        });
    }

    Ok(items)
}

/// Port of `octavo/audit.py::run`: format the full check report and return `(stdout, exit_code)`.
pub fn run_text(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
    strict: bool,
    verbose: bool,
    anonymous: bool,
    json: bool,
) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let items = collect(&cfg, anonymous, lang)?;

    let bad_fatal = items.iter().filter(|i| !i.ok && i.fatal).count();
    let bad_warn = items.iter().filter(|i| !i.ok && !i.fatal).count();

    let (ok_m, warn_m, ng_m) = marks(lang);
    let width = items
        .iter()
        .map(|i| i.label.chars().count())
        .max()
        .unwrap_or(14);

    let mut out = String::new();
    for item in &items {
        let mark = if item.ok {
            ok_m
        } else if item.fatal {
            ng_m
        } else {
            warn_m
        };
        let pad = width.saturating_sub(item.label.chars().count());
        let _ = writeln!(out, "[{mark}] {}{}  {}", item.label, " ".repeat(pad), item.detail);
        let show_n = if verbose || item.fatal {
            item.lines.len()
        } else {
            item.lines.len().min(3)
        };
        for line in &item.lines[..show_n] {
            let _ = writeln!(out, "           {line}");
        }
        if item.lines.len() > show_n {
            let more = tr_slots(
                "…and {n} more (--verbose for all of them)",
                lang,
                &slot_map(&[("n", Value::from(item.lines.len() - show_n))]),
            );
            let _ = writeln!(out, "           {more}");
        }
        if !item.ok && !item.hint.is_empty() {
            let _ = writeln!(out, "           -> {}", item.hint);
        }
    }

    let _ = writeln!(out);
    if bad_fatal > 0 {
        let _ = writeln!(
            out,
            "{}",
            tr_slots(
                "{n} fatal. Typesetting this would be wrong",
                lang,
                &slot_map(&[("n", Value::from(bad_fatal))])
            )
        );
    } else if bad_warn > 0 {
        let _ = writeln!(
            out,
            "{}",
            tr_slots(
                "nothing fatal ({n} to look at)",
                lang,
                &slot_map(&[("n", Value::from(bad_warn))])
            )
        );
    } else {
        let _ = writeln!(out, "{}", tr("All clear. Ready to submit", lang));
    }

    let rc = u8::from(bad_fatal > 0 || (strict && bad_warn > 0));
    if json {
        let summary = out.trim_end_matches('\n').rsplit('\n').next().unwrap_or("").to_string();
        let items: Vec<Value> = items
            .iter()
            .map(|i| {
                serde_json::json!({
                    "ok": i.ok, "fatal": i.fatal, "label": i.label, "detail": i.detail,
                    "lines": i.lines, "hint": i.hint, "places": places(&cfg, &i.lines),
                })
            })
            .collect();
        let doc = serde_json::json!({
            "ok": rc == 0, "fatal": bad_fatal, "warnings": bad_warn, "summary": summary,
            "text": out, "items": items,
        });
        return Ok((py_json_dumps(&doc) + "\n", rc));
    }
    Ok((out, rc))
}

/// The detail lines of the form `file[:line]  text` that name a file in the project
/// (`audit.py::places`; the extension puts them in the Problems view).
fn places(cfg: &Config, lines: &[String]) -> Vec<Value> {
    static PLACE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(\S+?)(?::(\d+))?(?:\s{2,}(.*))?$").unwrap()
    });
    let mut out = Vec::new();
    for line in lines {
        let Some(m) = PLACE.captures(line) else {
            continue;
        };
        if !cfg.root.join(&m[1]).is_file() {
            continue;
        }
        let at = m.get(2).and_then(|n| n.as_str().parse::<i64>().ok());
        out.push(serde_json::json!({
            "path": &m[1], "line": at, "text": m.get(3).map_or("", |t| t.as_str()),
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp_project(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "octavo-audit-test-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fmt_commas_formats_positive_zero_and_negative() {
        assert_eq!(fmt_commas(0), "0");
        assert_eq!(fmt_commas(999), "999");
        assert_eq!(fmt_commas(1000), "1,000");
        assert_eq!(fmt_commas(1234567), "1,234,567");
        assert_eq!(fmt_commas(-1523), "-1,523");
    }

    #[test]
    fn refuses_translation_pairs_and_pinned_writing_packs() {
        // Translation pair refusal
        let dir = tmp_project("translation");
        fs::write(
            dir.join("octavo.toml"),
            "lang = \"ja\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("docs/paper")).unwrap();
        fs::write(
            dir.join("docs/paper/paper.md"),
            "---\ntitle: 論文\n---\n\n# はじめに\n\n本文。\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/paper/paper.en.md"),
            "---\ntitle: Paper\n---\n\n# Introduction\n\nBody.\n",
        )
        .unwrap();
        let res = run_text(None, Some(&dir), "en", false, false, false, false);
        assert_eq!(res, Err("translation pairs not ported"));
        let _ = fs::remove_dir_all(&dir);

        // Pinned writing pack refusal
        let dir = tmp_project("pinned-pack");
        fs::write(
            dir.join("octavo.toml"),
            "lang = \"en\"\nwriting = [\"base@v1\"]\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("docs/paper")).unwrap();
        fs::write(
            dir.join("docs/paper/paper.md"),
            "---\ntitle: Paper\n---\n\n# Intro\n\nBody.\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("notes/writing/base/rules")).unwrap();
        fs::write(dir.join("notes/writing/base/pack.md"), "---\ntitle: Base\n---\n").unwrap();
        fs::write(
            dir.join("notes/writing/base/rules/core.md"),
            "## Rule\n\nKeep it clear.\n",
        )
        .unwrap();
        let res = run_text(None, Some(&dir), "en", false, false, false, false);
        assert_eq!(res, Err("pinned writing pack"));
        let _ = fs::remove_dir_all(&dir);
    }
}
