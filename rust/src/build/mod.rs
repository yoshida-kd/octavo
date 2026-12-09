//! Typst build setup in Rust: produces the `octavo prepare` requests (`session` and `preprocess`)
//! that Python's `octavo/build.py::_build_one` and `octavo/prepare.py` make from a project on disk.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::bib;
use crate::config::{self, BackendAttrs, Config, Document, py_resolve};
use crate::prepare::crossref::{self, Env, Item};
use crate::prepare::deck;
use crate::prepare::md;
use crate::prepare::preprocess::{self, content_escape, is_py_ws, py_str, py_strip, py_truthy, typst_string};
use crate::prepare::theorems::{self, Block};
use crate::prepare::values as prep_values;
use crate::prepare::Msg;
use crate::slidecuts;
use crate::values;

pub use crate::config::Refused;

mod mdconvert;
pub(crate) mod templates;

#[cfg(test)]
mod cases;
#[cfg(test)]
mod outputs;

/// Backends that Python sends to `octavo prepare` (`octavo/prepare.py::RUST_BACKENDS`).
pub const RUST_BACKENDS: &[&str] = &[
    "typst",
    "typst-slides",
    "typst-slides-handout",
    "typst-notes",
    "typst-poster",
];

/// Typst backends finished by `octavo deck` (`octavo/prepare.py::DECK_BACKENDS`).
pub(crate) const DECK_BACKENDS: &[&str] = &[
    "typst",
    "typst-slides",
    "typst-slides-handout",
    "typst-notes",
];

/// Refusal of `build_typst`, carrying a human-readable reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRefused(pub &'static str);

/// Result of a Typst build without typesetting (`octavo/build.py::Result`).
#[derive(Debug, Clone)]
pub struct BuildResult {
    pub ok: bool,
    pub outputs: Vec<PathBuf>,
    pub report: Vec<String>,
}

/// Post-build metadata needed by `preview.rs` to typeset and run `_after_typeset`.
#[derive(Debug, Clone)]
pub(crate) struct CompileInfo {
    pub cfg: Config,
    pub doc: Document,
    pub doc_name: String,
    pub backend_name: &'static str,
    pub out_dir: PathBuf,
    pub out_path: PathBuf,
    pub out_name: String,
    pub standalone: bool,
    pub is_handout: bool,
    pub appendix: bool,
    pub appendix_apart: bool,
    pub has_inline_appendix: bool,
    pub lang: String,
    pub meta_title: Option<Value>,
    pub precut: Option<(Vec<String>, Vec<String>)>,
    pub bib_mode: String,
    pub cites: bool,
    pub use_citeproc: bool,
    pub sheet_keys: Vec<String>,
    pub nocite_block: String,
    pub root_arg: String,
    pub root_path: PathBuf,
    pub makes_reference_sheet: bool,
}

/// Result of `build_typst_doc`: the pre-compile `Result` fields plus optional `CompileInfo`.
#[derive(Debug, Clone)]
pub(crate) struct PreparedBuild {
    pub ok: bool,
    pub outputs: Vec<PathBuf>,
    pub report: Vec<String>,
    pub info: Option<CompileInfo>,
}

/// Backends considered printed output when deciding `fixes_numbers` (`octavo/build.py::PRINTED`).
const PRINTED: &[&str] = &["typst", "docx", "latex"];

static POSCITE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\poscite\{([^}]*)\}").unwrap());
static INCLUDE_APPENDIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"#include\s+"appendix\.typ""#).unwrap());
static NOCITE_COLON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^nocite:").unwrap());
static REFS_DIV_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{#refs\}").unwrap());
static HYPERTARGET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\\hypertarget\{[^}]*\}\{%\n(.*?)\}\n").unwrap());
static TYPST_INCLUDE_TBL_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r#"(?<![\w-])#?include "[^"]*?/?([\w.-]+)\.typ""#).unwrap());
static TYPST_INCLUDE_REF_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r#"(?<![\w-])#?include "([^"]+)""#).unwrap());
static TYPST_IMAGE_FIG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"image\("[^"]*?/?([\w.-]+\.\w+)""#).unwrap());
static TYPST_IMAGE_REF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"image\("([^"]+)""#).unwrap());
static SLIDE_LEVEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"slide-level: (\d)").unwrap());
static SLOT_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\}(?!\})").unwrap());
static PLURAL_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\|([^{}|]*)\|([^{}|]*)\}(?!\})").unwrap());

/// Profile defaults (`octavo/backends/base.py::PROFILES`).
#[derive(Debug, Clone, Copy)]
struct ProfileOpts {
    toc: bool,
    number_sections: bool,
    abstract_opt: bool,
}

