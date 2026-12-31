//! Files, relative paths and the names of outputs.

use super::*;

/// Write `text` atomically only when its content differs.
pub(super) fn put_text(path: &Path, text: &str) -> std::io::Result<bool> {
    if let Ok(existing) = fs::read_to_string(path) {
        let norm = if existing.contains('\r') {
            existing.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            existing
        };
        if norm == text {
            return Ok(false);
        }
    }
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)?;
    Ok(true)
}

/// POSIX relative path from `start` to `target` (`os.path.relpath`).
pub(crate) fn relpath(target: &Path, start: &Path) -> String {
    let t = py_resolve(target).unwrap_or_else(|_| target.to_path_buf());
    let s = py_resolve(start).unwrap_or_else(|_| start.to_path_buf());
    let tc: Vec<_> = t.components().collect();
    let sc: Vec<_> = s.components().collect();
    let mut common = 0;
    while common < tc.len() && common < sc.len() && tc[common] == sc[common] {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for c in &sc[common..] {
        if matches!(c, Component::Normal(_)) {
            parts.push("..".to_string());
        }
    }
    for c in &tc[common..] {
        if let Component::Normal(os) = c {
            parts.push(os.to_string_lossy().into_owned());
        }
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// Common ancestor of paths (`os.path.commonpath`).
pub(super) fn common_path(paths: &[PathBuf]) -> PathBuf {
    let comps: Vec<Vec<Component<'_>>> = paths.iter().map(|p| p.components().collect()).collect();
    let Some(first) = comps.first() else {
        return PathBuf::new();
    };
    let mut out = PathBuf::new();
    for (i, c) in first.iter().enumerate() {
        if comps.iter().all(|v| v.get(i) == Some(c)) {
            out.push(c.as_os_str());
        } else {
            break;
        }
    }
    out
}

/// `TypstBackend.root_arg` resolved as an absolute path (`typst_slides._root_path`).
pub(crate) fn typst_root_path(cfg: &Config, out_dir: &Path) -> Result<PathBuf, BuildRefused> {
    let fig_dir = cfg
        .values
        .get("figure_dir")
        .and_then(Value::as_str)
        .ok_or(BuildRefused("missing figure_dir"))?;
    let tbl_dir = cfg
        .values
        .get("table_dir")
        .and_then(Value::as_str)
        .ok_or(BuildRefused("missing table_dir"))?;
    let dirs = [
        py_resolve(&cfg.root).map_err(|_| BuildRefused("resolve root"))?,
        py_resolve(out_dir).map_err(|_| BuildRefused("resolve out_dir"))?,
        py_resolve(Path::new(fig_dir)).map_err(|_| BuildRefused("resolve figure_dir"))?,
        py_resolve(Path::new(tbl_dir)).map_err(|_| BuildRefused("resolve table_dir"))?,
    ];
    Ok(common_path(&dirs))
}

pub(crate) fn file_stem(backend: &BackendAttrs, name: &str, part: Option<&str>) -> String {
    if let Some(p) = part
        && !backend.session_tag.is_empty()
        && let Some(prefix) = name.strip_suffix(&format!("-{p}"))
    {
        return format!("{prefix}-{}-{p}", backend.session_tag);
    }
    format!("{name}{}", backend.name_suffix)
}

pub(super) fn out_name(backend: &BackendAttrs, ctx: &Ctx<'_>) -> String {
    if ctx.standalone() {
        format!(
            "{}{}",
            file_stem(backend, &ctx.doc_name, ctx.doc.part.as_deref()),
            backend.ext
        )
    } else {
        format!(
            "{}{}",
            if ctx.appendix { "appendix" } else { "body" },
            backend.ext
        )
    }
}
