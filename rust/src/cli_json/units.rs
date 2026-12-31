//! The `.qmd` files of a project (`analysis` in the settings), and whether each is up to date.

use super::*;

/// Port of `octavo/inputs.py::PREFIX`: `([A-Za-z][A-Za-z0-9_-]+):(?![/\\]{2})(.*)\Z`.
pub(super) fn split_input_prefix(pat: &str) -> Option<(&str, &str)> {
    let (name, rest) = pat.split_once(':')?;
    let bytes = name.as_bytes();
    if bytes.len() < 2
        || !bytes[0].is_ascii_alphabetic()
        || !bytes[1..]
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let rb = rest.as_bytes();
    if rb.len() >= 2 && matches!(rb[0], b'/' | b'\\') && matches!(rb[1], b'/' | b'\\') {
        return None;
    }
    Some((name, rest.trim_start_matches('/')))
}

pub(crate) fn input_env_name(name: &str) -> String {
    let mut out = String::from("OCTAVO_INPUT_");
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else {
            out.push('_');
        }
    }
    out
}

/// The folders of the declared inputs, by name.
pub(crate) fn declared_inputs(cfg: &Config) -> Result<HashMap<String, PathBuf>, &'static str> {
    Ok(crate::inputs::declared(cfg)?.into_iter().map(|i| (i.name, i.path)).collect())
}

pub(super) fn has_glob_magic(s: &str) -> bool {
    s.contains('*') || s.contains('?') || s.contains('[')
}

/// Port of `pathlib.PurePath.stem`.
pub(crate) fn py_stem(p: &Path) -> String {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(i) = name.rfind('.')
        && i > 0
        && i + 1 < name.len()
    {
        return name[..i].to_string();
    }
    name
}