fn profile_defaults(profile: &str) -> Result<ProfileOpts, Refused> {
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

/// Read a UTF-8 file with Python universal newline translation (`\r\n` / `\r` -> `\n`).
pub(crate) fn read_md(path: &Path) -> Result<String, Refused> {
    let bytes = fs::read(path).map_err(|_| Refused)?;
    let s = String::from_utf8(bytes).map_err(|_| Refused)?;
    if !s.contains('\r') {
        return Ok(s);
    }
    Ok(s.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Sorted list of file names in `dir` (`octavo/prepare.py::_names`).
fn dir_file_names(dir: &Path) -> Vec<String> {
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
fn strip_typst_line_comments(layout: &str) -> String {
    layout
        .split('\n')
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Layout file beside the manuscript (`octavo/build.py::_layout_text`).
fn layout_text(doc: &Document, backend: &BackendAttrs) -> String {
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

/// `TypstBackend.includes_appendix` (shared by all `RUST_BACKENDS`).
fn includes_appendix(layout: &str) -> bool {
    INCLUDE_APPENDIX_RE.is_match(&strip_typst_line_comments(layout))
}

/// `TypstBackend.splits_appendix` (shared by all `RUST_BACKENDS`).
fn splits_appendix(layout: &str) -> bool {
    strip_typst_line_comments(layout).contains("octavo-part")
}

/// `octavo/build.py::appendix_apart`.
pub(crate) fn appendix_apart(cfg: &Config, doc: &Document, backend: &BackendAttrs) -> bool {
    splits_appendix(&layout_text(doc, backend))
        && cfg.values.get("appendix_separate").is_some_and(py_truthy)
}

/// `octavo/build.py::fixes_numbers`.
fn fixes_numbers(doc: &Document, backend: &BackendAttrs) -> bool {
    backend.fixed_numbering && PRINTED.iter().any(|b| doc.targets.iter().any(|t| t == b))
}

/// `Backend.figure_ext(cfg)`.
fn figure_ext(backend: &BackendAttrs, cfg: &Config) -> String {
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
fn uses_citeproc(cfg: &Config) -> bool {
    cfg.values.get("typst_citations").and_then(Value::as_str) == Some("csl")
}

/// Build context mirroring `octavo/backends/base.py::Ctx`.
struct Ctx<'a> {
    cfg: &'a Config,
    backend: &'a BackendAttrs,
    doc: &'a Document,
    doc_name: String,
    out_dir: PathBuf,
    profile: String,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    _offline: bool,
    meta: Map<String, Value>,
    entries: bib::Entries,
    values: BTreeMap<String, prep_values::Value>,
    csl: Option<PathBuf>,
    report: Vec<String>,
    shift_headings: i64,
    has_sessions: bool,
    has_inline_appendix: bool,
    counts: Option<Vec<(&'static str, usize)>>,
    appendix_apart: bool,
    crossrefs: Vec<(String, Item)>,
    crossref_local: BTreeSet<String>,
    crossref_section: Option<i64>,
    crossref_preset: i64,
    theorem_blocks: Vec<Block>,
    math_macros: Vec<String>,
    slide_level: Option<usize>,
    fixed_numbers: Map<String, Value>,
}

impl<'a> Ctx<'a> {
    /// `Ctx.standalone`.
    fn standalone(&self) -> bool {
        if self.backend.always_standalone {
            return true;
        }
        self.profile != "paper"
    }

    /// `Ctx.is_handout`.
    fn is_handout(&self) -> bool {
        self.standalone() && !self.backend.is_slides && self.backend.handout_layout
    }

    /// `Ctx.profile_opt(key)` for boolean profile options (`abstract`, `toc`, `number_sections`).
    fn profile_opt(&self, key: &str) -> Result<bool, Refused> {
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
    fn keep_classes(&self) -> BTreeSet<String> {
        let b = self.backend.name.as_str();
        let mut keep = BTreeSet::new();
        if self.backend.is_slides {
            keep.insert("slides".to_string());
            keep.insert("slide".to_string());
            keep.insert(b.to_string());
            if self.backend.on_screen {
                keep.insert("screen".to_string());
            }
        } else {
            keep.insert("print".to_string());
            keep.insert("doc".to_string());
            keep.insert(b.to_string());
            keep.insert(self.profile.clone());
        }
        if let Some(out) = config::output_of(b) {
            keep.insert(out.to_string());
        }
        if self.anonymous {
            keep.insert("anonymous".to_string());
        }
        keep
    }

    /// `Ctx.lang`.
    fn lang(&self) -> &str {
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

    fn say(&mut self, line: String) {
        self.report.push(line);
    }

    /// `Ctx.envs`.
    fn envs(&self) -> Result<Vec<(String, Env)>, Refused> {
        let cfg_envs = self.cfg.values.get("theorem_envs").and_then(Value::as_object);
        crossref::theorem_envs(cfg_envs, self.lang()).ok_or(Refused)
    }

    /// `Ctx.numbering_mode()`.
    fn numbering_mode(&self) -> String {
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
    fn first_section(&self) -> i64 {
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
    fn section_start(&self) -> i64 {
        self.crossref_preset + self.first_section()
    }

    /// `Ctx.section_before`.
    fn section_before(&self) -> Option<i64> {
        if self.crossref_section.is_some() {
            return self.crossref_section;
        }
        if self.crossref_preset != 0 {
            return Some(self.crossref_preset + self.first_section() - 1);
        }
        None
    }
}

fn values_cfg(cfg: &Config) -> Result<prep_values::Config, Refused> {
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

fn merge_crossrefs(dst: &mut Vec<(String, Item)>, src: Vec<(String, Item)>) {
    for (k, it) in src {
        match dst.iter_mut().find(|(ek, _)| *ek == k) {
            Some(entry) => entry.1 = it,
            None => dst.push((k, it)),
        }
    }
}

/// Port of `octavo/build.py::sibling_crossrefs`.
fn sibling_crossrefs(ctx: &mut Ctx<'_>) -> Result<(), Refused> {
    let val_cfg = values_cfg(ctx.cfg)?;
    let keep_owned = ctx.keep_classes();
    let keep: HashSet<&str> = keep_owned.iter().map(String::as_str).collect();
    let abstract_opt = ctx.profile_opt("abstract")?;

    let prepared = |path: &Path, is_appendix: bool| -> Result<String, Refused> {
        let text = read_md(path)?;
        let (_, mut body) = md::split_front_matter(&text);
        body = md::drop_math_macros(&md::drop_references(&body));
        if abstract_opt && !is_appendix {
            body = md::split_abstract(&body).1;
        }
        if ctx.doc.profile == "paper" && !ctx.doc.derived && !is_appendix {
            body = md::strip_title_block(&body);
        }
        let src_dir = path.parent().unwrap_or_else(|| Path::new(""));
        body = md::rebase_links(&body, src_dir, &ctx.out_dir);
        let (body, _) = prep_values::substitute(&body, &ctx.values, &val_cfg, None);
        Ok(md::filter_divs(
            &body,
            &keep,
            ctx.backend.keeps_notes,
            None,
            None,
            None,
        ))
    };

    let mode = ctx.numbering_mode();
    let envs = ctx.envs()?;
    let first = ctx.first_section();

    if let Some(ref part) = ctx.doc.part
        && !ctx.appendix
    {
        let whole = read_md(&ctx.doc.src)?;
        let (before, own) = md::session_start_sections(&whole, part);
        if own {
            ctx.crossref_preset = before as i64;
        } else if before > 0 {
            ctx.crossref_section = Some(before as i64 + first - 1);
        }
        let text = prepared(&ctx.doc.src, false)?;
        ctx.crossrefs =
            crossref::number(&text, &mode, false, None, None, first, Some(&envs)).labels_ordered();
        ctx.theorem_blocks = theorems::collect(&[(text, false)], &envs, &mode, first);
        return Ok(());
    }

    let main_src = if ctx.appendix {
        ctx.doc.appendix.as_deref().ok_or(Refused)?
    } else {
        ctx.doc.src.as_path()
    };
    let mut sources = vec![(prepared(main_src, ctx.appendix)?, ctx.appendix)];
    let other = if ctx.appendix {
        Some(ctx.doc.src.as_path())
    } else {
        ctx.doc.appendix.as_deref()
    };
    if ctx.doc.profile == "paper"
        && let Some(other_path) = other
        && other_path.is_file()
    {
        let text = prepared(other_path, !ctx.appendix)?;
        sources.push((text.clone(), !ctx.appendix));
        sources.sort_by_key(|(_, is_apx)| *is_apx);
        let items = crossref::number(&text, &mode, !ctx.appendix, None, None, 1, Some(&envs))
            .labels_ordered();
        let layout = layout_text(ctx.doc, ctx.backend);
        if includes_appendix(&layout) && !appendix_apart(ctx.cfg, ctx.doc, ctx.backend) {
            for (k, _) in &items {
                ctx.crossref_local.insert(k.clone());
            }
        }
        ctx.crossrefs = items;
    }
    ctx.theorem_blocks = theorems::collect(&sources, &envs, &mode, first);
    Ok(())
}

/// Port of `octavo/build.py::handout_numbers`.
fn handout_numbers(ctx: &Ctx<'_>, envs: &[(String, Env)]) -> Result<Vec<(String, Item)>, Refused> {
    let whole = read_md(&ctx.doc.src)?;
    let (_, body) = md::split_front_matter(&whole);
    let body = md::drop_math_macros(&md::drop_references(&body));
    let body = crossref::autolabel(&body, Some(envs));
    let mut keep: HashSet<&str> = ["print", "doc", "typst", "pdf", ctx.doc.profile.as_str()].into();
    if ctx.anonymous {
        keep.insert("anonymous");
    }
    let body = md::filter_divs(&body, &keep, false, None, None, None);
    let cn = ctx
        .cfg
        .values
        .get("crossref_numbering")
        .and_then(Value::as_str);
    let mode = config::numbering(cn, &ctx.doc.profile);
    Ok(
        crossref::number(&body, &mode, false, None, None, ctx.first_section(), Some(envs))
            .labels_ordered(),
    )
}

/// Build the `octavo prepare` request JSON (`octavo/prepare.py::request`).
fn build_request(ctx: &Ctx<'_>, raw: &str, today: &str) -> Result<Value, Refused> {
    let cfg = ctx.cfg;
    let doc = ctx.doc;
    let backend = ctx.backend;

    let (front, _) = md::split_front_matter(raw);
    let mut meta = cfg
        .values
        .get("meta")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (k, v) in &doc.meta {
        meta.insert(k.clone(), v.clone());
    }
    for (k, v) in front {
        meta.insert(k, v);
    }
    let cfg_lang = cfg
        .values
        .get("lang")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let lang = match meta.get("lang").filter(|v| py_truthy(v)) {
        Some(v) => py_str(v).chars().take(2).collect::<String>(),
        None => cfg_lang.to_string(),
    };

    let cfg_envs = cfg.values.get("theorem_envs").and_then(Value::as_object);
    let envs = crossref::theorem_envs(cfg_envs, &lang).ok_or(Refused)?;

    let poscite_lang = cfg
        .values
        .get("poscite_lang")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&lang);
    let mut poscite = Map::new();
    for cap in POSCITE_RE.captures_iter(raw) {
        let key = cap.get(1).unwrap().as_str();
        if poscite.contains_key(key) {
            continue;
        }
        let val = match ctx.entries.get(key).and_then(Value::as_object) {
            Some(entry) => Value::String(bib::possessive(entry, poscite_lang)),
            None => Value::Null,
        };
        poscite.insert(key.to_string(), val);
    }

    let select = match &backend.select_mark {
        Some((key, mark, keep_also))
            if cfg.values.get(key).and_then(Value::as_str) == Some("marked") =>
        {
            json!({
                "mark": mark,
                "keep_also": keep_also,
                "key": key,
            })
        }
        _ => Value::Null,
    };

    let figure_dir_raw = cfg
        .values
        .get("figure_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let figure_dir_path = Path::new(figure_dir_raw);
    let figure_dir_resolved = py_resolve(figure_dir_path)?;
    let table_dir_raw = cfg
        .values
        .get("table_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let table_dir_path = Path::new(table_dir_raw);
    let table_src_dir = cfg
        .values
        .get("table_src_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let out_dir_resolved = py_resolve(&ctx.out_dir)?;

    let notes_wrap = backend
        .notes_wrap
        .as_ref()
        .map(|(a, b)| json!([a, b]))
        .unwrap_or(Value::Null);

    let cfg_meta = cfg
        .values
        .get("meta")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let anonymous_drop_meta = cfg
        .values
        .get("anonymous_drop_meta")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut values_map = Map::new();
    for (k, v) in &ctx.values {
        values_map.insert(k.clone(), serde_json::to_value(v).map_err(|_| Refused)?);
    }

    let mut crossrefs_map = Map::new();
    for (k, it) in &ctx.crossrefs {
        crossrefs_map.insert(k.clone(), serde_json::to_value(it).map_err(|_| Refused)?);
    }

    let envs_json: Vec<Value> = envs
        .iter()
        .map(|(k, e)| json!([k, e]))
        .collect();

    let theorem_blocks_json: Vec<Value> = ctx
        .theorem_blocks
        .iter()
        .map(|b| serde_json::to_value(b).map_err(|_| Refused))
        .collect::<Result<_, _>>()?;

    let keep_classes: Vec<String> = ctx.keep_classes().into_iter().collect();
    let crossref_local: Vec<String> = ctx.crossref_local.iter().cloned().collect();

    Ok(json!({
        "raw": raw,
        "today": today,
        "backend": {
            "name": backend.name,
            "is_slides": backend.is_slides,
            "keeps_notes": backend.keeps_notes,
            "notes_wrap": notes_wrap,
            "notes_mark": backend.notes_mark,
            "tidy_headings": backend.tidy_headings,
            "wants_abstract_file": backend.wants_abstract_file,
            "select": select,
            "figure_box": backend.figure_box,
            "figure_ext": figure_ext(backend, cfg),
            "table_ext": backend.table_ext,
            "uses_citeproc": uses_citeproc(cfg),
        },
        "doc": {
            "profile": doc.profile,
            "derived": doc.derived,
            "part": doc.part,
        },
        "cfg": {
            "meta": cfg_meta,
            "lang": cfg_lang,
            "date_format": cfg.values.get("date_format").cloned().unwrap_or(Value::Null),
            "slide_deeper_headings": cfg.values.get("slide_deeper_headings").cloned().unwrap_or(Value::Null),
            "slides_numbering": cfg.values.get("slides_numbering").is_some_and(py_truthy),
            "appendix_after_references": cfg.values.get("appendix_after_references").is_some_and(py_truthy),
            "typst_citations": cfg.values.get("typst_citations").cloned().unwrap_or(Value::Null),
            "reference_section_title": cfg.values.get("reference_section_title").cloned().unwrap_or(Value::Null),
            "anonymous_drop_meta": anonymous_drop_meta,
            "values_dir": values_dir,
            "value_thousands_sep": cfg.values.get("value_thousands_sep").is_some_and(py_truthy),
            "value_float_format": cfg.values.get("value_float_format").cloned().unwrap_or(Value::Null),
            "figure_width": cfg.values.get("figure_width").cloned().unwrap_or(Value::Null),
            "root": cfg.root.to_string_lossy().into_owned(),
            "figure_dir": figure_dir_resolved.to_string_lossy().into_owned(),
            "table_dir": table_dir_raw,
            "figure_files": dir_file_names(figure_dir_path),
            "table_files": dir_file_names(table_dir_path),
            "table_src_dir": table_src_dir,
        },
        "ctx": {
            "doc_meta": doc.meta,
            "out_dir": ctx.out_dir.to_string_lossy().into_owned(),
            "out_dir_resolved": out_dir_resolved.to_string_lossy().into_owned(),
            "profile": ctx.profile,
            "appendix": ctx.appendix,
            "anonymous": ctx.anonymous,
            "citations": ctx.citations,
            "values": values_map,
            "keep_classes": keep_classes,
            "abstract": ctx.profile_opt("abstract")?,
            "standalone": ctx.standalone(),
            "is_handout": ctx.is_handout(),
            "numbering_mode": ctx.numbering_mode(),
            "first_section": ctx.first_section(),
            "section_start": ctx.section_start(),
            "section_before": ctx.section_before(),
            "crossref_section": ctx.crossref_section,
            "crossrefs": crossrefs_map,
            "crossref_local": crossref_local,
            "slide_level": ctx.slide_level,
            "math_macros": ctx.math_macros,
            "envs": envs_json,
            "theorem_blocks": theorem_blocks_json,
            "poscite": poscite,
        },
    }))
}

/// Build the `stage: "session"` request JSON (`octavo/prepare.py::session_request`).
fn build_session_request(ctx: &Ctx<'_>, whole: &str, today: &str) -> Result<Value, Refused> {
    let mut req = build_request(ctx, whole, today)?;
    let cfg = ctx.cfg;
    let doc = ctx.doc;
    let backend = ctx.backend;

    let cn = cfg
        .values
        .get("crossref_numbering")
        .and_then(Value::as_str);
    let cfg_slide_level = match cfg.values.get("slide_level") {
        Some(v) if py_truthy(v) => v.clone(),
        _ => Value::Null,
    };
    let src_dir = doc
        .src
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let src_name = doc
        .src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let paper_appendix = doc.part.is_none()
        && doc.profile == "paper"
        && doc.appendix.as_deref().is_some_and(Path::is_file);

    let obj = req.as_object_mut().ok_or(Refused)?;
    obj.insert("stage".to_string(), Value::String("session".to_string()));
    obj.insert(
        "session".to_string(),
        json!({
            "part": doc.part,
            "fixes_numbers": fixes_numbers(doc, backend),
            "handout_numbering": config::numbering(cn, &doc.profile),
            "cfg_slide_level": cfg_slide_level,
            "src_dir": src_dir,
            "src_name": src_name,
            "paper_appendix": paper_appendix,
        }),
    );
    Ok(req)
}

/// Apply the in-process `session` stage answer to `ctx`, returning `raw`
/// (`octavo/prepare.py::rust_session`).
fn apply_session_answer(ctx: &mut Ctx<'_>, ans: &Value) -> Result<String, Refused> {
    let c = &ans["ctx"];
    ctx.slide_level = c["slide_level"].as_u64().map(|n| n as usize);
    ctx.crossref_preset = c["crossref_preset"].as_i64().unwrap_or(0);
    ctx.crossref_section = c["crossref_section"].as_i64();

    let mut crossrefs = Vec::new();
    if let Some(map) = c["crossrefs"].as_object() {
        for (k, v) in map {
            let item: Item = serde_json::from_value(v.clone()).map_err(|_| Refused)?;
            crossrefs.push((k.clone(), item));
        }
    }
    ctx.crossrefs = crossrefs;

    let mut blocks = Vec::new();
    if let Some(arr) = c["theorem_blocks"].as_array() {
        for v in arr {
            let b: Block = serde_json::from_value(v.clone()).map_err(|_| Refused)?;
            blocks.push(b);
        }
    }
    ctx.theorem_blocks = blocks;

    ctx.fixed_numbers = c["fixed_numbers"]
        .as_object()
        .cloned()
        .unwrap_or_default();

    ans["raw"].as_str().map(str::to_string).ok_or(Refused)
}

/// Produce the `octavo prepare` requests (`"session"` and/or `"preprocess"`) that Python's
/// `octavo/build.py::_build_one` sends for a Typst build.
#[allow(clippy::too_many_arguments)]
pub fn requests(
    config_path: &Path,
    doc_name: &str,
    target: &str,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    offline: bool,
    today: &str,
) -> Result<Vec<(String, Value)>, Refused> {
    let backend_name = config::backend_of(target).ok_or(Refused)?;
    if !RUST_BACKENDS.contains(&backend_name) {
        return Err(Refused);
    }
    let backend = config::backend_attrs(backend_name).ok_or(Refused)?;

    let base_cfg = config::load(Some(config_path))?;
    let doc = base_cfg.document(doc_name)?;

    let src = if appendix {
        doc.appendix.as_deref().ok_or(Refused)?
    } else {
        doc.src.as_path()
    };
    if !src.is_file() {
        return Err(Refused);
    }

    let cfg = base_cfg.for_document(&doc)?;
    let out_dir = cfg.out_dir(backend_name, Some(&doc))?;

    let bib_path = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let entries = match bib_path {
        Some(ref p) => bib::parse(p),
        None => bib::Entries::new(),
    };
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let (loaded_values, _) = values::load(Path::new(values_dir));

    let mut raw = read_md(src)?;

    // Math macros are shared between body and appendix (collected before session splitting).
    let mut macro_texts = Vec::new();
    if doc.src.exists() {
        macro_texts.push(read_md(&doc.src)?);
    }
    if let Some(ref apx) = doc.appendix
        && apx.exists()
    {
        macro_texts.push(read_md(apx)?);
    }
    let macro_refs: Vec<&str> = macro_texts.iter().map(String::as_str).collect();
    let math_macros = md::math_macros(&macro_refs);

    let mut ctx = Ctx {
        cfg: &cfg,
        backend,
        doc: &doc,
        doc_name: if appendix {
            format!("{}-appendix", doc.name)
        } else {
            doc.name.clone()
        },
        out_dir,
        profile: doc.profile.clone(),
        appendix,
        anonymous,
        citations,
        _offline: offline,
        meta: Map::new(),
        entries,
        values: loaded_values,
        csl: None,
        report: Vec::new(),
        shift_headings: -1,
        has_sessions: false,
        has_inline_appendix: false,
        counts: None,
        appendix_apart: false,
        crossrefs: Vec::new(),
        crossref_local: BTreeSet::new(),
        crossref_section: None,
        crossref_preset: 0,
        theorem_blocks: Vec::new(),
        math_macros,
        slide_level: None,
        fixed_numbers: Map::new(),
    };

    let mut out: Vec<(String, Value)> = Vec::new();
    let mut session_applied = false;

    if !appendix && backend.is_slides {
        let session_req = build_session_request(&ctx, &raw, today)?;
        let ans = preprocess::session(&session_req);
        out.push(("session".to_string(), session_req));
        if ans.get("refused") != Some(&Value::Bool(true)) {
            if ans.get("ok") == Some(&Value::Bool(false)) {
                return Ok(out);
            }
            raw = apply_session_answer(&mut ctx, &ans)?;
            session_applied = true;
        }
    }

    if !session_applied {
        sibling_crossrefs(&mut ctx)?;
        if fixes_numbers(&doc, backend) && !appendix {
            let envs = ctx.envs()?;
            raw = crossref::autolabel(&raw, Some(&envs));
            let handout = handout_numbers(&ctx, &envs)?;
            ctx.fixed_numbers = handout
                .iter()
                .map(|(lab, it)| (lab.clone(), Value::String(it.number.clone())))
                .collect();
            merge_crossrefs(&mut ctx.crossrefs, handout);
        }
        let cfg_slide_level = cfg
            .values
            .get("slide_level")
            .and_then(Value::as_u64)
            .filter(|&n| n != 0)
            .map(|n| n as usize);
        if let Some(level) = cfg_slide_level
            && backend.is_slides
        {
            ctx.slide_level = Some(level);
        }
        if let Some(ref part) = doc.part
            && !appendix
        {
            ctx.slide_level = Some(cfg_slide_level.unwrap_or_else(|| {
                let (masked, _) = prep_values::mask_code(&raw);
                md::lecture_slide_level(&masked)
            }));
            let Some(cut) = md::section_part(&raw, part) else {
                return Ok(out);
            };
            raw = cut;
        }
        let src_dir = src.parent().unwrap_or_else(|| Path::new(""));
        raw = md::rebase_links(&raw, src_dir, &ctx.out_dir);
    }

    let prep_req = build_request(&ctx, &raw, today)?;
    out.push(("preprocess".to_string(), prep_req));
    Ok(out)
}

// ---------------------------------------------------------------- English report formatting

fn fancy_sub(
    re: &FancyRegex,
    text: &str,
    mut f: impl FnMut(&fancy_regex::Captures<'_>) -> String,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in re.captures_iter(text) {
        let caps = caps.expect("regex match");
        let m = caps.get(0).unwrap();
        out.push_str(&text[last..m.start()]);
        out.push_str(&f(&caps));
        last = m.end();
    }
    out.push_str(&text[last..]);
    out
}

fn count_val(v: &Value) -> Option<i64> {
    if let Some(i) = v.as_i64() {
        return Some(i);
    }
    if let Some(b) = v.as_bool() {
        return Some(i64::from(b));
    }
    py_str(v).replace(',', "").parse::<i64>().ok()
}

/// Render a structured report entry (`{tag, text, slots}`) in English, matching `i18n.t()` under `OCTAVO_LANG=en`.
fn render_msg_value(m: &Value) -> String {
    let head = match m
        .get("tag")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(tag) => format!("[{tag}] "),
        None => String::new(),
    };
    let text = m["text"].as_str().unwrap_or("");
    let slots = m.get("slots").and_then(Value::as_object);
    let Some(kw) = slots.filter(|s| !s.is_empty()) else {
        return format!("{head}{text}");
    };
    let out = fancy_sub(&PLURAL_RE, text, |c| {
        let name = &c[1];
        let Some(val) = kw.get(name) else {
            return c[0].to_string();
        };
        let form = if count_val(val) == Some(1) {
            &c[2]
        } else {
            &c[3]
        };
        form.replace('#', &py_str(val))
    });
    let out = fancy_sub(&SLOT_RE, &out, |c| {
        let name = &c[1];
        match kw.get(name) {
            Some(val) => py_str(val),
            None => c[0].to_string(),
        }
    });
    format!("{head}{out}")
}

fn render_msg(m: &Msg) -> String {
    render_msg_value(&serde_json::to_value(m).unwrap_or(Value::Null))
}

fn render_msg_array(arr: &Value) -> Vec<String> {
    arr.as_array()
        .map(|a| a.iter().map(render_msg_value).collect())
        .unwrap_or_default()
}

fn comma_usize(n: usize) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn py_display_val(v: &Value) -> String {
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
                    Value::String(s) => {
                        format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
                    }
                    other => py_display_val(other),
                })
                .collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(_) => v.to_string(),
    }
}

// ---------------------------------------------------------------- filesystem & path helpers

/// Write `text` atomically only when its content differs (`octavo/build.py::put_text`).
fn put_text(path: &Path, text: &str) -> std::io::Result<bool> {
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
fn common_path(paths: &[PathBuf]) -> PathBuf {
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

fn out_name(backend: &BackendAttrs, ctx: &Ctx<'_>) -> String {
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

// ---------------------------------------------------------------- layout, CSL, checks, paper

fn sync_layout(cfg: &Config, doc: &Document, ctx: &mut Ctx<'_>) -> std::io::Result<()> {
    let name = ctx.backend.main_name.as_str();
    if ctx.standalone() || name.is_empty() {
        return Ok(());
    }
    let parent = doc.src.parent().unwrap_or_else(|| Path::new(""));
    let mut src = parent.join(name);
    if doc.translation_of.is_some()
        && let Some(ref lang) = doc.lang
        && !lang.is_empty()
    {
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let own = match src.extension().and_then(|e| e.to_str()) {
            Some(ext) => src.with_file_name(format!("{stem}.{lang}.{ext}")),
            None => src.with_file_name(format!("{stem}.{lang}")),
        };
        if own.is_file() {
            src = own;
        }
    }
    let dest = ctx.out_dir.join(name);
    if !src.is_file() {
        let cmd = format!(
            "octavo new paper {}{}",
            doc.name,
            if name.ends_with(".tex") { " --tex" } else { "" }
        );
        ctx.say(format!(
            "[layout] no {} beside the manuscript — add it with: {cmd}",
            cfg.rel(&src)
        ));
        return Ok(());
    }
    let bytes = fs::read(&src)?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let text = if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text
    };
    put_text(&dest, &text)?;
    ctx.say(format!("[layout] {}", cfg.rel(&src)));
    Ok(())
}

fn slide_bib_mode(cfg: &Config, doc: &Document) -> String {
    if let Some(sb) = cfg.values.get("slides_bibliography")
        && let Some(m) = config::slide_bib(sb)
    {
        return m;
    }
    let talk = doc.profile == "slides" || (doc.derived && !doc.sessions);
    if talk {
        "off".to_string()
    } else {
        "slide".to_string()
    }
}

fn citation_filter(cfg: &Config) -> Result<Option<PathBuf>, BuildRefused> {
    let by_lang = cfg
        .values
        .get("citations_by_language")
        .is_some_and(py_truthy);
    let locale = cfg
        .values
        .get("csl_locale")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !by_lang || !locale.starts_with("ja") {
        return Ok(None);
    }
    let path = templates::find_template("citations/japanese.lua", Some(&cfg.root))
        .ok_or(BuildRefused("missing citations/japanese.lua template"))?;
    Ok(Some(path))
}

fn citation_cache(
    root: &Path,
    out_path: &Path,
    lua_filter: Option<&Path>,
) -> Result<mdconvert::CiteCache, BuildRefused> {
    let around = templates::find_template("citations/citecache.lua", Some(root))
        .ok_or(BuildRefused("missing citations/citecache.lua template"))?;
    let plain = templates::find_template("citations/citeproc.lua", Some(root))
        .ok_or(BuildRefused("missing citations/citeproc.lua template"))?;
    let mut h = mdconvert::Sha1::new();
    h.update(crate::VERSION.as_bytes());
    let around_bytes =
        fs::read(&around).map_err(|_| BuildRefused("unreadable citecache.lua"))?;
    h.update(&around_bytes);
    let inner = lua_filter.unwrap_or(&plain);
    let inner_bytes = fs::read(inner).map_err(|_| BuildRefused("unreadable cite filter"))?;
    h.update(&inner_bytes);
    let stem = out_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cache_path = out_path.with_file_name(format!(".{stem}.octavo-cites.json"));
    let resolved = py_resolve(&cache_path).map_err(|_| BuildRefused("resolve cite cache path"))?;
    Ok(mdconvert::CiteCache {
        path: resolved,
        around,
        plain,
        salt: h.hexdigest(),
    })
}

fn typst_numbers_sections(ctx: &Ctx<'_>) -> Result<bool, Refused> {
    if let Some(v) = ctx.cfg.values.get("number_sections")
        && !v.is_null()
    {
        return Ok(py_truthy(v));
    }
    Ok(profile_defaults(&ctx.profile)?.number_sections)
}

const FONT_SERIF: (&str, &[&str]) = (
    "Libertinus Serif",
    &[
        "BIZ UDMincho",
        "Noto Serif CJK JP",
        "Hiragino Mincho ProN",
        "Yu Mincho",
        "Yu Gothic",
    ],
);
const FONT_SANS: (&str, &[&str]) = (
    "Inter",
    &[
        "BIZ UDGothic",
        "Noto Sans CJK JP",
        "Hiragino Kaku Gothic ProN",
        "Yu Gothic",
    ],
);

pub(crate) fn font_expr(lang: &str, kind: &str) -> String {
    let (latin, cjk) = if kind == "serif" { FONT_SERIF } else { FONT_SANS };
    let first = if lang == "ja" {
        format!("(name: \"{latin}\", covers: \"latin-in-cjk\")")
    } else {
        format!("\"{latin}\"")
    };
    let tail: String = cjk.iter().map(|n| format!("\"{n}\", ")).collect();
    format!("({first}, {tail})")
}

/// Build the `octavo deck` request JSON (`octavo/prepare.py::deck_request`).
fn build_deck_request(ctx: &Ctx<'_>, text: &str) -> Result<Value, BuildRefused> {
    let cfg = ctx.cfg;
    let backend = ctx.backend;
    let layout = if backend.is_slides {
        let rel = if backend.name == "typst-notes" {
            "slides/typst-notes.typ"
        } else {
            "slides/typst-slides.typ"
        };
        Value::String(
            templates::read_template(rel, Some(&cfg.root))
                .map_err(|_| BuildRefused("missing slide layout template"))?,
        )
    } else if ctx.is_handout() {
        Value::String(
            templates::read_template("handout/handout.typ", Some(&cfg.root))
                .map_err(|_| BuildRefused("missing handout layout template"))?,
        )
    } else {
        Value::Null
    };
    let crossref_tpl = templates::read_template("typst/crossref.typ", Some(&cfg.root))
        .map_err(|_| BuildRefused("missing typst/crossref.typ template"))?;

    let opt_str = |k: &str| -> Value {
        match cfg.values.get(k) {
            Some(v) if py_truthy(v) => Value::String(py_str(v)),
            _ => Value::Null,
        }
    };
    let opt_raw = |k: &str| -> Value {
        match cfg.values.get(k) {
            Some(v) if py_truthy(v) => v.clone(),
            _ => Value::Null,
        }
    };

    let mut meta = Map::new();
    for k in ["title", "subtitle", "author", "institute", "date"] {
        if let Some(v) = ctx.meta.get(k) {
            meta.insert(k.to_string(), v.clone());
        }
    }
    let mut entries: Vec<String> = ctx.entries.keys().cloned().collect();
    entries.sort();

    let envs = ctx
        .envs()
        .map_err(|_| BuildRefused("invalid theorem_envs"))?;
    let mut kinds: Vec<String> = envs
        .iter()
        .filter_map(|(_, e)| e.counter.clone())
        .filter(|c| !c.is_empty())
        .collect();
    kinds.sort();
    kinds.dedup();

    let mut fixed_sorted = Map::new();
    let mut fkeys: Vec<&String> = ctx.fixed_numbers.keys().collect();
    fkeys.sort();
    for k in fkeys {
        fixed_sorted.insert(k.clone(), ctx.fixed_numbers[k].clone());
    }

    let numbers_sections = typst_numbers_sections(ctx)
        .map_err(|_| BuildRefused("invalid profile for numbers_sections"))?;
    let toc = ctx
        .profile_opt("toc")
        .map_err(|_| BuildRefused("invalid profile for toc"))?;

    Ok(json!({
        "text": text,
        "backend": {
            "name": backend.name,
            "is_slides": backend.is_slides,
            "native_citations": !uses_citeproc(cfg),
        },
        "cfg": {
            "anonymous_drop_meta": cfg.values.get("anonymous_drop_meta").and_then(Value::as_array).cloned().unwrap_or_default(),
            "slides_numbering": opt_str("slides_numbering"),
            "slides_accent": opt_str("slides_accent"),
            "slides_aspect": cfg.values.get("slides_aspect").map(py_str).unwrap_or_default(),
            "slides_section_slides": cfg.values.get("slides_section_slides").is_some_and(py_truthy),
            "slides_running_header": cfg.values.get("slides_running_header").is_some_and(py_truthy),
            "slides_font": opt_raw("slides_font"),
            "font": opt_raw("font"),
            "fontsize": cfg.values.get("fontsize").map(py_str).unwrap_or_default(),
            "toc_depth": cfg.values.get("toc_depth").and_then(Value::as_i64).unwrap_or(2),
            "pagebreak": opt_raw("pagebreak"),
        },
        "ctx": {
            "lang": ctx.lang(),
            "meta": meta,
            "anonymous": ctx.anonymous,
            "is_handout": ctx.is_handout(),
            "standalone": ctx.standalone(),
            "has_sessions": ctx.has_sessions,
            "toc": toc,
            "numbers_sections": numbers_sections,
            "math_macros": ctx.math_macros,
            "entries": entries,
            "slide_level": ctx.slide_level,
            "shift_headings": ctx.shift_headings,
            "crossref_section": ctx.crossref_section,
            "crossref_preset": ctx.crossref_preset,
            "numbering_mode": ctx.numbering_mode(),
            "first_section": ctx.first_section(),
            "theorem_kinds": kinds,
            "fixed_numbers": fixed_sorted,
        },
        "fonts": {
            "sans": [FONT_SANS.0, FONT_SANS.1],
        },
        "templates": {
            "layout": layout,
            "crossref": crossref_tpl,
        },
    }))
}

/// Apply `preprocess` answer to `ctx`, returning `(body, abstract)`.
fn apply_preprocess_answer(
    ctx: &mut Ctx<'_>,
    ans: &Value,
) -> Result<(String, String), BuildRefused> {
    let c = &ans["ctx"];
    ctx.meta = c["meta"].as_object().cloned().unwrap_or_default();
    ctx.has_sessions = c["has_sessions"].as_bool().unwrap_or(false);
    let mut crossrefs = Vec::new();
    if let Some(map) = c["crossrefs"].as_object() {
        for (k, v) in map {
            let item: Item =
                serde_json::from_value(v.clone()).map_err(|_| BuildRefused("bad crossref item"))?;
            crossrefs.push((k.clone(), item));
        }
    }
    ctx.crossrefs = crossrefs;
    ctx.crossref_local = c["crossref_local"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    ctx.shift_headings = c["shift_headings"].as_i64().unwrap_or(-1);
    ctx.has_inline_appendix = c["has_inline_appendix"].as_bool().unwrap_or(false);
    for line in render_msg_array(&ans["report"]) {
        ctx.say(line);
    }
    let body = ans["body"]
        .as_str()
        .map(str::to_string)
        .ok_or(BuildRefused("missing preprocess body"))?;
    let abs = ans["abstract"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_default();
    Ok((body, abs))
}

// ---------------------------------------------------------------- post-write checks

const FIG_EXT_TRY: &[&str] = &[".pdf", ".png", ".jpg", ".jpeg", ".svg", ".eps"];

fn ref_resolves(out_dir: &Path, r: &str) -> bool {
    if r.starts_with('/') || r.starts_with("data:") || r.contains("://") {
        return true;
    }
    let p = out_dir.join(r);
    if p.extension().is_some() {
        return p.exists();
    }
    FIG_EXT_TRY
        .iter()
        .any(|ext| p.with_extension(&ext[1..]).exists())
}

fn asset_mark(p: &Path) -> &'static str {
    if p.exists() {
        "  OK   "
    } else {
        "  MISSING   "
    }
}

fn check_assets(ctx: &mut Ctx<'_>, tables: Vec<String>, figures: Vec<String>, refs: Vec<String>) {
    let table_dir = PathBuf::from(
        ctx.cfg
            .values
            .get("table_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let figure_dir = PathBuf::from(
        ctx.cfg
            .values
            .get("figure_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let fig_ext = figure_ext(ctx.backend, ctx.cfg);
    let table_ext = ctx.backend.table_ext.as_str();

    let mut miss = 0usize;

    let uniq_tables: BTreeSet<String> = tables.into_iter().collect();
    for name in uniq_tables {
        let p = table_dir.join(format!("{name}{table_ext}"));
        if !p.exists() {
            miss += 1;
        }
        let parent = p
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let fname = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ctx.say(format!("{}{parent}/{fname}", asset_mark(&p)));
    }

    let uniq_figures: BTreeSet<String> = figures.into_iter().collect();
    for f in uniq_figures {
        let stem = Path::new(&f)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let p = figure_dir.join(format!("{stem}{fig_ext}"));
        if !p.exists()
            && refs.iter().any(|r| {
                Path::new(r).file_name() == Path::new(&f).file_name()
                    && ref_resolves(&ctx.out_dir, r)
            })
        {
            continue;
        }
        if !p.exists() {
            miss += 1;
        }
        let parent = p
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let fname = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ctx.say(format!("{}{parent}/{fname}", asset_mark(&p)));
    }

    if miss > 0 {
        ctx.say(format!(
            "[assets] {miss} missing — typesetting will fail as it is"
        ));
    }

    let broken: BTreeSet<String> = refs
        .into_iter()
        .filter(|r| !ref_resolves(&ctx.out_dir, r))
        .collect();
    let dir_name = ctx
        .out_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    for r in &broken {
        ctx.say(format!(
            "  unresolved {r} — not reachable from the output ({dir_name}/)"
        ));
    }
    if !broken.is_empty() {
        let verb = if broken.len() == 1 {
            "reference points"
        } else {
            "references point"
        };
        ctx.say(format!(
            "[assets] {} {verb} nowhere — typesetting will fail as it is",
            broken.len()
        ));
    }
}

fn uncommented(text: &str, suffix: &str) -> String {
    let mark = if suffix == ".tex" { "%" } else { "//" };
    text.split('\n')
        .filter(|l| !l.trim_start_matches(is_py_ws).starts_with(mark))
        .collect::<Vec<_>>()
        .join("\n")
}

fn check_cjk(
    typ: &str,
    ctx: &mut Ctx<'_>,
    table_suffix: &str,
    hint: &str,
    template_rels: &[&str],
) -> Result<(), BuildRefused> {
    let mut text = typ.to_string();
    for &rel in template_rels {
        let tpl = templates::read_template(rel, Some(&ctx.cfg.root))
            .map_err(|_| BuildRefused("missing template for check_cjk"))?;
        let trimmed = tpl.trim_end_matches(is_py_ws);
        text = text.replace(trimmed, "");
    }
    let hits = md::cjk_lines(&uncommented(&text, table_suffix));

    let tdir = PathBuf::from(
        ctx.cfg
            .values
            .get("table_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let mut tbls = Vec::new();
    if tdir.is_dir()
        && let Ok(entries) = fs::read_dir(&tdir)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && let Some(name) = p.file_name().and_then(|n| n.to_str())
                && name.ends_with(table_suffix)
                && let Ok(bytes) = fs::read(&p)
            {
                let content = String::from_utf8_lossy(&bytes);
                let norm = if content.contains('\r') {
                    content.replace("\r\n", "\n").replace('\r', "\n")
                } else {
                    content.into_owned()
                };
                if md::has_cjk(&uncommented(&norm, table_suffix)) {
                    tbls.push(name.to_string());
                }
            }
        }
    }
    tbls.sort();

    if !hits.is_empty() || !tbls.is_empty() {
        let lword = if hits.len() == 1 { "line" } else { "lines" };
        let fword = if tbls.len() == 1 { "file" } else { "files" };
        ctx.say(format!(
            "[CJK] {} {lword} of text / {} table {fword} — {hint}",
            hits.len(),
            tbls.len()
        ));
    }
    Ok(())
}

fn backend_check(typ: &str, ctx: &mut Ctx<'_>) -> Result<(), BuildRefused> {
    match ctx.backend.name.as_str() {
        "typst" => {
            let tables: Vec<String> = TYPST_INCLUDE_TBL_RE
                .captures_iter(typ)
                .filter_map(Result::ok)
                .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
                .collect();
            let figures: Vec<String> = TYPST_IMAGE_FIG_RE
                .captures_iter(typ)
                .map(|c| c[1].to_string())
                .collect();
            let mut refs: Vec<String> = TYPST_IMAGE_REF_RE
                .captures_iter(typ)
                .map(|c| c[1].to_string())
                .collect();
            refs.extend(
                TYPST_INCLUDE_REF_RE
                    .captures_iter(typ)
                    .filter_map(Result::ok)
                    .filter_map(|c| c.get(1).map(|m| m.as_str().to_string())),
            );
            check_assets(ctx, tables, figures, refs);
            let mut tpls: Vec<&str> = Vec::new();
            if ctx.standalone() {
                tpls.push("typst/crossref.typ");
                if ctx.is_handout() {
                    tpls.push("handout/handout.typ");
                }
            }
            check_cjk(
                typ,
                ctx,
                ".typ",
                "main.typ must set a CJK font (check it is installed with: typst fonts)",
                &tpls,
            )?;
        }
        "typst-slides" | "typst-slides-handout" => {
            let figures: Vec<String> = TYPST_IMAGE_FIG_RE
                .captures_iter(typ)
                .map(|c| c[1].to_string())
                .collect();
            let refs: Vec<String> = TYPST_IMAGE_REF_RE
                .captures_iter(typ)
                .map(|c| c[1].to_string())
                .collect();
            check_assets(ctx, Vec::new(), figures, refs);
            check_cjk(
                typ,
                ctx,
                ".typ",
                "the CJK font in slides_font must be installed (check with: typst fonts)",
                &["slides/typst-slides.typ", "typst/crossref.typ"],
            )?;
            let level: usize = SLIDE_LEVEL_RE
                .captures(typ)
                .and_then(|c| c[1].parse().ok())
                .unwrap_or(1);
            let slides = typ
                .split('\n')
                .filter(|l| deck::heading_level(l) == Some(level))
                .count();
            let word = if slides == 1 { "slide" } else { "slides" };
            ctx.say(format!(
                "[slides] {slides} {word} (title and section slides not counted)"
            ));
        }
        "typst-notes" => {
            check_cjk(
                typ,
                ctx,
                ".typ",
                "the CJK font in slides_font must be installed (check with: typst fonts)",
                &["slides/typst-notes.typ", "typst/crossref.typ"],
            )?;
        }
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------- paper helpers

fn paper_counts(cfg: &Config, doc: &Document, ctx: &Ctx<'_>) -> Result<Vec<(&'static str, usize)>, BuildRefused> {
    let whole = read_md(&doc.src).map_err(|_| BuildRefused("unreadable paper source"))?;
    let (_, raw) = md::split_front_matter(&whole);
    let val_cfg = values_cfg(cfg).map_err(|_| BuildRefused("invalid values_cfg"))?;
    let (subbed, _) = prep_values::substitute(&raw, &ctx.values, &val_cfg, None);
    let raw = md::drop_math_macros(&subbed);
    let (abstract_text, mut body) = md::split_abstract(&md::drop_references(&raw));
    if !doc.derived {
        body = md::strip_title_block(&body);
    }
    let bare = md::drop_footnotes(&body);
    let envs = ctx
        .envs()
        .map_err(|_| BuildRefused("invalid theorem_envs"))?;
    let items = crossref::number(&body, &ctx.numbering_mode(), false, None, None, 1, Some(&envs)).items;
    let figs = items.iter().filter(|i| i.kind == "fig").count();
    let tbls = items.iter().filter(|i| i.kind == "tbl").count();
    Ok(vec![
        ("chars", md::char_count(&bare)),
        ("chars-notes", md::char_count(&body)),
        ("words", md::word_count(&bare).0),
        ("words-notes", md::word_count(&body).0),
        (
            "abstract-chars",
            if abstract_text.is_empty() {
                0
            } else {
                md::char_count(&abstract_text)
            },
        ),
        (
            "abstract-words",
            if abstract_text.is_empty() {
                0
            } else {
                md::word_count(&abstract_text).0
            },
        ),
        ("figures", figs),
        ("tables", tbls),
    ])
}

fn paper_meta(ctx: &Ctx<'_>) -> String {
    let counts = match &ctx.counts {
        Some(c) if !c.is_empty() => {
            let parts: Vec<String> = c.iter().map(|(k, v)| format!("{k}: {v}")).collect();
            format!("({})", parts.join(", "))
        }
        _ => "none".to_string(),
    };
    let drop: HashSet<&str> = if ctx.anonymous {
        ctx.cfg
            .values
            .get("anonymous_drop_meta")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    } else {
        HashSet::new()
    };

    let field = |keys: &[&str]| -> String {
        for &k in keys {
            if drop.contains(k) {
                continue;
            }
            let Some(v) = ctx.meta.get(k) else {
                continue;
            };
            match v {
                Value::Array(arr) => {
                    let kept: Vec<String> = arr
                        .iter()
                        .map(py_str)
                        .filter(|s| !py_strip(s).is_empty())
                        .collect();
                    if !kept.is_empty() {
                        let inner: String = kept
                            .iter()
                            .map(|x| format!("[{}], ", content_escape(x)))
                            .collect();
                        return format!("({inner})");
                    }
                }
                Value::Null => {}
                Value::String(s) if s.is_empty() => {}
                other => return format!("[{}]", content_escape(&py_str(other))),
            }
        }
        "none".to_string()
    };

    let email = if drop.contains("email") {
        "none".to_string()
    } else {
        match ctx.meta.get("email") {
            Some(v) if py_truthy(v) => typst_string(&py_str(v)),
            _ => "none".to_string(),
        }
    };

    let lang = ctx.lang();
    let apx_sep = if ctx
        .cfg
        .values
        .get("appendix_separate")
        .is_some_and(py_truthy)
    {
        "true"
    } else {
        "false"
    };
    let anon = if ctx.anonymous { "true" } else { "false" };

    format!(
        "#let octavo-paper = (\n  lang: \"{lang}\",\n  title: {},\n  subtitle: {},\n  author: {},\n  affiliation: {},\n  email: {email},\n  date: {},\n  anonymous: {anon},\n  serif: {},\n  sans: {},\n  counts: {counts},\n  appendix-separate: {apx_sep},\n)\n",
        field(&["title"]),
        field(&["subtitle"]),
        field(&["author"]),
        field(&["institute", "affiliation"]),
        field(&["date"]),
        font_expr(lang, "serif"),
        font_expr(lang, "sans"),
    )
}

fn paper_crossref_args(ctx: &Ctx<'_>) -> Result<String, BuildRefused> {
    let within = if ctx.numbering_mode() == "section" {
        "true"
    } else {
        "false"
    };
    let slides = if ctx.backend.is_slides {
        "true"
    } else {
        "false"
    };
    let envs = ctx
        .envs()
        .map_err(|_| BuildRefused("invalid theorem_envs"))?;
    let mut kinds: Vec<String> = envs
        .iter()
        .filter_map(|(_, e)| e.counter.clone())
        .filter(|c| !c.is_empty())
        .collect();
    kinds.sort();
    kinds.dedup();
    let kinds_str: String = kinds.iter().map(|k| format!("\"{k}\", ")).collect();

    let mut fkeys: Vec<&String> = ctx.fixed_numbers.keys().collect();
    fkeys.sort();
    let fixed_str: String = fkeys
        .iter()
        .map(|k| format!("\"{k}\": \"{}\", ", py_str(&ctx.fixed_numbers[*k])))
        .collect();
    let fixed_body = if fixed_str.is_empty() {
        ":".to_string()
    } else {
        fixed_str
    };
    Ok(format!(
        "lang: \"{}\", within: {within}, section: auto, count-unnumbered: {slides}, offset: {}, preset: {}, theorem-kinds: ({kinds_str}), fixed: ({fixed_body})",
        ctx.lang(),
        ctx.first_section() - 1,
        ctx.crossref_preset,
    ))
}

// ---------------------------------------------------------------- build_typst

fn build_failed(report: Vec<String>) -> PreparedBuild {
    PreparedBuild {
        ok: false,
        outputs: Vec::new(),
        report,
        info: None,
    }
}

/// Run a Typst build (without typesetting) wholly in Rust, writing the same files Python's
/// `octavo/build.py::_build_one` writes before `if do_compile:`.
#[allow(clippy::too_many_arguments)]
pub fn build_typst(
    config_path: &Path,
    doc_name: &str,
    target: &str,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    offline: bool,
    today: &str,
) -> Result<BuildResult, BuildRefused> {
    let backend_name = config::backend_of(target).ok_or(BuildRefused("unknown target"))?;
    if !DECK_BACKENDS.contains(&backend_name) {
        if backend_name == "typst-poster" {
            return Err(BuildRefused("typst-poster backend is not ported"));
        }
        return Err(BuildRefused("non-Typst backend"));
    }
    let _backend = config::backend_attrs(backend_name).ok_or(BuildRefused("unknown backend"))?;
    let base_cfg = config::load(Some(config_path))
        .map_err(|_| BuildRefused("config::load refused"))?;
    let doc = base_cfg
        .document(doc_name)
        .map_err(|_| BuildRefused("document not found in config"))?;
    let prep = build_typst_doc(
        &base_cfg,
        &doc,
        backend_name,
        appendix,
        anonymous,
        citations,
        offline,
        today,
    )?;
    Ok(BuildResult {
        ok: prep.ok,
        outputs: prep.outputs,
        report: prep.report,
    })
}

/// Run a Typst build (without typesetting) for an already-resolved `Config` and `Document`,
/// returning `PreparedBuild` with `CompileInfo` for `preview.rs`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_typst_doc(
    base_cfg: &Config,
    doc: &Document,
    target: &str,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    offline: bool,
    today: &str,
) -> Result<PreparedBuild, BuildRefused> {
    let backend_name = config::backend_of(target).ok_or(BuildRefused("unknown target"))?;
    if !DECK_BACKENDS.contains(&backend_name) {
        if backend_name == "typst-poster" {
            return Err(BuildRefused("typst-poster backend is not ported"));
        }
        return Err(BuildRefused("non-Typst backend"));
    }
    let backend = config::backend_attrs(backend_name).ok_or(BuildRefused("unknown backend"))?;

    let src = if appendix {
        match doc.appendix.as_deref() {
            Some(p) if p.is_file() => p,
            other => {
                let shown = other
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "None".to_string());
                return Ok(build_failed(vec![format!("[stopped] no manuscript at {shown}")]));
            }
        }
    } else if doc.src.is_file() {
        doc.src.as_path()
    } else {
        return Ok(build_failed(vec![format!(
            "[stopped] no manuscript at {}",
            doc.src.display()
        )]));
    };

    let cfg = base_cfg
        .for_document(doc)
        .map_err(|_| BuildRefused("config::for_document refused"))?;
    let out_dir = cfg
        .out_dir(backend_name, Some(doc))
        .map_err(|_| BuildRefused("out_dir failed"))?;
    if let Err(e) = fs::create_dir_all(&out_dir) {
        return Ok(build_failed(vec![format!("[stopped] {e}")]));
    }

    let bib_path = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let entries = match bib_path {
        Some(ref p) => bib::parse(p),
        None => bib::Entries::new(),
    };
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or(BuildRefused("missing values_dir"))?;
    let (loaded_values, val_warns) = values::load(Path::new(values_dir));

    let mut ctx = Ctx {
        cfg: &cfg,
        backend,
        doc,
        doc_name: if appendix {
            format!("{}-appendix", doc.name)
        } else {
            doc.name.clone()
        },
        out_dir: out_dir.clone(),
        profile: doc.profile.clone(),
        appendix,
        anonymous,
        citations,
        _offline: offline,
        meta: Map::new(),
        entries,
        values: loaded_values,
        csl: None,
        report: Vec::new(),
        shift_headings: -1,
        has_sessions: false,
        has_inline_appendix: false,
        counts: None,
        appendix_apart: false,
        crossrefs: Vec::new(),
        crossref_local: BTreeSet::new(),
        crossref_section: None,
        crossref_preset: 0,
        theorem_blocks: Vec::new(),
        math_macros: Vec::new(),
        slide_level: None,
        fixed_numbers: Map::new(),
    };

    // ---- early reports ---------------------------------------------------
    if !cfg.doc_explicit.is_empty() {
        let mut pairs = Vec::new();
        for k in &cfg.doc_explicit {
            let v_str = if k == "outputs" || k == "targets" {
                doc.outputs().join(", ")
            } else {
                py_display_val(cfg.values.get(k).unwrap_or(&Value::Null))
            };
            pairs.push(format!("{k}: {v_str}"));
        }
        ctx.say(format!(
            "[settings] from the manuscript: {}",
            pairs.join(", ")
        ));
    }
    for (wrote, key) in config::doc_setting_typos(&doc.src) {
        ctx.say(format!(
            "[settings] {wrote} is not a setting and is ignored — did you mean {key}?"
        ));
    }
    if anonymous {
        ctx.say("[anonymous] building with anything identifying hidden (::: {.no-anonymous} blocks and the title-block metadata)".to_string());
    }
    for msg in val_warns {
        ctx.say(render_msg(&msg));
    }
    for f in values::placeholder_files(Path::new(values_dir)) {
        ctx.say(format!(
            "[values][note] {f} is still the starter values octavo wrote. The numbers in the text are fake (octavo analysis run makes them real)"
        ));
    }

    if let Err(e) = sync_layout(&cfg, doc, &mut ctx) {
        return Ok(build_failed(vec![format!("[stopped] {e}")]));
    }
    // backend.prepare(ctx): no-op for typst, typst-slides, typst-slides-handout, typst-notes.

    let mut raw = read_md(src).map_err(|_| BuildRefused("unreadable manuscript"))?;

    let mut macro_texts = Vec::new();
    if doc.src.exists() {
        macro_texts.push(read_md(&doc.src).map_err(|_| BuildRefused("unreadable doc.src"))?);
    }
    if let Some(ref apx) = doc.appendix
        && apx.exists()
    {
        macro_texts.push(read_md(apx).map_err(|_| BuildRefused("unreadable doc.appendix"))?);
    }
    let macro_refs: Vec<&str> = macro_texts.iter().map(String::as_str).collect();
    ctx.math_macros = md::math_macros(&macro_refs);

    // ---- session stage ---------------------------------------------------
    let mut session_applied = false;
    if !appendix && backend.is_slides {
        let session_req = build_session_request(&ctx, &raw, today)
            .map_err(|_| BuildRefused("build_session_request failed"))?;
        let ans = preprocess::session(&session_req);
        if ans.get("refused") != Some(&Value::Bool(true)) {
            if ans.get("ok") == Some(&Value::Bool(false)) {
                return Ok(build_failed(render_msg_array(&ans["report"])));
            }
            raw = apply_session_answer(&mut ctx, &ans)
                .map_err(|_| BuildRefused("apply_session_answer failed"))?;
            for line in render_msg_array(&ans["report"]) {
                ctx.say(line);
            }
            session_applied = true;
        }
    }
    if !session_applied {
        sibling_crossrefs(&mut ctx).map_err(|_| BuildRefused("sibling_crossrefs failed"))?;
        if fixes_numbers(doc, backend) && !appendix {
            let envs = ctx
                .envs()
                .map_err(|_| BuildRefused("invalid theorem_envs"))?;
            raw = crossref::autolabel(&raw, Some(&envs));
            let handout = handout_numbers(&ctx, &envs)
                .map_err(|_| BuildRefused("handout_numbers failed"))?;
            ctx.fixed_numbers = handout
                .iter()
                .map(|(lab, it)| (lab.clone(), Value::String(it.number.clone())))
                .collect();
            merge_crossrefs(&mut ctx.crossrefs, handout);
        }
        let cfg_slide_level = cfg
            .values
            .get("slide_level")
            .and_then(Value::as_u64)
            .filter(|&n| n != 0)
            .map(|n| n as usize);
        if let Some(level) = cfg_slide_level
            && backend.is_slides
        {
            ctx.slide_level = Some(level);
        }
        if let Some(ref part) = doc.part
            && !appendix
        {
            ctx.slide_level = Some(cfg_slide_level.unwrap_or_else(|| {
                let (masked, _) = prep_values::mask_code(&raw);
                md::lecture_slide_level(&masked)
            }));
            let src_name = src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Some(cut) = md::section_part(&raw, part) else {
                return Ok(build_failed(vec![format!(
                    "[stopped] {src_name} has no session {part} (the `#` heading is gone, or its {{#id}} changed)"
                )]));
            };
            raw = cut;
            ctx.say(format!("[split] building only session {part} of {src_name}"));
        }
        let src_dir = src.parent().unwrap_or_else(|| Path::new(""));
        raw = md::rebase_links(&raw, src_dir, &ctx.out_dir);
    }

    // ---- preprocess stage ------------------------------------------------
    let nocite_block = md::nocite_block(&raw);
    let prep_req =
        build_request(&ctx, &raw, today).map_err(|_| BuildRefused("build_request failed"))?;
    let prep_ans = preprocess::preprocess(&prep_req);
    let (mut body, abstract_text) = apply_preprocess_answer(&mut ctx, &prep_ans)?;

    // ---- CSL -------------------------------------------------------------
    let use_citeproc = citations
        && !(backend.name == "typst"
            && cfg.values.get("typst_citations").and_then(Value::as_str) == Some("native"));
    if !citations {
        ctx.say("[bib] --no-citations: leaving citations unresolved (for a draft)".to_string());
    }
    let out_file_name = out_name(backend, &ctx);
    let out_path = out_dir.join(&out_file_name);
    let mut cite_args: Vec<String> = Vec::new();
    let bib_file_str = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .unwrap_or("");
    let csl_locale = cfg.values.get("csl_locale").and_then(Value::as_str);
    let link_citations = cfg
        .values
        .get("link_citations")
        .is_some_and(py_truthy);
    let lua_filter = citation_filter(&cfg)?;
    let mut bib_mode = "slide".to_string();
    let mut cites = false;
    let mut sheet_keys: Vec<String> = Vec::new();

    if use_citeproc {
        let csl_name = cfg.values.get("csl").and_then(Value::as_str);
        match templates::resolve_csl(csl_name, Some(&cfg.root), !offline) {
            Err(Refused) => {
                return Err(BuildRefused("CSL not found locally and would download"));
            }
            Ok(templates::CslOutcome::Error(msg)) => {
                return Ok(build_failed(vec![format!("[stopped] {msg}")]));
            }
            Ok(templates::CslOutcome::Default) => {
                ctx.csl = None;
            }
            Ok(templates::CslOutcome::File(p)) => {
                ctx.csl = Some(p);
            }
        }
        bib_mode = if backend.is_slides {
            slide_bib_mode(&cfg, doc)
        } else {
            "slide".to_string()
        };
        let suppress = bib_mode == "off" || bib_mode == "sheet";
        let mut ref_title = cfg
            .values
            .get("reference_section_title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let envs = ctx
            .envs()
            .map_err(|_| BuildRefused("invalid theorem_envs"))?;
        let kinds_owned = crossref::kinds_of(Some(&envs));
        let kind_refs: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
        sheet_keys = md::cited_keys(&body, Some(&kind_refs)).into_iter().collect();
        cites = !sheet_keys.is_empty() || NOCITE_COLON_RE.is_match(&body);
        if let Some(ref rt) = ref_title
            && !suppress
            && (ctx.shift_headings < 0 || backend.places_bibliography)
            && cites
            && !REFS_DIV_RE.is_match(&body)
        {
            let hashes = "#".repeat((1 - ctx.shift_headings) as usize);
            body = format!(
                "{}\n\n{hashes} {rt} {{.unnumbered}}\n\n::: {{#refs}}\n:::\n",
                body.trim_end_matches('\n')
            );
            ref_title = None;
        }
        let cache = citation_cache(&cfg.root, &out_path, lua_filter.as_deref())?;
        cite_args = match mdconvert::citeproc_args(
            Path::new(bib_file_str),
            ctx.csl.as_deref(),
            csl_locale,
            ref_title.as_deref(),
            link_citations,
            suppress,
            lua_filter.as_deref(),
            Some(&cache),
        ) {
            Ok(a) => a,
            Err(e) => {
                return Ok(build_failed(vec![format!("[stopped] {e}")]));
            }
        };
        if lua_filter.is_some() {
            let ja_args = templates::ja_form_meta_args(&cfg)
                .map_err(|_| BuildRefused("ja_form_meta_args failed"))?;
            cite_args.extend(ja_args);
        }
        let bib_name = Path::new(bib_file_str)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let csl_desc = match &ctx.csl {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            None => "pandoc's default (chicago-author-date)".to_string(),
        };
        let sup_tail = if suppress {
            " (no bibliography list)"
        } else {
            ""
        };
        ctx.say(format!("[bib] {bib_name} + {csl_desc}{sup_tail}"));
    }

    // ---- backend.final_markdown ------------------------------------------
    if backend.name == "typst-notes" {
        let slides_attrs = config::backend_attrs("typst-slides")
            .ok_or(BuildRefused("missing typst-slides attrs"))?;
        let slides_stem = file_stem(slides_attrs, &ctx.doc_name, doc.part.as_deref());
        let deck_pdf = cfg
            .out_dir("typst-slides", Some(doc))
            .map_err(|_| BuildRefused("typst-slides out_dir failed"))?
            .join(format!("{slides_stem}.pdf"));
        let script_req = json!({
            "stage": "script",
            "body": body,
            "pages_name": format!("{}.notes.json", ctx.doc_name),
            "deck_shown": cfg.rel(&deck_pdf),
            "deck": relpath(&deck_pdf, &ctx.out_dir),
        });
        let script_ans = deck::deck(&script_req);
        for line in render_msg_array(&script_ans["report"]) {
            ctx.say(line);
        }
        body = script_ans["text"]
            .as_str()
            .map(str::to_string)
            .ok_or(BuildRefused("script stage missing text"))?;
    }

    // ---- conversion (mdconvert) ------------------------------------------
    let east_asian = cfg
        .values
        .get("east_asian_line_breaks")
        .is_some_and(py_truthy);
    let fmt = mdconvert::input_format(east_asian, &["raw_attribute"]);
    let writer = if uses_citeproc(&cfg) {
        let exts = mdconvert::typst_writer_extensions();
        if exts.contains("citations") || exts.is_empty() {
            "typst-citations"
        } else {
            "typst"
        }
    } else {
        "typst"
    };
    let base_pandoc_args = vec![
        "-f".to_string(),
        fmt.clone(),
        "-t".to_string(),
        writer.to_string(),
        "--wrap=preserve".to_string(),
        "--top-level-division=section".to_string(),
    ];
    let mut args = base_pandoc_args.clone();
    args.extend(cite_args);
    if ctx.shift_headings != 0 {
        args.push(format!("--shift-heading-level-by={}", ctx.shift_headings));
    }
    let fig_dir_str = cfg
        .values
        .get("figure_dir")
        .and_then(Value::as_str)
        .unwrap_or("");
    let res_sep = if cfg!(windows) { ";" } else { ":" };
    args.push("--resource-path".to_string());
    args.push(format!(
        "{}{res_sep}{}{res_sep}{fig_dir_str}",
        out_dir.display(),
        cfg.root.display()
    ));

    let out_stem = out_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if ctx.standalone() && out_stem != ctx.doc_name {
        for ext in [backend.ext.as_str(), ".pdf"] {
            let legacy = out_dir.join(format!("{}{ext}", ctx.doc_name));
            if legacy.is_file() {
                let _ = fs::remove_file(&legacy);
            }
        }
    }

    let store_path = out_path.with_file_name(format!(".{out_stem}.octavo-md2typst.json"));
    let converted = match mdconvert::run(&body, &args, &out_dir, Some(&store_path)) {
        Ok(Some(s)) => s,
        Ok(None) => return Err(BuildRefused("mdconvert returned None (needs full pandoc)")),
        Err(e) => {
            return Ok(build_failed(vec![format!("[stopped] {e}")]));
        }
    };

    // ---- rust_finish (deck stage) + prepare_source + put_text ------------
    let deck_req = build_deck_request(&ctx, &converted)?;
    let deck_ans = deck::deck(&deck_req);
    for line in render_msg_array(&deck_ans["report"]) {
        ctx.say(line);
    }
    let mut text = deck_ans["text"]
        .as_str()
        .map(str::to_string)
        .ok_or(BuildRefused("deck stage missing text"))?;

    let root_path = typst_root_path(&cfg, &ctx.out_dir)?;
    let root_arg = relpath(&root_path, &ctx.out_dir);
    let mut precut: Option<(Vec<String>, Vec<String>)> = None;
    if backend.is_slides {
        let cont = if ctx.lang() == "ja" {
            "（続き）"
        } else {
            " (cont.)"
        };
        let resolved_out =
            py_resolve(&out_path).map_err(|_| BuildRefused("resolve out_path"))?;
        let (cut_text, mut used, done) =
            slidecuts::precut_text(&resolved_out, &root_path, cont, &text);
        used.sort();
        used.dedup();
        precut = Some((used, done));
        text = cut_text;
    }

    if let Err(e) = put_text(&out_path, &text) {
        return Ok(build_failed(vec![format!("[stopped] {e}")]));
    }

    backend_check(&text, &mut ctx)?;
    let mut outputs = vec![out_path.clone()];
    ctx.say(format!("[wrote] {}", out_path.display()));

    // ---- paper parts -----------------------------------------------------
    if doc.profile == "paper" && !ctx.standalone() {
        ctx.counts = Some(paper_counts(&cfg, doc, &ctx)?);
        ctx.appendix_apart = appendix_apart(&cfg, doc, backend);
        if doc.appendix.is_none() && splits_appendix(&layout_text(doc, backend)) {
            let apx_file = out_dir.join(format!("appendix{}", backend.ext));
            if let Err(e) = fs::write(&apx_file, "") {
                return Ok(build_failed(vec![format!("[stopped] {e}")]));
            }
        }
    }

    if !ctx.standalone() {
        // flags.typ
        let flags_path = out_dir.join("flags.typ");
        let flags_text = format!(
            "// octavo build が毎回書き換える。手で直さない。\n#let anonymous = {}\n",
            if ctx.anonymous { "true" } else { "false" }
        );
        if let Err(e) = put_text(&flags_path, &flags_text) {
            return Ok(build_failed(vec![format!("[stopped] {e}")]));
        }
        outputs.push(flags_path);

        // crossref.typ & article.typ
        let crossref_tpl = templates::read_template("typst/crossref.typ", Some(&cfg.root))
            .map_err(|_| BuildRefused("missing typst/crossref.typ"))?;
        let crossref_text = format!(
            "// octavo build が毎回書き換える。体裁を変えるなら\n// octavo template copy typst/crossref.typ\n\n{crossref_tpl}\n#let octavo-crossref = octavo-crossref-rules.with({})\n",
            paper_crossref_args(&ctx)?
        );
        let crossref_path = out_dir.join("crossref.typ");
        if let Err(e) = put_text(&crossref_path, &crossref_text) {
            return Ok(build_failed(vec![format!("[stopped] {e}")]));
        }
        outputs.push(crossref_path);

        let article_tpl = templates::read_template("paper/article.typ", Some(&cfg.root))
            .map_err(|_| BuildRefused("missing paper/article.typ"))?;
        let article_text = format!(
            "// octavo build が毎回書き換える。体裁を変えるなら\n// octavo template copy paper/article.typ\n\n{}\n{article_tpl}",
            paper_meta(&ctx)
        );
        let article_path = out_dir.join("article.typ");
        if let Err(e) = put_text(&article_path, &article_text) {
            return Ok(build_failed(vec![format!("[stopped] {e}")]));
        }
        outputs.push(article_path);
    }

    // ---- abstract file ---------------------------------------------------
    if abstract_text.is_empty()
        && backend.wants_abstract_file
        && !appendix
        && !ctx.standalone()
    {
        let p = out_dir.join(format!("abstract{}", backend.ext));
        if let Err(e) = fs::write(&p, "") {
            return Ok(build_failed(vec![format!("[stopped] {e}")]));
        }
        outputs.push(p);
    }
    if !abstract_text.is_empty() && backend.wants_abstract_file && !appendix {
        let mut ab_args = base_pandoc_args;
        if use_citeproc {
            let extra = match mdconvert::citeproc_args(
                Path::new(bib_file_str),
                ctx.csl.as_deref(),
                csl_locale,
                None,
                link_citations,
                true,
                lua_filter.as_deref(),
                None,
            ) {
                Ok(a) => a,
                Err(e) => {
                    return Ok(build_failed(vec![format!("[stopped] {e}")]));
                }
            };
            ab_args.extend(extra);
            if lua_filter.is_some() {
                let ja_args = templates::ja_form_meta_args(&cfg)
                    .map_err(|_| BuildRefused("ja_form_meta_args failed"))?;
                ab_args.extend(ja_args);
            }
        }
        let ab_store = out_dir.join(".abstract.octavo-md2typst.json");
        let ab_raw = match mdconvert::run(&abstract_text, &ab_args, &out_dir, Some(&ab_store)) {
            Ok(Some(s)) => {
                let mrefs: Vec<&str> = ctx.math_macros.iter().map(String::as_str).collect();
                md::drop_output_macros(&s, &mrefs)
            }
            Ok(None) => return Err(BuildRefused("mdconvert returned None for abstract")),
            Err(_) => abstract_text.clone(),
        };
        let ab_clean = HYPERTARGET_RE.replace_all(&ab_raw, "$1\n");
        let p = out_dir.join(format!("abstract{}", backend.ext));
        if let Err(e) = fs::write(&p, format!("{}\n", py_strip(&ab_clean))) {
            return Ok(build_failed(vec![format!("[stopped] {e}")]));
        }
        outputs.push(p.clone());
        ctx.say(format!("[abstract] {}", p.display()));
    }

    // ---- paper length report ---------------------------------------------
    if doc.profile == "paper" && !appendix {
        let raw_src = read_md(src).map_err(|_| BuildRefused("unreadable manuscript for length"))?;
        let val_cfg = values_cfg(&cfg).map_err(|_| BuildRefused("invalid values_cfg"))?;
        let (subbed, _) = prep_values::substitute(&raw_src, &ctx.values, &val_cfg, None);
        let counted = md::drop_math_macros(&md::drop_references(&subbed));
        let (excl, incl) = md::word_count(&counted);
        let chars = md::char_count(&counted);
        ctx.say(format!(
            "[length] words (without/with tables): {} / {}   characters (without spaces): {}",
            comma_usize(excl),
            comma_usize(incl),
            comma_usize(chars)
        ));
    }

    let standalone = ctx.standalone();
    let is_handout = ctx.is_handout();
    let lang = ctx.lang().to_string();
    let meta_title = ctx.meta.get("title").cloned();
    let info = CompileInfo {
        cfg: cfg.clone(),
        doc: doc.clone(),
        doc_name: ctx.doc_name,
        backend_name,
        out_dir,
        out_path,
        out_name: out_file_name,
        standalone,
        is_handout,
        appendix,
        appendix_apart: ctx.appendix_apart,
        has_inline_appendix: ctx.has_inline_appendix,
        lang,
        meta_title,
        precut,
        bib_mode,
        cites,
        use_citeproc,
        sheet_keys,
        nocite_block,
        root_arg,
        root_path,
        makes_reference_sheet: backend.makes_reference_sheet,
    };

    Ok(PreparedBuild {
        ok: true,
        outputs,
        report: ctx.report,
        info: Some(info),
    })
}

/// Internal CLI command:
/// `octavo build-typst <config> <doc> <target> [--appendix] [--anonymous] [--no-citations] [--offline] [--today YYYY-MM-DD]`
pub fn command(args: &[String]) -> ExitCode {
    let mut pos: Vec<&str> = Vec::new();
    let mut appendix = false;
    let mut anonymous = false;
    let mut citations = true;
    let mut offline = false;
    let mut today: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--appendix" => appendix = true,
            "--anonymous" => anonymous = true,
            "--no-citations" => citations = false,
            "--offline" => offline = true,
            "--today" => {
                i += 1;
                if let Some(val) = args.get(i) {
                    today = Some(val.clone());
                } else {
                    println!("{}", json!({"refused": true}));
                    return ExitCode::SUCCESS;
                }
            }
            s if s.starts_with("--today=") => {
                today = Some(s["--today=".len()..].to_string());
            }
            s if s.starts_with('-') => {
                println!("{}", json!({"refused": true}));
                return ExitCode::SUCCESS;
            }
            s => pos.push(s),
        }
        i += 1;
    }

    if pos.len() != 3 {
        println!("{}", json!({"refused": true}));
        return ExitCode::SUCCESS;
    }

    let today_str = today.unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
    let out = match build_typst(
        Path::new(pos[0]),
        pos[1],
        pos[2],
        appendix,
        anonymous,
        citations,
        offline,
        &today_str,
    ) {
        Ok(res) => {
            let outputs: Vec<String> = res
                .outputs
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            json!({
                "ok": res.ok,
                "outputs": outputs,
                "report": res.report,
            })
        }
        Err(BuildRefused(reason)) => json!({"refused": true, "reason": reason}),
    };
    println!("{}", serde_json::to_string(&out).expect("serialize JSON"));
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "octavo-build-test-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn refuses_unknown_and_non_typst_targets() {
        let dir = temp_dir("refuse");
        fs::write(dir.join("octavo.toml"), "lang = \"en\"\n").unwrap();
        fs::write(dir.join("draft.md"), "# Title\n\nBody.\n").unwrap();
        let cfg = dir.join("octavo.toml");

        assert_eq!(
            requests(&cfg, "paper", "unknown-target", false, false, true, true, "2026-01-02"),
            Err(Refused)
        );
        for non_typst in ["latex", "tex", "docx", "word", "beamer"] {
            assert_eq!(
                requests(&cfg, "paper", non_typst, false, false, true, true, "2026-01-02"),
                Err(Refused),
                "expected refusal for {non_typst}"
            );
        }
        assert_eq!(
            requests(&cfg, "no-such-doc", "typst", false, false, true, true, "2026-01-02"),
            Err(Refused)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn aliases_today_handout_anonymous_native_citations_and_figure_ext() {
        let dir = temp_dir("opts");
        fs::write(
            dir.join("octavo.toml"),
            r#"
lang = "en"
typst_citations = "native"

[figure_ext]
typst-slides-handout = ".svg"

[theorem_envs]
case = "Study"
claim = { name = { ja = "主張", en = "Claim" }, counter = "case" }
hint = { name = "Hint", numbered = false }
"#,
        )
        .unwrap();
        fs::write(dir.join("slides.md"), "---\ntitle: Talk\n---\n\n# Slide 1\n\nHello.\n").unwrap();
        let cfg = dir.join("octavo.toml");

        let reqs = requests(
            &cfg,
            "slides",
            "slides-handout",
            false,
            true,
            false,
            true,
            "2025-07-04",
        )
        .expect("should build requests");

        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].0, "session");
        assert_eq!(reqs[1].0, "preprocess");

        for (_, req) in &reqs {
            assert_eq!(req["today"], json!("2025-07-04"));
            assert_eq!(req["backend"]["name"], json!("typst-slides-handout"));
            assert_eq!(req["backend"]["figure_ext"], json!(".svg"));
            assert_eq!(req["backend"]["uses_citeproc"], json!(false));
            assert_eq!(req["ctx"]["anonymous"], json!(true));
            assert_eq!(req["ctx"]["citations"], json!(false));
            let keep: Vec<&str> = req["ctx"]["keep_classes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            assert!(!keep.contains(&"screen"));
            assert!(keep.contains(&"anonymous"));
            assert!(keep.contains(&"slides"));
            assert!(keep.contains(&"slides-handout"));
            assert!(keep.contains(&"typst-slides-handout"));

            let envs = req["ctx"]["envs"].as_array().unwrap();
            assert_eq!(envs[0][0], json!("case"));
            assert_eq!(envs[0][1]["word"], json!("Study"));
            assert_eq!(envs[0][1]["counter"], json!("case"));
            let claim = envs.iter().find(|e| e[0] == json!("claim")).unwrap();
            assert_eq!(claim[1]["word"], json!("Claim"));
            assert_eq!(claim[1]["counter"], json!("case"));
            let hint = envs.iter().find(|e| e[0] == json!("hint")).unwrap();
            assert_eq!(hint[1]["word"], json!("Hint"));
            assert_eq!(hint[1]["counter"], Value::Null);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn appendix_layout_comment_stripping() {
        assert!(!includes_appendix("// #include \"appendix.typ\"\n"));
        assert!(includes_appendix("#include \"appendix.typ\"\n"));
        assert!(!splits_appendix("// octavo-part\n"));
        assert!(splits_appendix("#let p = octavo-part\n"));
    }

    #[test]
    fn build_typst_handout_slides_speaker_script_and_put_text() {
        let dir = temp_dir("slides-notes");
        fs::write(
            dir.join("octavo.toml"),
            r#"
lang = "en"
csl = "chicago-author-date"

[documents.talk]
src = "talk.md"
profile = "slides"
targets = ["typst-slides", "typst-slides-handout", "typst-notes"]
"#,
        )
        .unwrap();
        fs::write(
            dir.join("talk.md"),
            "---\ntitle: My Talk\nauthor: Alice\ndate: today\n---\n\n# Intro\n\n## Slide 1\n\nHello.\n\n::: {.screen-only}\nSecret.\n:::\n\n::: notes\nSpeaker note one.\n:::\n",
        )
        .unwrap();
        fs::write(dir.join("literature.bib"), "").unwrap();
        let cfg = dir.join("octavo.toml");

        let handout = build_typst(
            &cfg,
            "talk",
            "typst-slides-handout",
            false,
            true,
            false,
            true,
            "2026-05-01",
        )
        .expect("slides-handout build");
        assert!(handout.ok);
        assert_eq!(handout.outputs.len(), 1);
        let htext = fs::read_to_string(&handout.outputs[0]).unwrap();
        assert!(!htext.contains("Secret."));
        assert!(htext.contains("author: none"));
        assert!(htext.contains("date: [May 1, 2026]"));
        assert!(handout.report.iter().any(|l| l.starts_with("[anonymous] ")));

        let notes = build_typst(
            &cfg,
            "talk",
            "typst-notes",
            false,
            false,
            false,
            true,
            "2026-05-01",
        )
        .expect("typst-notes build");
        assert!(notes.ok);
        let ntext = fs::read_to_string(&notes.outputs[0]).unwrap();
        assert!(ntext.contains("#octavo-script(json(\"talk.notes.json\")"));
        assert!(ntext.contains("Speaker note one."));
        assert!(notes.report.iter().any(|l| l.starts_with("[script] 1 note under the slides of ")));

        // put_text returns false when content is unchanged
        assert!(!put_text(&notes.outputs[0], &ntext).unwrap());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_typst_csl_download_refusal_and_offline_error() {
        let dir = temp_dir("csl-missing");
        fs::write(
            dir.join("octavo.toml"),
            "lang = \"en\"\ncsl = \"definitely-not-a-cached-csl-xyz-999\"\n",
        )
        .unwrap();
        fs::write(dir.join("handout.md"), "# Section\n\nBody.\n").unwrap();
        fs::write(dir.join("literature.bib"), "").unwrap();
        let cfg = dir.join("octavo.toml");

        // Online: would try to download -> refused
        let err = build_typst(&cfg, "handout", "typst", false, false, true, false, "2026-05-01")
            .unwrap_err();
        assert!(err.0.contains("CSL"));

        // Offline: returns ok=false with [stopped] message
        let res = build_typst(&cfg, "handout", "typst", false, false, true, true, "2026-05-01")
            .expect("offline missing CSL should return ok=false, not refuse");
        assert!(!res.ok);
        assert!(res.report[0].contains("definitely-not-a-cached-csl-xyz-999"));

        // Non-Typst & poster refused
        assert!(build_typst(&cfg, "handout", "latex", false, false, false, true, "2026-05-01").is_err());
        assert!(build_typst(&cfg, "handout", "typst-poster", false, false, false, true, "2026-05-01").is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
