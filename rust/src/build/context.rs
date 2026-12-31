//! `Ctx`: what is known of one conversion while it runs.

use super::*;

/// Profile defaults.
#[derive(Debug, Clone, Copy)]
pub(super) struct ProfileOpts {
    pub(super) toc: bool,
    pub(super) number_sections: bool,
    pub(super) abstract_opt: bool,
}

pub(super) fn profile_defaults(profile: &str) -> Result<ProfileOpts, Refused> {
    match profile {
        "paper" => Ok(ProfileOpts {
            toc: false,
            number_sections: false,
            abstract_opt: true,
        }),
        "handout" => Ok(ProfileOpts {
            toc: true,
            number_sections: true,
            abstract_opt: false,
        }),
        "slides" | "poster" => Ok(ProfileOpts {
            toc: false,
            number_sections: false,
            abstract_opt: false,
        }),
        _ => Err(Refused),
    }
}

/// Manuscripts as the editor has them, not saved yet: (canonical path, text). The preview server's request brings
/// them (`texts`), and they hold until the next request: what is done after the answer reads the same text.
pub(super) static UNSAVED: std::sync::Mutex<Vec<(std::path::PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn set_unsaved(texts: Vec<(std::path::PathBuf, String)>) {
    *UNSAVED.lock().unwrap() = texts;
}

pub(super) fn unsaved(path: &Path) -> Option<String> {
    let held = UNSAVED.lock().unwrap();
    if held.is_empty() {
        return None;
    }
    let real = fs::canonicalize(path).ok()?;
    held.iter().find(|(p, _)| *p == real).map(|(_, t)| t.clone())
}

/// Read a UTF-8 file with Python universal newline translation (`\r\n` / `\r` -> `\n`).
pub(crate) fn read_md(path: &Path) -> Result<String, Refused> {
    let s = match unsaved(path) {
        Some(text) => text,
        None => String::from_utf8(fs::read(path).map_err(|_| Refused)?).map_err(|_| Refused)?,
    };
    if !s.contains('\r') {
        return Ok(s);
    }
    Ok(s.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Sorted list of file names in `dir`.
pub(super) fn dir_file_names(dir: &Path) -> Vec<String> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// Strip `// ...` Typst line comments (`TypstBackend.includes_appendix` / `splits_appendix`).
pub(crate) fn strip_typst_line_comments(layout: &str) -> String {
    layout
        .split('\n')
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Layout file beside the manuscript.
pub(super) fn layout_text(doc: &Document, backend: &BackendAttrs) -> String {
    if backend.main_name.is_empty() {
        return String::new();
    }
    let Some(parent) = doc.src.parent() else {
        return String::new();
    };
    let path = parent.join(&backend.main_name);
    match fs::read(path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(s) => s.replace("\r\n", "\n").replace('\r', "\n"),
            Err(_) => String::new(),
        },
        Err(_) => String::new(),
    }
}

/// `Backend.includes_appendix`.
pub(super) fn includes_appendix(layout: &str, backend: &BackendAttrs) -> bool {
    if backend.main_name.ends_with(".tex") {
        return pandoc_out::includes_appendix(layout);
    }
    INCLUDE_APPENDIX_RE.is_match(&strip_typst_line_comments(layout))
}

/// `TypstBackend.splits_appendix` (shared by all `RUST_BACKENDS`).
pub(crate) fn splits_appendix(layout: &str) -> bool {
    strip_typst_line_comments(layout).contains("octavo-part")
}

/// `octavo/build.py::appendix_apart`.
pub(crate) fn appendix_apart(cfg: &Config, doc: &Document, backend: &BackendAttrs) -> bool {
    backend.pandoc_to == "typst"
        && splits_appendix(&layout_text(doc, backend))
        && cfg.values.get("appendix_separate").is_some_and(py_truthy)
}

/// `octavo/build.py::fixes_numbers`.
pub(super) fn fixes_numbers(doc: &Document, backend: &BackendAttrs) -> bool {
    backend.fixed_numbering && PRINTED.iter().any(|b| doc.targets.iter().any(|t| t == b))
}

/// `Backend.figure_ext(cfg)`.
pub(super) fn figure_ext(backend: &BackendAttrs, cfg: &Config) -> String {
    if let Some(ext) = cfg
        .values
        .get("figure_ext")
        .and_then(Value::as_object)
        .and_then(|m| m.get(&backend.name))
        .and_then(Value::as_str)
        && !ext.is_empty()
    {
        return ext.to_string();
    }
    backend.default_figure_ext.clone()
}

/// `TypstBackend.uses_citeproc(ctx)` (inherited by all `RUST_BACKENDS`).
pub(super) fn uses_citeproc(cfg: &Config) -> bool {
    cfg.values.get("typst_citations").and_then(Value::as_str) == Some("csl")
}

/// Build context mirroring `octavo/backends/base.py::Ctx`.
pub(super) struct Ctx<'a> {
    pub(super) cfg: &'a Config,
    pub(super) backend: &'a BackendAttrs,
    pub(super) doc: &'a Document,
    pub(super) doc_name: String,
    pub(super) out_dir: PathBuf,
    pub(super) profile: String,
    pub(super) appendix: bool,
    pub(super) anonymous: bool,
    pub(super) citations: bool,
    pub(super) _offline: bool,
    pub(super) meta: Map<String, Value>,
    pub(super) entries: Arc<bib::Entries>,
    pub(super) sorted_entries: Option<Arc<Vec<String>>>,
    pub(super) values: BTreeMap<String, prep_values::Value>,
    pub(super) csl: Option<PathBuf>,
    pub(super) report: Vec<String>,
    pub(super) shift_headings: i64,
    pub(super) has_sessions: bool,
    pub(super) has_inline_appendix: bool,
    pub(super) counts: Option<Vec<(&'static str, usize)>>,
    pub(super) appendix_apart: bool,
    pub(super) crossrefs: Vec<(String, Item)>,
    pub(super) crossref_local: BTreeSet<String>,
    pub(super) crossref_section: Option<i64>,
    pub(super) crossref_preset: i64,
    pub(super) theorem_blocks: Vec<Block>,
    pub(super) math_macros: Vec<String>,
    pub(super) slide_level: Option<usize>,
    pub(super) fixed_numbers: Map<String, Value>,
    pub(super) speaker_notes: Vec<String>,
}

impl<'a> Ctx<'a> {
    /// `Ctx.standalone`.
    pub(super) fn standalone(&self) -> bool {
        if self.backend.always_standalone {
            return true;
        }
        self.profile != "paper"
    }

    /// `Ctx.is_handout`.
    pub(super) fn is_handout(&self) -> bool {
        self.standalone() && !self.backend.is_slides && self.backend.handout_layout
    }

    /// `Ctx.profile_opt(key)` for boolean profile options (`abstract`, `toc`, `number_sections`).
    pub(super) fn profile_opt(&self, key: &str) -> Result<bool, Refused> {
        let defaults = profile_defaults(&self.profile)?;
        if key == "number_sections" {
            if self.backend.is_slides {
                return Ok(false);
            }
            if let Some(v) = self.cfg.values.get("number_sections")
                && !v.is_null()
            {
                return Ok(py_truthy(v));
            }
            if !self.backend.numbers_itself {
                return Ok(false);
            }
            return Ok(defaults.number_sections);
        }
        if key == "toc"
            && let Some(v) = self.cfg.values.get("toc")
            && !v.is_null()
        {
            return Ok(py_truthy(v));
        }
        if self.doc.derived && self.profile == "handout" {
            if key == "toc" {
                return Ok(self.doc.sessions);
            }
            if key == "abstract" {
                return Ok(!self.doc.sessions);
            }
        }
        match key {
            "toc" => Ok(defaults.toc),
            "abstract" => Ok(defaults.abstract_opt),
            _ => Err(Refused),
        }
    }

    /// `Ctx.keep_classes`.
    pub(super) fn keep_classes(&self) -> BTreeSet<String> {
        keep_for(self.backend, &self.profile, self.anonymous)
    }

    /// `Ctx.lang`.
    pub(super) fn lang(&self) -> &str {
        if let Some(ls) = self
            .meta
            .get("lang_short")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return ls;
        }
        self.cfg
            .values
            .get("lang")
            .and_then(Value::as_str)
            .unwrap_or("ja")
    }

    pub(super) fn say(&mut self, line: String) {
        self.report.push(line);
    }

    /// `Ctx.envs`.
    pub(super) fn envs(&self) -> Result<Vec<(String, Env)>, Refused> {
        let cfg_envs = self.cfg.values.get("theorem_envs").and_then(Value::as_object);
        crossref::theorem_envs(cfg_envs, self.lang()).ok_or(Refused)
    }

    /// `Ctx.numbering_mode()`.
    pub(super) fn numbering_mode(&self) -> String {
        let cn = self
            .cfg
            .values
            .get("crossref_numbering")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let slides_num = self
            .cfg
            .values
            .get("slides_numbering")
            .is_some_and(py_truthy);
        if cn.is_none()
            && self.backend.is_slides
            && !slides_num
            && !fixes_numbers(self.doc, self.backend)
        {
            return "document".to_string();
        }
        config::numbering(cn, &self.profile)
    }

    /// `Ctx.first_section`.
    pub(super) fn first_section(&self) -> i64 {
        if self.profile == "paper" {
            1
        } else {
            self.cfg
                .values
                .get("first_section")
                .and_then(Value::as_i64)
                .unwrap_or(1)
        }
    }

    /// `Ctx.section_start`.
    pub(super) fn section_start(&self) -> i64 {
        self.crossref_preset + self.first_section()
    }

    /// `Ctx.section_before`.
    pub(super) fn section_before(&self) -> Option<i64> {
        if self.crossref_section.is_some() {
            return self.crossref_section;
        }
        if self.crossref_preset != 0 {
            return Some(self.crossref_preset + self.first_section() - 1);
        }
        None
    }
}

pub(super) fn values_cfg(cfg: &Config) -> Result<prep_values::Config, Refused> {
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let value_thousands_sep = cfg
        .values
        .get("value_thousands_sep")
        .is_some_and(py_truthy);
    let value_float_format = cfg
        .values
        .get("value_float_format")
        .and_then(Value::as_str)
        .ok_or(Refused)?
        .to_string();
    Ok(prep_values::Config {
        values_dir: PathBuf::from(values_dir),
        value_thousands_sep,
        value_float_format,
    })
}