#[derive(Debug, Clone)]
pub(crate) struct AnalysisUnit {
    pub(crate) src: PathBuf,
    pub(crate) deps: Vec<PathBuf>,
    pub(crate) manual: bool,
    pub(crate) unmatched: Vec<(String, &'static str)>,
}

pub(super) fn expand_analysis_pats(
    cfg: &Config,
    known: &HashMap<String, PathBuf>,
    pats: &[String],
    mut unmatched: Option<&mut Vec<(String, &'static str)>>,
) -> Result<Vec<PathBuf>, &'static str> {
    let mut out = Vec::new();
    for pat in pats {
        let s = pat.as_str();
        let (base, s_in): (&Path, &str) = if let Some((name, rest)) = split_input_prefix(s) {
            let Some(in_root) = known.get(name) else {
                if let Some(u) = unmatched.as_deref_mut() {
                    u.push((s.to_string(), "no-input"));
                }
                continue;
            };
            if !in_root.is_dir() {
                if let Some(u) = unmatched.as_deref_mut() {
                    u.push((s.to_string(), "no-folder"));
                }
                let resolved = config::py_resolve(&in_root.join(rest))
                    .map_err(|_| "cannot resolve analysis path")?;
                out.push(resolved);
                continue;
            }
            (in_root.as_path(), rest)
        } else {
            (cfg.root.as_path(), s)
        };

        let got: Vec<PathBuf> = if has_glob_magic(s_in) {
            let matched = config::py_glob(base, s_in).map_err(|_| "cannot glob analysis path")?;
            let mut hits = Vec::new();
            for p in matched {
                let fname = p
                    .file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default();
                if fname.starts_with('.') {
                    continue;
                }
                hits.push(config::py_resolve(&p).map_err(|_| "cannot resolve analysis glob hit")?);
            }
            out.extend(hits.iter().cloned());
            hits
        } else {
            let resolved =
                config::py_resolve(&base.join(s_in)).map_err(|_| "cannot resolve analysis path")?;
            out.push(resolved.clone());
            if resolved.exists() {
                vec![resolved]
            } else {
                Vec::new()
            }
        };

        let whole = match s_in.rsplit_once('/') {
            Some((dir_part, last_part)) => {
                (last_part == "*" || last_part == "**")
                    && !has_glob_magic(dir_part)
                    && base.join(dir_part).is_dir()
            }
            None => false,
        };
        if got.is_empty()
            && !whole
            && let Some(u) = unmatched.as_deref_mut()
        {
            u.push((s.to_string(), "nothing"));
        }
    }
    Ok(out)
}

pub(super) static QMD_FM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---[ \t]*\n(.*?)\n---[ \t]*(?:\n|\z)").unwrap());
pub(super) static QMD_OCTAVO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\Aoctavo\s*:\s*\z").unwrap());
pub(super) static QMD_ITEM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s*-\s+(.*)\z").unwrap());
pub(super) static QMD_KV_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\s+(manual|deps)\s*:\s*(.*)\z").unwrap());

pub(super) fn qmd_settings(src: &Path) -> (Option<bool>, Vec<String>) {
    let Ok(text) = read_text_universal(src) else {
        return (None, Vec::new());
    };
    let trimmed = text.trim_start_matches('\u{feff}');
    let Some(caps) = QMD_FM_RE.captures(trimmed) else {
        return (None, Vec::new());
    };
    let mut manual: Option<bool> = None;
    let mut deps: Vec<String> = Vec::new();
    let mut inside = false;
    let mut key: Option<&str> = None;

    for raw in caps[1].split('\n') {
        if py_strip(raw).is_empty() || raw.trim_start_matches(is_py_ws).starts_with('#') {
            continue;
        }
        if !raw.chars().next().is_some_and(is_py_ws) {
            inside = QMD_OCTAVO_RE.is_match(raw);
            key = None;
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(item) = QMD_ITEM_RE.captures(raw)
            && key == Some("deps")
        {
            deps.push(
                py_strip(&item[1])
                    .trim_matches(['"', '\''])
                    .to_string(),
            );
            continue;
        }
        let Some(kv) = QMD_KV_RE.captures(raw) else {
            continue;
        };
        let k = kv.get(1).unwrap().as_str();
        let val = py_strip(kv.get(2).unwrap().as_str());
        key = Some(k);
        if k == "manual" {
            let low = val.to_lowercase();
            manual = Some(low == "true" || low == "yes");
        } else if val.starts_with('[') {
            deps = val
                .trim_matches(['[', ']'])
                .split(',')
                .filter(|x| !py_strip(x).is_empty())
                .map(|x| py_strip(x).trim_matches(['"', '\'']).to_string())
                .collect();
        } else if !val.is_empty() {
            deps = vec![val.trim_matches(['"', '\'']).to_string()];
        }
    }
    (manual, deps)
}

pub(super) fn value_string_list(v: Option<&Value>) -> Result<Vec<String>, &'static str> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or("non-string analysis pattern")?;
                out.push(s.to_string());
            }
            Ok(out)
        }
        _ => Err("non-list analysis deps"),
    }
}

pub(super) fn dedup_preserve_order<T: Eq + std::hash::Hash + Clone>(items: Vec<T>) -> Vec<T> {
    let mut seen = HashSet::with_capacity(items.len());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

pub(crate) fn analysis_units(cfg: &Config) -> Result<Vec<AnalysisUnit>, &'static str> {
    let analysis = match cfg.values.get("analysis") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(arr)) => arr,
        _ => return Err("non-list analysis setting"),
    };
    let known = declared_inputs(cfg)?;
    let common_pats = value_string_list(cfg.values.get("analysis_deps"))?;
    let mut missing_common: Vec<(String, &'static str)> = Vec::new();
    let common = expand_analysis_pats(cfg, &known, &common_pats, Some(&mut missing_common))?;

    // Preserve first-seen insertion order like Python's `dict`, updating in-place on override.
    let mut found: Vec<(PathBuf, AnalysisUnit, bool)> = Vec::new();
    let mut index: HashMap<PathBuf, usize> = HashMap::new();

    for item in analysis {
        let (src_pat, dep_pats, manual) = match item {
            Value::String(s) => (s.as_str(), Vec::new(), false),
            Value::Object(m) => {
                let Some(src) = m.get("src").and_then(Value::as_str) else {
                    return Err("invalid analysis entry");
                };
                let manual = match m.get("manual") {
                    None => false,
                    Some(Value::Bool(b)) => *b,
                    _ => return Err("invalid analysis manual flag"),
                };
                let deps = value_string_list(m.get("deps"))?;
                (src, deps, manual)
            }
            _ => return Err("invalid analysis entry"),
        };

        let explicit = !has_glob_magic(src_pat);
        let mut missing: Vec<(String, &'static str)> = Vec::new();
        let extra = expand_analysis_pats(cfg, &known, &dep_pats, Some(&mut missing))?;
        let src_list = [src_pat.to_string()];
        for p in expand_analysis_pats(cfg, &known, &src_list, None)? {
            if let Some(&idx) = index.get(&p)
                && (found[idx].2 || !explicit)
            {
                continue;
            }
            let mut m_flag = manual;
            let mut d = extra.clone();
            let mut gone = missing.clone();
            if !explicit {
                let (own_manual, own_deps) = qmd_settings(&p);
                if let Some(om) = own_manual {
                    m_flag = om;
                }
                if !own_deps.is_empty() {
                    let expanded = expand_analysis_pats(cfg, &known, &own_deps, Some(&mut gone))?;
                    d.extend(expanded);
                }
            }
            let mut all_deps = Vec::with_capacity(common.len() + d.len());
            all_deps.extend(common.iter().cloned());
            all_deps.extend(d);
            let mut all_unmatched = Vec::with_capacity(missing_common.len() + gone.len());
            all_unmatched.extend(missing_common.iter().cloned());
            all_unmatched.extend(gone);
            let unit = AnalysisUnit {
                src: p.clone(),
                deps: dedup_preserve_order(all_deps),
                manual: m_flag,
                unmatched: dedup_preserve_order(all_unmatched),
            };
            if let Some(&idx) = index.get(&p) {
                found[idx] = (p, unit, explicit);
            } else {
                index.insert(p.clone(), found.len());
                found.push((p, unit, explicit));
            }
        }
    }

    Ok(found.into_iter().map(|(_, u, _)| u).collect())
}

pub(crate) fn orphan_results(cfg: &Config, values_dir: &Path) -> Result<Vec<String>, &'static str> {
    let analysis = match cfg.values.get("analysis") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(arr)) => arr,
        _ => return Err("non-list analysis setting"),
    };
    if analysis.is_empty() {
        return Ok(Vec::new());
    }
    let stems: HashSet<String> = analysis_units(cfg)?
        .into_iter()
        .map(|u| py_stem(&u.src))
        .collect();
    let orphans = val_loader::files(values_dir)
        .into_iter()
        .filter(|p| !stems.contains(&py_stem(p)))
        .map(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect();
    Ok(orphans)
}

pub(crate) const STAMP_NAME: &str = ".analysis-stamp.json";

pub(super) static CHUNK_LANG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*`{3,}\s*\{\s*([A-Za-z]+)").unwrap());
pub(super) static ENGINE_FM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---[ \t]*\n(.*?)\n---").unwrap());
pub(super) static ENGINE_JUPYTER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(?:engine:\s*jupyter|jupyter:)").unwrap());

pub(crate) fn analysis_key(cfg: &Config, src: &Path) -> String {
    match src.strip_prefix(&cfg.root) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => src.to_string_lossy().replace('\\', "/"),
    }
}

pub(crate) fn mtime_secs(p: &Path) -> Option<f64> {
    let meta = fs::metadata(p).ok()?;
    let modified = meta.modified().ok()?;
    let secs = match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    };
    Some(secs)
}

pub(crate) fn unit_newest(u: &AnalysisUnit) -> f64 {
    let mut best = if u.src.exists() {
        mtime_secs(&u.src).unwrap_or(0.0)
    } else {
        0.0
    };
    for p in &u.deps {
        if p.exists()
            && let Some(ts) = mtime_secs(p)
            && ts > best
        {
            best = ts;
        }
    }
    best
}

pub(crate) fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub(crate) fn digest_paths(paths: &[&Path]) -> String {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    for p in paths {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        h.update(name.as_bytes());
        h.update(b"\0");
        match fs::File::open(p) {
            Ok(mut f) => loop {
                match f.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => h.update(&buf[..n]),
                    Err(_) => {
                        h.update(b"\0missing");
                        break;
                    }
                }
            },
            Err(_) => {
                h.update(b"\0missing");
            }
        }
        h.update(b"\0");
    }
    let digest = h.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub(crate) fn unit_digest(u: &AnalysisUnit) -> String {
    let mut sorted_deps: Vec<&Path> = u.deps.iter().map(PathBuf::as_path).collect();
    sorted_deps.sort_by_key(|p| path_str(p));
    let mut all = Vec::with_capacity(1 + sorted_deps.len());
    all.push(u.src.as_path());
    all.extend(sorted_deps);
    digest_paths(&all)
}

pub(crate) fn read_stamp(cfg: &Config) -> Map<String, Value> {
    let Some(values_dir) = cfg.values.get("values_dir").and_then(Value::as_str) else {
        return Map::new();
    };
    let path = Path::new(values_dir).join(STAMP_NAME);
    let Ok(bytes) = fs::read(path) else {
        return Map::new();
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

pub(super) fn py_to_float(v: Option<&Value>) -> Option<f64> {
    match v {
        None => Some(0.0),
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        Some(Value::String(s)) => py_strip(s).parse::<f64>().ok(),
        _ => None,
    }
}

pub(crate) fn is_stale(cfg: &Config, u: &AnalysisUnit, stamp: &Map<String, Value>) -> bool {
    let k = analysis_key(cfg, &u.src);
    let Some(rec) = stamp.get(&k).and_then(Value::as_object) else {
        return true;
    };
    let Some(recorded) = py_to_float(rec.get("newest")) else {
        return true;
    };
    if unit_newest(u) <= recorded + 1e-6 {
        return false;
    }
    match rec.get("hash").and_then(Value::as_str) {
        Some(h) if !h.is_empty() => h != unit_digest(u),
        _ => true,
    }
}

pub(crate) fn qmd_engine(src: &Path) -> &'static str {
    let Ok(bytes) = fs::read(src) else {
        return "r";
    };
    let decoded = String::from_utf8_lossy(&bytes);
    let text = if decoded.contains('\r') {
        decoded.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        decoded.into_owned()
    };
    let mut has_r = false;
    let mut has_py = false;
    for caps in CHUNK_LANG_RE.captures_iter(&text) {
        let lang = caps[1].to_lowercase();
        if lang == "r" {
            has_r = true;
        } else if lang == "python" {
            has_py = true;
        }
    }
    if !has_py
        && let Some(fm) = ENGINE_FM_RE.captures(&text)
        && ENGINE_JUPYTER_RE.is_match(&fm[1])
    {
        has_py = true;
    }
    if has_py && has_r {
        "r+python"
    } else if has_py {
        "python"
    } else {
        "r"
    }
}

pub(crate) fn analysis_engines(cfg: &Config) -> Result<HashSet<&'static str>, &'static str> {
    let mut out = HashSet::new();
    for u in analysis_units(cfg)? {
        if u.src.is_file() {
            for part in qmd_engine(&u.src).split('+') {
                out.insert(part);
            }
        }
    }
    Ok(out)
}

pub(crate) fn quarto_version() -> Option<String> {
    let exe = crate::analysis::which("quarto")?;
    let output = ProcessCommand::new(exe)
        .arg("--version")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let decoded = String::from_utf8_lossy(&output.stdout);
    let norm = if decoded.contains('\r') {
        decoded.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        decoded.into_owned()
    };
    let first = py_strip(&norm).split('\n').next().unwrap_or("");
    if first.is_empty() {
        None
    } else {
        Some(first.to_string())
    }
}
