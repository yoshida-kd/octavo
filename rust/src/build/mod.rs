//! Typst build setup in Rust: produces the `octavo prepare` requests (`session` and `preprocess`)
//! that Python's `octavo/build.py::_build_one` and `octavo/prepare.py` make from a project on disk.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock};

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

pub(crate) mod cache;
pub mod command;
pub(crate) mod mdconvert;
pub(crate) mod pandoc_out;
pub(crate) mod poster;
pub(crate) mod templates;

/// `base.keep_for`: the classes a backend keeps (`Ctx.keep_classes`; `documents --json` too).
pub(crate) fn keep_for(
    backend: &config::BackendAttrs,
    profile: &str,
    anonymous: bool,
) -> BTreeSet<String> {
    let b = backend.name.as_str();
    let mut keep = BTreeSet::new();
    if backend.is_slides {
        keep.insert("slides".to_string());
        keep.insert("slide".to_string());
        keep.insert(b.to_string());
        if backend.on_screen {
            keep.insert("screen".to_string());
        }
    } else {
        keep.insert("print".to_string());
        keep.insert("doc".to_string());
        keep.insert(b.to_string());
        keep.insert(profile.to_string());
    }
    if let Some(out) = config::output_of(b) {
        keep.insert(out.to_string());
    }
    if anonymous {
        keep.insert("anonymous".to_string());
    }
    keep
}

#[cfg(test)]
mod outputs;

/// Backends that Python sends to `octavo prepare`.
pub const RUST_BACKENDS: &[&str] = &[
    "typst",
    "typst-slides",
    "typst-slides-handout",
    "typst-notes",
    "typst-poster",
];

/// Refusal of `build_typst`, carrying a human-readable reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRefused(pub &'static str);

/// Result of a Typst build without typesetting.
#[derive(Debug, Clone)]
pub struct BuildResult {
    pub ok: bool,
    pub outputs: Vec<PathBuf>,
    pub report: Vec<String>,
}

/// Already-computed build state moved out of `build_typst_doc` (zero clones on the success path)
/// so the line-map sidecar can be produced on demand only when Typst typesetting fails.
#[derive(Debug, Clone)]
pub(crate) struct LineMapState {
    src: PathBuf,
    line_marks: bool,
    fixes_numbers: bool,
    envs: Option<Vec<(String, crossref::Env)>>,
    prep_req: Value,
    appended_refs: Option<String>,
    script_req: Option<Value>,
    poster_grid: Option<(usize, usize)>,
    mdconvert_args: Vec<String>,
    cite_pieces: Option<Vec<String>>,
    deck_req: Value,
    cut_ats: Vec<usize>,
    /// Populated only when `cut_ats` is non-empty (otherwise `info.out_path` on disk is identical).
    unmarked_precut_text: Option<String>,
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
    /// The deck's speaker notes, for the `.pdfpc` beside its PDF (None: not such a deck).
    pub speaker_notes: Option<Vec<String>>,
    pub linemap: Option<Box<LineMapState>>,
}

/// Result of `build_typst_doc`: the pre-compile `Result` fields plus optional `CompileInfo`.
#[derive(Debug, Clone)]
pub(crate) struct PreparedBuild {
    pub ok: bool,
    pub outputs: Vec<PathBuf>,
    pub report: Vec<String>,
    pub info: Option<CompileInfo>,
    /// How a LaTeX or Beamer output is typeset (`info` is the Typst ones').
    pub latex: Option<pandoc_out::Latex>,
    /// What is missing on this machine (`Result.needs`): pandoc.
    pub needs: Vec<&'static str>,
}

/// Backends considered printed output when deciding `fixes_numbers`.
const PRINTED: &[&str] = &["typst", "docx", "latex"];

static POSCITE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\poscite\{([^}]*)\}").unwrap());
static INCLUDE_APPENDIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"#include\s+"appendix\.typ""#).unwrap());
static NOCITE_COLON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^nocite:").unwrap());
static REFS_DIV_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{#refs\}").unwrap());
static HYPERTARGET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\\hypertarget\{[^}]*\}\{%\n(.*?)\}\n").unwrap());
static TYPST_INCLUDE_RAW_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"include "([^"]+)""#).unwrap());
static TYPST_INCLUDE_TBL_TAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\A[^"]*?/?([\w.-]+)\.typ\z"#).unwrap());
static WORD_CHAR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\w\z").unwrap());
static TYPST_IMAGE_FIG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"image\("[^"]*?/?([\w.-]+\.\w+)""#).unwrap());
static TYPST_POSTER_FIG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"image\("[^"]*?/?([\w.-]+\.(?:png|pdf|svg|jpe?g))""#).unwrap());
static TYPST_IMAGE_REF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"image\("([^"]+)""#).unwrap());
static SLIDE_LEVEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"slide-level: (\d)").unwrap());
static SLOT_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\}(?!\})").unwrap());
static PLURAL_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\|([^{}|]*)\|([^{}|]*)\}(?!\})").unwrap());

/// Profile defaults.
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

/// Manuscripts as the editor has them, not saved yet: (canonical path, text). The preview server's request brings
/// them (`texts`), and they hold until the next request: what is done after the answer reads the same text.
static UNSAVED: std::sync::Mutex<Vec<(std::path::PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn set_unsaved(texts: Vec<(std::path::PathBuf, String)>) {
    *UNSAVED.lock().unwrap() = texts;
}

fn unsaved(path: &Path) -> Option<String> {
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
pub(crate) fn strip_typst_line_comments(layout: &str) -> String {
    layout
        .split('\n')
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Layout file beside the manuscript.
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

/// `Backend.includes_appendix`.
fn includes_appendix(layout: &str, backend: &BackendAttrs) -> bool {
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
    entries: Arc<bib::Entries>,
    sorted_entries: Option<Arc<Vec<String>>>,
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
    speaker_notes: Vec<String>,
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
        keep_for(self.backend, &self.profile, self.anonymous)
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
        if includes_appendix(&layout, ctx.backend) && !appendix_apart(ctx.cfg, ctx.doc, ctx.backend) {
            for (k, _) in &items {
                ctx.crossref_local.insert(k.clone());
            }
        }
        ctx.crossrefs = items;
    }
    ctx.theorem_blocks = theorems::collect(&sources, &envs, &mode, first);
    Ok(())
}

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

/// Build the `octavo prepare` request JSON.
fn build_request(ctx: &Ctx<'_>, raw: &str, today: &str) -> Result<Value, Refused> {
    let cfg = ctx.cfg;
    let doc = ctx.doc;
    let backend = ctx.backend;

    let front = md::parse_front_matter(raw);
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

    // the citations inside `::: notes`, as author and year (prepare/pdfpc.rs)
    let mut cite_names = Map::new();
    if backend.writes_pdfpc && raw.contains("notes") {
        let kinds_owned = crossref::kinds_of(Some(&envs));
        let kinds: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
        for key in md::cited_keys(raw, Some(&kinds)) {
            if let Some(e) = ctx.entries.get(&key).and_then(Value::as_object) {
                let names = json!([
                    bib::narrative_authors(e, poscite_lang),
                    bib::possessive(e, poscite_lang),
                    bib::year(e)
                ]);
                cite_names.insert(key, names);
            }
        }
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
            "writes_pdfpc": backend.writes_pdfpc,
            "tidy_headings": backend.tidy_headings,
            "wants_abstract_file": backend.wants_abstract_file,
            "select": select,
            "figure_box": backend.figure_box,
            "figure_ext": figure_ext(backend, cfg),
            "table_ext": backend.table_ext,
            "uses_citeproc": backend.pandoc_to != "typst" || uses_citeproc(cfg),
            "figure_captions": cfg.values.get("beamer_figure_captions").is_some_and(py_truthy),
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
            "pagebreak": cfg.values.get("pagebreak").cloned().unwrap_or(Value::Null),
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
            "cite_names": cite_names,
        },
    }))
}

/// Build the `stage: "session"` request JSON.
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
///.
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
        entries: Arc::new(entries),
        sorted_entries: None,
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
        speaker_notes: Vec::new(),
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
                let masked = prep_values::mask_fences_only(&raw);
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

// ---------------------------------------------------------------- Report formatting (i18n)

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

/// Translate a report tag (`"figure"` -> `"[図]"` in ja, `"[figure]"` in en), splitting compound
/// tags like `"values][warning"` so each bracketed piece translates as Python's `tag()` does.
pub(crate) fn tag_for(name: &str, lang: &str) -> String {
    if name.contains("][") {
        name.split("][")
            .map(|part| crate::cli_json::tr(&format!("[{part}]"), lang).to_string())
            .collect()
    } else {
        crate::cli_json::tr(&format!("[{name}]"), lang).to_string()
    }
}

/// Report tag in the current display language.
pub(crate) fn tag(name: &str) -> String {
    tag_for(name, crate::i18n::language())
}

fn format_text_in(english: &str, kw: &Map<String, Value>, lang: &str) -> String {
    let text = crate::cli_json::tr(english, lang);
    if kw.is_empty() {
        return text.to_string();
    }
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
    fancy_sub(&SLOT_RE, &out, |c| {
        let name = &c[1];
        match kw.get(name) {
            Some(val) => py_str(val),
            None => c[0].to_string(),
        }
    })
}

/// Translate `english` and fill `{name}` / `{n|one|many}` slots in the current display language,
/// matching `octavo/i18n.py::t()`.
pub(crate) fn tr_text(english: &str, slots: &[(&str, Value)]) -> String {
    let lang = crate::i18n::language();
    let mut kw = Map::with_capacity(slots.len());
    for (k, v) in slots {
        kw.insert((*k).to_string(), v.clone());
    }
    format_text_in(english, &kw, lang)
}

/// Format `f"{tag(tag_name)} " + t(english, **slots)` in the current display language.
pub(crate) fn tr_tagged(tag_name: &str, english: &str, slots: &[(&str, Value)]) -> String {
    let lang = crate::i18n::language();
    let mut kw = Map::with_capacity(slots.len());
    for (k, v) in slots {
        kw.insert((*k).to_string(), v.clone());
    }
    format!("{} {}", tag_for(tag_name, lang), format_text_in(english, &kw, lang))
}

/// Render a structured report entry (`{tag, text, slots}`) in `lang`, matching `octavo/i18n.py`.
fn render_msg_value_in(m: &Value, lang: &str) -> String {
    let head = match m
        .get("tag")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(t) => format!("{} ", tag_for(t, lang)),
        None => String::new(),
    };
    let text = m["text"].as_str().unwrap_or("");
    let body = match m.get("slots").and_then(Value::as_object) {
        Some(kw) => format_text_in(text, kw, lang),
        None => crate::cli_json::tr(text, lang).to_string(),
    };
    format!("{head}{body}")
}

/// Render a structured report entry (`{tag, text, slots}`) in the current display language.
fn render_msg_value(m: &Value) -> String {
    render_msg_value_in(m, crate::i18n::language())
}

fn render_msg(m: &Msg) -> String {
    render_msg_value(&serde_json::to_value(m).unwrap_or(Value::Null))
}

fn render_msg_array(arr: &Value) -> Vec<String> {
    arr.as_array()
        .map(|a| a.iter().map(render_msg_value).collect())
        .unwrap_or_default()
}

pub(crate) fn comma_usize(n: usize) -> String {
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

/// Write `text` atomically only when its content differs.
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
        ctx.say(tr_tagged(
            "layout",
            "no {file} beside the manuscript — add it with: {cmd}",
            &[("file", json!(cfg.rel(&src))), ("cmd", json!(cmd))],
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
    ctx.say(format!("{} {}", tag("layout"), cfg.rel(&src)));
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

/// `octavo/build.py::citation_name_args`.
fn citation_name_args(
    cfg: &Config,
    doc: &Document,
    backend: &BackendAttrs,
    ctx: &Ctx<'_>,
    cited: &[String],
    doc_src_text: Option<&str>,
) -> Result<Vec<String>, BuildRefused> {
    let mode = cfg
        .values
        .get("hyphenated_initials")
        .and_then(Value::as_str)
        .unwrap_or("first");
    let mut args = vec![
        "-M".to_string(),
        format!("octavo-hyphen-initials={mode}"),
    ];
    let mut other: Vec<String> = cfg
        .values
        .get("hyphenated_initials_by_entry")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter(|(_, v)| v.as_str() != Some(mode))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    other.sort();
    if !other.is_empty() {
        args.push("-M".to_string());
        args.push(format!("octavo-hyphen-initials-except={}", other.join(",")));
    }
    if !cited.is_empty() && fixes_numbers(doc, backend) {
        let owned;
        let raw = match doc_src_text {
            Some(s) => s,
            None => {
                owned = read_md(&doc.src)
                    .map_err(|_| BuildRefused("unreadable doc.src for cite context"))?;
                owned.as_str()
            }
        };
        let whole = match md::front_matter_end(raw) {
            Some(end) => &raw[end..],
            None => raw,
        };
        let mut keep: std::collections::HashSet<&str> =
            ["print", "doc", "typst", "pdf", doc.profile.as_str()]
                .into_iter()
                .collect();
        if ctx.anonymous {
            keep.insert("anonymous");
        }
        let filtered =
            md::filter_divs(&md::drop_references(whole), &keep, false, None, None, None);
        let envs = ctx
            .envs()
            .map_err(|_| BuildRefused("invalid theorem_envs"))?;
        let kinds_owned = crossref::kinds_of(Some(&envs));
        let kind_refs: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
        let printed = md::cited_keys(&filtered, Some(&kind_refs));
        let cited_set: BTreeSet<&str> = cited.iter().map(String::as_str).collect();
        if printed.iter().any(|k| !cited_set.contains(k.as_str())) {
            let all: Vec<&str> = printed.iter().map(String::as_str).collect();
            args.push("-M".to_string());
            args.push(format!("octavo-cite-context={}", all.join(",")));
        }
    }
    Ok(args)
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

pub(crate) const FONTS: &[(&str, &[&str])] = &[FONT_SERIF, FONT_SANS];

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

/// Build the `octavo deck` request JSON (`octavo/prepare.py::deck_request`, extended for posters).
fn build_deck_request(
    ctx: &Ctx<'_>,
    text: &str,
    poster_layout: Option<&poster::PosterLayout>,
    poster_logos: &[String],
    poster_qr: Option<&str>,
    mut cache: Option<&mut cache::PreviewCache>,
) -> Result<Value, BuildRefused> {
    let cfg = ctx.cfg;
    let backend = ctx.backend;
    let read_tpl = |rel: &str, c: &mut Option<&mut cache::PreviewCache>| -> Result<String, Refused> {
        match c.as_deref_mut() {
            Some(pc) => pc.read_template(rel, &cfg.root),
            None => templates::read_template(rel, Some(&cfg.root)),
        }
    };
    let layout = if backend.name == "typst-poster" {
        Value::String(
            read_tpl("poster/typst-poster.typ", &mut cache)
                .map_err(|_| BuildRefused("missing poster layout template"))?,
        )
    } else if backend.is_slides {
        let rel = if backend.name == "typst-notes" {
            "slides/typst-notes.typ"
        } else {
            "slides/typst-slides.typ"
        };
        Value::String(
            read_tpl(rel, &mut cache)
                .map_err(|_| BuildRefused("missing slide layout template"))?,
        )
    } else if ctx.is_handout() {
        Value::String(
            read_tpl("handout/handout.typ", &mut cache)
                .map_err(|_| BuildRefused("missing handout layout template"))?,
        )
    } else {
        Value::Null
    };
    let crossref_tpl = read_tpl("typst/crossref.typ", &mut cache)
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
    let meta_keys: &[&str] = if backend.name == "typst-poster" {
        &[
            "title",
            "subtitle",
            "author",
            "institute",
            "affiliation",
            "event",
            "date",
            "qr_label",
        ]
    } else {
        &["title", "subtitle", "author", "institute", "date"]
    };
    for &k in meta_keys {
        if let Some(v) = ctx.meta.get(k) {
            meta.insert(k.to_string(), v.clone());
        }
    }
    let entries: Vec<String> = match &ctx.sorted_entries {
        Some(k) => (**k).clone(),
        None => {
            let mut k: Vec<String> = ctx.entries.keys().cloned().collect();
            k.sort();
            k
        }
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

    let poster_val = match poster_layout {
        Some(pl) => json!({
            "width": pl.paper.0,
            "height": pl.paper.1,
            "columns": pl.grid.0,
            "rows": pl.rows,
            "logos": poster_logos,
            "qr": poster_qr.map(typst_string).unwrap_or_else(|| "none".to_string()),
        }),
        None => Value::Null,
    };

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
            "poster_font": opt_raw("poster_font"),
            "font": opt_raw("font"),
            "fontsize": cfg.values.get("fontsize").map(py_str).unwrap_or_default(),
            "toc_depth": cfg.values.get("toc_depth").and_then(Value::as_i64).unwrap_or(2),
            "pagebreak": opt_raw("pagebreak"),
        },
        "poster": poster_val,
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
    ctx.speaker_notes = c["speaker_notes"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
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

fn asset_mark(p: &Path) -> String {
    let word = if p.exists() {
        tr_text("OK", &[])
    } else {
        tr_text("MISSING", &[])
    };
    format!("  {word}   ")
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
        ctx.say(tr_tagged(
            "assets",
            "{n} missing — typesetting will fail as it is",
            &[("n", json!(miss))],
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
            "  {}",
            tr_text(
                "unresolved {ref} — not reachable from the output ({dir}/)",
                &[("ref", json!(r)), ("dir", json!(dir_name))],
            )
        ));
    }
    if !broken.is_empty() {
        ctx.say(tr_tagged(
            "assets",
            "{n} {n|reference points|references point} nowhere — typesetting will fail as it is",
            &[("n", json!(broken.len()))],
        ));
    }
}

fn is_word_or_hyphen(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_' || c == '-'
    } else {
        let mut buf = [0u8; 4];
        WORD_CHAR_RE.is_match(c.encode_utf8(&mut buf))
    }
}

fn count_cjk_uncommented(text: &str, suffix: &str) -> usize {
    let mark = if suffix == ".tex" { "%" } else { "//" };
    text.split('\n')
        .filter(|l| !l.trim_start_matches(is_py_ws).starts_with(mark) && md::has_cjk(l))
        .count()
}

fn check_cjk(
    typ: &str,
    ctx: &mut Ctx<'_>,
    table_suffix: &str,
    hint: &str,
    template_rels: &[&str],
    mut cache: Option<&mut cache::PreviewCache>,
) -> Result<(), BuildRefused> {
    let mut text = std::borrow::Cow::Borrowed(typ);
    for &rel in template_rels {
        let tpl = match cache.as_deref_mut() {
            Some(pc) => pc.read_template(rel, &ctx.cfg.root),
            None => templates::read_template(rel, Some(&ctx.cfg.root)),
        }
        .map_err(|_| BuildRefused("missing template for check_cjk"))?;
        let trimmed = tpl.trim_end_matches(is_py_ws);
        if !trimmed.is_empty() && text.contains(trimmed) {
            text = std::borrow::Cow::Owned(text.replace(trimmed, ""));
        }
    }
    let hit_count = count_cjk_uncommented(&text, table_suffix);

    let tdir = PathBuf::from(
        ctx.cfg
            .values
            .get("table_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let tbls = match cache {
        Some(pc) => pc.table_cjk(&tdir, table_suffix),
        None => {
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
                            std::borrow::Cow::Owned(
                                content.replace("\r\n", "\n").replace('\r', "\n"),
                            )
                        } else {
                            content
                        };
                        if count_cjk_uncommented(&norm, table_suffix) > 0 {
                            tbls.push(name.to_string());
                        }
                    }
                }
            }
            tbls.sort();
            tbls
        }
    };

    if hit_count > 0 || !tbls.is_empty() {
        ctx.say(tr_tagged(
            "CJK",
            "{lines} {lines|line|lines} of text / {files} table {files|file|files} — {hint}",
            &[
                ("lines", json!(hit_count)),
                ("files", json!(tbls.len())),
                ("hint", json!(hint)),
            ],
        ));
    }
    Ok(())
}

fn backend_check(
    typ: &str,
    ctx: &mut Ctx<'_>,
    cache: Option<&mut cache::PreviewCache>,
) -> Result<(), BuildRefused> {
    match ctx.backend.name.as_str() {
        "typst" => {
            let mut tables: Vec<String> = Vec::new();
            let mut figures: Vec<String> = Vec::new();
            let mut refs: Vec<String> = Vec::new();
            if typ.contains("image(\"") {
                for c in TYPST_IMAGE_FIG_RE.captures_iter(typ) {
                    figures.push(c[1].to_string());
                }
                for c in TYPST_IMAGE_REF_RE.captures_iter(typ) {
                    refs.push(c[1].to_string());
                }
            }
            if typ.contains("include \"") {
                for c in TYPST_INCLUDE_RAW_RE.captures_iter(typ) {
                    let m = c.get(0).unwrap();
                    if typ[..m.start()].chars().next_back().is_some_and(is_word_or_hyphen) {
                        continue;
                    }
                    let path = &c[1];
                    refs.push(path.to_string());
                    if let Some(tc) = TYPST_INCLUDE_TBL_TAIL_RE.captures(path) {
                        tables.push(tc[1].to_string());
                    }
                }
            }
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
                &tr_text(
                    "main.typ must set a CJK font (check it is installed with: octavo doctor)",
                    &[],
                ),
                &tpls,
                cache,
            )?;
        }
        "typst-slides" | "typst-slides-handout" => {
            let mut figures: Vec<String> = Vec::new();
            let mut refs: Vec<String> = Vec::new();
            if typ.contains("image(\"") {
                for c in TYPST_IMAGE_FIG_RE.captures_iter(typ) {
                    figures.push(c[1].to_string());
                }
                for c in TYPST_IMAGE_REF_RE.captures_iter(typ) {
                    refs.push(c[1].to_string());
                }
            }
            check_assets(ctx, Vec::new(), figures, refs);
            check_cjk(
                typ,
                ctx,
                ".typ",
                &tr_text(
                    "the CJK font in slides_font must be installed (check with: octavo doctor)",
                    &[],
                ),
                &["slides/typst-slides.typ", "typst/crossref.typ"],
                cache,
            )?;
            let level: usize = SLIDE_LEVEL_RE
                .captures(typ)
                .and_then(|c| c[1].parse().ok())
                .unwrap_or(1);
            let slides = typ
                .split('\n')
                .filter(|l| deck::heading_level(l) == Some(level))
                .count();
            ctx.say(tr_tagged(
                "slides",
                "{n} {n|slide|slides} (title and section slides not counted)",
                &[("n", json!(slides))],
            ));
        }
        "typst-notes" => {
            check_cjk(
                typ,
                ctx,
                ".typ",
                &tr_text(
                    "the CJK font in slides_font must be installed (check with: octavo doctor)",
                    &[],
                ),
                &["slides/typst-notes.typ", "typst/crossref.typ"],
                cache,
            )?;
        }
        "typst-poster" => {
            let mut tables: Vec<String> = Vec::new();
            let mut figures: Vec<String> = Vec::new();
            let mut refs: Vec<String> = Vec::new();
            if typ.contains("image(\"") {
                for c in TYPST_POSTER_FIG_RE.captures_iter(typ) {
                    figures.push(c[1].to_string());
                }
                for c in TYPST_IMAGE_REF_RE.captures_iter(typ) {
                    refs.push(c[1].to_string());
                }
            }
            if typ.contains("include \"") {
                for c in TYPST_INCLUDE_RAW_RE.captures_iter(typ) {
                    let m = c.get(0).unwrap();
                    if typ[..m.start()].chars().next_back().is_some_and(is_word_or_hyphen) {
                        continue;
                    }
                    let path = &c[1];
                    if let Some(tc) = TYPST_INCLUDE_TBL_TAIL_RE.captures(path) {
                        tables.push(tc[1].to_string());
                    }
                }
            }
            check_assets(ctx, tables, figures, refs);
            check_cjk(
                typ,
                ctx,
                ".typ",
                &tr_text(
                    "the CJK font in poster_font must be installed (check with: octavo doctor)",
                    &[],
                ),
                &["poster/typst-poster.typ", "typst/crossref.typ"],
                cache,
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

/// Compute and write `<out_path>.octavo-lines.json` after Typst typesetting fails, reusing the
/// session/citation/template state moved into `info.linemap` so `preprocess::session`, citeproc,
/// and template loading never run a second time. Removes any stale sidecar if mapping fails.
pub(crate) fn write_line_map_from_info(info: &mut CompileInfo) {
    let Some(mut st) = info.linemap.take() else {
        return;
    };
    let is_slides = config::backend_attrs(info.backend_name).is_some_and(|b| b.is_slides);

    let computed = (|| -> Option<(PathBuf, String, Vec<crate::linemap::LineEntry>)> {
        let mut raw = read_md(&st.src).ok()?;
        if st.line_marks && !info.appendix {
            raw = crate::syncmarks::insert(&raw);
        }
        if st.fixes_numbers && !info.appendix {
            raw = crossref::autolabel(&raw, st.envs.as_deref());
        }
        let mut marked_raw = if let Some(ref part) = info.doc.part
            && !info.appendix
        {
            let range = md::section_spans(&raw)
                .into_iter()
                .find(|(k, _, _, _)| k == part)
                .map(|(_, _, lo, hi)| (lo, hi));
            let marked = crate::linemap::insert_marks_in_range(&raw, true, is_slides, range)?;
            md::section_part(&marked, part)?
        } else {
            crate::linemap::insert_marks(&raw, false, is_slides)?
        };
        let src_dir = st.src.parent().unwrap_or_else(|| Path::new(""));
        marked_raw = md::rebase_links(&marked_raw, src_dir, &info.out_dir);

        st.prep_req["raw"] = Value::String(marked_raw);
        let prep_ans = preprocess::preprocess(&st.prep_req);
        let mut body = prep_ans["body"].as_str()?.to_string();

        if let Some(ref tail) = st.appended_refs
            && !REFS_DIV_RE.is_match(&body)
        {
            body = format!("{}{tail}", body.trim_end_matches('\n'));
        }

        if let Some(mut sr) = st.script_req {
            sr["body"] = Value::String(body);
            let ans = deck::deck(&sr);
            body = ans["text"].as_str()?.to_string();
        }
        if let Some(grid) = st.poster_grid {
            body = poster::final_markdown(&body, grid).ok()?.0;
        }

        let converted =
            mdconvert::run_with_cached_pieces(&body, &st.mdconvert_args, st.cite_pieces.as_deref())?;
        st.deck_req["text"] = Value::String(converted);
        let dans = deck::deck(&st.deck_req);
        let marked_text = dans["text"].as_str()?;

        let final_text = fs::read_to_string(&info.out_path).ok()?;
        let unmarked_precut = st.unmarked_precut_text.as_deref().unwrap_or(&final_text);
        let mut entries = crate::linemap::extract(unmarked_precut, marked_text)?;
        crate::linemap::shift_entries(&mut entries, &st.cut_ats);
        if entries.is_empty() {
            return None;
        }
        let abs_src = py_resolve(&st.src).ok()?;
        Some((abs_src, final_text, entries))
    })();

    if let Some((abs_src, final_text, entries)) = computed {
        crate::linemap::write_sidecar(&info.out_path, &abs_src, &final_text, &entries);
    } else {
        crate::linemap::remove_sidecar(&info.out_path);
    }
}

/// Write a line-map sidecar for a sibling `.typ` (`body.typ` or `appendix.typ`) when `main.typ`
/// fails to compile with an error inside that sibling file.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_line_map_for_sibling(
    base_cfg: &Config,
    doc: &Document,
    target: &str,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    offline: bool,
    today: &str,
    line_marks: bool,
) {
    if let Ok(mut prep) = build_typst_doc(
        base_cfg,
        doc,
        target,
        appendix,
        anonymous,
        citations,
        offline,
        today,
        line_marks,
        None,
    ) && let Some(ref mut info) = prep.info
    {
        write_line_map_from_info(info);
    }
}

// ---------------------------------------------------------------- build_typst

fn build_failed(report: Vec<String>) -> PreparedBuild {
    PreparedBuild {
        ok: false,
        outputs: Vec::new(),
        report,
        info: None,
        latex: None,
        needs: Vec::new(),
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
    if !RUST_BACKENDS.contains(&backend_name) {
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
        false,
        None,
    )?;
    Ok(BuildResult {
        ok: prep.ok,
        outputs: prep.outputs,
        report: prep.report,
    })
}

/// Where pandoc looks for pictures.
fn resource_path(ctx: &Ctx<'_>) -> [String; 2] {
    let figures = ctx.cfg.values.get("figure_dir").and_then(Value::as_str).unwrap_or("");
    let sep = if cfg!(windows) { ";" } else { ":" };
    let dirs = format!("{}{sep}{}{sep}{figures}", ctx.out_dir.display(), ctx.cfg.root.display());
    ["--resource-path".to_string(), dirs]
}

/// An output named as before the decks had a mark in their names is removed: it would confuse.
fn remove_old_names(ctx: &Ctx<'_>, out_stem: &str) {
    if ctx.standalone() && out_stem != ctx.doc_name {
        for ext in [ctx.backend.ext.as_str(), ".pdf"] {
            let legacy = ctx.out_dir.join(format!("{}{ext}", ctx.doc_name));
            if legacy.is_file() {
                let _ = fs::remove_file(&legacy);
            }
        }
    }
}

/// The abstract's citation arguments: no reference list there.
fn abstract_citations(
    ctx: &Ctx<'_>,
    use_citeproc: bool,
    lua_filter: Option<&Path>,
    doc_src_text: Option<&str>,
) -> Result<Result<Vec<String>, String>, BuildRefused> {
    if !use_citeproc {
        return Ok(Ok(Vec::new()));
    }
    let cfg = ctx.cfg;
    let plain = templates::find_template("citations/citeproc.lua", Some(&cfg.root))
        .ok_or(BuildRefused("missing citations/citeproc.lua template"))?;
    let mut args = match mdconvert::citeproc_args(
        Path::new(cfg.values.get("bib_file").and_then(Value::as_str).unwrap_or("")),
        ctx.csl.as_deref(),
        cfg.values.get("csl_locale").and_then(Value::as_str),
        None,
        cfg.values.get("link_citations").is_some_and(py_truthy),
        true,
        lua_filter,
        None,
        Some(plain.as_path()),
    ) {
        Ok(a) => a,
        Err(e) => return Ok(Err(e)),
    };
    if lua_filter.is_some() {
        args.extend(templates::ja_form_meta_args(cfg).map_err(|_| BuildRefused("ja_form_meta_args failed"))?);
    }
    args.extend(citation_name_args(cfg, ctx.doc, ctx.backend, ctx, &[], doc_src_text)?);
    Ok(Ok(args))
}

/// A paper's words and characters, counted with the values in place.
fn length_report(ctx: &mut Ctx<'_>, src: &Path) -> Result<(), BuildRefused> {
    if ctx.doc.profile != "paper" || ctx.appendix {
        return Ok(());
    }
    let raw_src = read_md(src).map_err(|_| BuildRefused("unreadable manuscript for length"))?;
    let val_cfg = values_cfg(ctx.cfg).map_err(|_| BuildRefused("invalid values_cfg"))?;
    let (subbed, _) = prep_values::substitute(&raw_src, &ctx.values, &val_cfg, None);
    let counted = md::drop_math_macros(&md::drop_references(&subbed));
    let (excl, incl) = md::word_count(&counted);
    let chars = md::char_count(&counted);
    ctx.say(tr_tagged(
        "length",
        "words (without/with tables): {excl} / {incl}   characters (without spaces): {chars}",
        &[
            ("excl", json!(comma_usize(excl))),
            ("incl", json!(comma_usize(incl))),
            ("chars", json!(comma_usize(chars))),
        ],
    ));
    Ok(())
}

/// The second half of a build for LaTeX, Beamer and Word: pandoc and what follows it.
#[allow(clippy::too_many_arguments)]
fn through_pandoc(
    mut ctx: Ctx<'_>,
    body: &str,
    abstract_text: &str,
    cite_args: &[String],
    east_asian: bool,
    src: &Path,
    out_path: &Path,
    abstract_cites: impl Fn(&Ctx<'_>) -> Result<Result<Vec<String>, String>, BuildRefused>,
) -> Result<PreparedBuild, BuildRefused> {
    let stopped = |e: &dyn std::fmt::Display| Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    let backend = ctx.backend;
    let input = mdconvert::input_format(east_asian, pandoc_out::input_extras(&backend.name));
    let mut own = vec!["-f".to_string(), input];
    own.extend(pandoc_out::pandoc_args(&mut ctx)?);
    let mut args = own.clone();
    args.extend_from_slice(cite_args);
    if ctx.backend.name == "docx" {
        // what the citations needed (paths of this machine among it) must not go into the file's properties
        args.extend(["--lua-filter".to_string(), pandoc_out::clean_meta(&ctx)?]);
    }
    if ctx.shift_headings != 0 {
        args.push(format!("--shift-heading-level-by={}", ctx.shift_headings));
    }
    args.extend(resource_path(&ctx));
    remove_old_names(&ctx, &out_path.file_stem().unwrap_or_default().to_string_lossy());

    if backend.binary {
        if let Err(e) = mdconvert::pandoc_file(body, &args, out_path, &ctx.out_dir) {
            return stopped(&e);
        }
    } else {
        let text = match mdconvert::pandoc_text(body, &args, &ctx.out_dir, false) {
            Ok(t) => pandoc_out::finish(&ctx, &t),
            Err(e) => return stopped(&e),
        };
        if let Err(e) = put_text(out_path, &text) {
            return stopped(&e);
        }
        pandoc_out::check(&text, &mut ctx)?;
    }
    let mut outputs = vec![out_path.to_path_buf()];
    ctx.say(format!("{} {}", tag("wrote"), out_path.display()));
    match pandoc_out::write_parts(&ctx)? {
        Ok(parts) => outputs.extend(parts),
        Err(e) => return stopped(&e),
    }

    if backend.wants_abstract_file && !ctx.appendix && !(abstract_text.is_empty() && ctx.standalone()) {
        let p = ctx.out_dir.join(format!("abstract{}", backend.ext));
        let mut text = String::new();
        if !abstract_text.is_empty() {
            match abstract_cites(&ctx)? {
                Ok(cites) => own.extend(cites),
                Err(e) => return stopped(&e),
            }
            text = pandoc_out::abstract_text(&ctx, abstract_text, &own);
        }
        if let Err(e) = fs::write(&p, &text) {
            return stopped(&e);
        }
        if !text.is_empty() {
            ctx.say(format!("{} {}", tag("abstract"), p.display()));
        }
        outputs.push(p);
    }
    length_report(&mut ctx, src)?;
    let latex = pandoc_out::latex(&ctx, out_path);
    Ok(PreparedBuild { ok: true, outputs, report: ctx.report, info: None, latex, needs: Vec::new() })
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
    line_marks: bool,
    mut cache: Option<&mut cache::PreviewCache>,
) -> Result<PreparedBuild, BuildRefused> {
    let timing = std::env::var_os("OCTAVO_PREVIEW_TIMES").is_some();
    let t_start = timing.then(std::time::Instant::now);
    let backend_name = config::backend_of(target).ok_or(BuildRefused("unknown target"))?;
    let backend = config::backend_attrs(backend_name).ok_or(BuildRefused("unknown backend"))?;
    let by_pandoc = backend.pandoc_to != "typst";
    // Without pandoc there is nothing to say of the manuscript yet (`needs`: it can be fetched)
    let pandoc_missing = |want: &[u32], why: &str| {
        mdconvert::pandoc_require(want, why).err().map(|e| PreparedBuild {
            needs: vec!["pandoc"],
            ..build_failed(vec![format!("{} {e}", tag("stopped"))])
        })
    };
    if by_pandoc {
        let (a, b) = backend.min_pandoc;
        let what = json!(tr_text(&backend.label, &[]));
        if let Some(failed) = pandoc_missing(&[a, b], &tr_text("needed to write {what}", &[("what", what)])) {
            return Ok(failed);
        }
    }

    let src = if appendix {
        match doc.appendix.as_deref() {
            Some(p) if p.is_file() => p,
            other => {
                let shown = other
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "None".to_string());
                return Ok(build_failed(vec![tr_tagged(
                    "stopped",
                    "no manuscript at {path}",
                    &[("path", json!(shown))],
                )]));
            }
        }
    } else if doc.src.is_file() {
        doc.src.as_path()
    } else {
        return Ok(build_failed(vec![tr_tagged(
            "stopped",
            "no manuscript at {path}",
            &[("path", json!(doc.src.display().to_string()))],
        )]));
    };

    let doc_src_text = if doc.src.is_file() {
        Some(match cache.as_deref_mut() {
            Some(pc) => pc
                .read_md(&doc.src)
                .map_err(|_| BuildRefused("unreadable doc.src"))?,
            None => read_md(&doc.src).map_err(|_| BuildRefused("unreadable doc.src"))?,
        })
    } else {
        None
    };

    let cfg = match (cache.as_deref_mut(), doc_src_text.as_deref()) {
        (Some(pc), Some(txt)) => pc
            .for_document(base_cfg, doc, txt)
            .map_err(|_| BuildRefused("config::for_document refused"))?,
        _ => base_cfg
            .for_document_with_text(doc, doc_src_text.as_deref())
            .map_err(|_| BuildRefused("config::for_document refused"))?,
    };
    let out_dir = cfg
        .out_dir(backend_name, Some(doc))
        .map_err(|_| BuildRefused("out_dir failed"))?;
    // Validate poster layout settings before creating directories or writing files.
    let poster_layout = if backend.name == "typst-poster" {
        Some(poster::from_config(&cfg.values).ok_or(BuildRefused("invalid poster settings"))?)
    } else {
        None
    };
    if !out_dir.is_dir()
        && let Err(e) = fs::create_dir_all(&out_dir)
    {
        return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    }

    let t_for_doc = timing.then(std::time::Instant::now);
    let bib_path = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let (entries, sorted_entries) = match (&bib_path, cache.as_deref_mut()) {
        (Some(p), Some(pc)) => {
            let (e, k) = pc.bib(p);
            (e, Some(k))
        }
        (Some(p), None) => (Arc::new(bib::parse(p)), None),
        (None, _) => (Arc::new(bib::Entries::new()), Some(Arc::new(Vec::new()))),
    };
    let t_bib = timing.then(std::time::Instant::now);
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or(BuildRefused("missing values_dir"))?;
    let (loaded_values, val_warns, val_placeholders) = match cache.as_deref_mut() {
        Some(pc) => pc.values(Path::new(values_dir)),
        None => {
            let (v, w) = values::load(Path::new(values_dir));
            let p = values::placeholder_files(Path::new(values_dir));
            (v, w, p)
        }
    };
    let t_values = timing.then(std::time::Instant::now);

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
        sorted_entries,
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
        speaker_notes: Vec::new(),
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
        ctx.say(tr_tagged(
            "settings",
            "from the manuscript: {settings}",
            &[("settings", json!(pairs.join(", ")))],
        ));
    }
    let typos = match (cache.as_deref_mut(), doc_src_text.as_deref()) {
        (Some(pc), Some(txt)) => pc.doc_setting_typos(&doc.src, txt),
        (None, Some(txt)) => config::doc_setting_typos_text(txt),
        _ => config::doc_setting_typos(&doc.src),
    };
    for (wrote, key) in typos {
        ctx.say(tr_tagged(
            "settings",
            "{wrote} is not a setting and is ignored — did you mean {key}?",
            &[("wrote", json!(wrote)), ("key", json!(key))],
        ));
    }
    if anonymous {
        ctx.say(tr_tagged(
            "anonymous",
            "building with anything identifying hidden (::: {.no-anonymous} blocks and the title-block metadata)",
            &[],
        ));
    }
    for msg in val_warns {
        ctx.say(render_msg(&msg));
    }
    for f in val_placeholders {
        ctx.say(tr_tagged(
            "values][note",
            "{file} is still the starter values octavo wrote. The numbers in the text are fake (octavo analysis run makes them real)",
            &[("file", json!(f))],
        ));
    }

    if let Err(e) = sync_layout(&cfg, doc, &mut ctx) {
        return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    }
    let t_early = timing.then(std::time::Instant::now);
    // backend.prepare(ctx): no-op for typst, typst-slides, typst-slides-handout, typst-notes.

    let mut raw = if !appendix
        && let Some(ref txt) = doc_src_text
    {
        txt.clone()
    } else {
        match cache.as_deref_mut() {
            Some(pc) => pc.read_md(src).map_err(|_| BuildRefused("unreadable manuscript"))?,
            None => read_md(src).map_err(|_| BuildRefused("unreadable manuscript"))?,
        }
    };
    if line_marks && !appendix {
        // the preview's: where each line went, for following the cursor (nothing in the layout)
        raw = crate::syncmarks::insert(&raw);
    }

    let apx_text = if let Some(ref apx) = doc.appendix
        && apx.exists()
    {
        Some(match cache.as_deref_mut() {
            Some(pc) => pc.read_md(apx).map_err(|_| BuildRefused("unreadable doc.appendix"))?,
            None => read_md(apx).map_err(|_| BuildRefused("unreadable doc.appendix"))?,
        })
    } else {
        None
    };
    let mut macro_refs: Vec<&str> = Vec::new();
    if let Some(ref txt) = doc_src_text {
        macro_refs.push(txt.as_str());
    }
    if let Some(ref txt) = apx_text {
        macro_refs.push(txt.as_str());
    }
    ctx.math_macros = md::math_macros(&macro_refs);
    let t_read_md = timing.then(std::time::Instant::now);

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
        let value_has_restate = raw.contains("{{")
            && ctx.values.values().any(|v| {
                v.value.as_str().is_some_and(|s| {
                    s.contains("restate") || s.contains("list-of") || s.contains("octavo-restated")
                })
            });
        let need_sibling = doc.part.is_some()
            || doc.profile == "paper"
            || raw.contains("restate")
            || raw.contains("list-of")
            || raw.contains("octavo-restated")
            || value_has_restate;
        if need_sibling {
            sibling_crossrefs(&mut ctx).map_err(|_| BuildRefused("sibling_crossrefs failed"))?;
        }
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
                let masked = prep_values::mask_fences_only(&raw);
                md::lecture_slide_level(&masked)
            }));
            let src_name = src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Some(cut) = md::section_part(&raw, part) else {
                return Ok(build_failed(vec![tr_tagged(
                    "stopped",
                    "{file} has no session {part} (the `#` heading is gone, or its {#id} changed)",
                    &[("file", json!(src_name)), ("part", json!(part))],
                )]));
            };
            raw = cut;
            ctx.say(tr_tagged(
                "split",
                "building only session {part} of {file}",
                &[("part", json!(part)), ("file", json!(src_name))],
            ));
        }
        let src_dir = src.parent().unwrap_or_else(|| Path::new(""));
        raw = md::rebase_links(&raw, src_dir, &ctx.out_dir);
    }
    let t_session = timing.then(std::time::Instant::now);

    // ---- preprocess stage ------------------------------------------------
    let nocite_block = md::nocite_block(&raw);
    let mut prep_req =
        build_request(&ctx, &raw, today).map_err(|_| BuildRefused("build_request failed"))?;
    let t_prep_req = timing.then(std::time::Instant::now);
    let prep_ans = preprocess::preprocess(&prep_req);
    prep_req["raw"] = Value::Null;
    let (mut body, abstract_text) = apply_preprocess_answer(&mut ctx, &prep_ans)?;
    let t_prep = timing.then(std::time::Instant::now);

    // Prepare poster logos and QR SVG before any conversion or file writes so oversize QR
    // strings or malformed logo metadata refuse cleanly before touching disk.
    let mut poster_logos: Vec<String> = Vec::new();
    let mut poster_qr_file: Option<(String, String)> = None;
    if backend.name == "typst-poster" {
        let drop: HashSet<&str> = if ctx.anonymous {
            cfg.values
                .get("anonymous_drop_meta")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default()
        } else {
            HashSet::new()
        };
        let src_dir = doc.src.parent().unwrap_or(&cfg.root);
        poster_logos = poster::logo_paths(&ctx.meta, &drop, src_dir, &ctx.out_dir)?;
        poster_qr_file = poster::qr_svg(&ctx.meta, &ctx.doc_name)?;
    }

    // ---- CSL -------------------------------------------------------------
    let use_citeproc = citations
        && !(backend.name == "typst"
            && cfg.values.get("typst_citations").and_then(Value::as_str) == Some("native"));
    if !citations {
        ctx.say(tr_tagged(
            "bib",
            "--no-citations: leaving citations unresolved (for a draft)",
            &[],
        ));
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

    let mut appended_refs: Option<String> = None;
    if use_citeproc {
        if by_pandoc {
            let why = tr_text("needed for CSL citation processing (--citeproc)", &[]);
            if let Some(failed) = pandoc_missing(&[2, 11], &why) {
                return Ok(failed);
            }
            if !mdconvert::pandoc_at_least(&[2, 19, 1]) {
                return Err(BuildRefused("a pandoc without citeproc for Lua filters"));
            }
        }
        let csl_name = cfg.values.get("csl").and_then(Value::as_str);
        match templates::resolve_csl(csl_name, Some(&cfg.root), !offline) {
            Err(Refused) => {
                return Err(BuildRefused("CSL not found locally and would download"));
            }
            Ok(templates::CslOutcome::Error(msg)) => {
                return Ok(build_failed(vec![format!("{} {msg}", tag("stopped"))]));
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
        let start = preprocess::references_start(&backend.name, ctx.is_handout(), ctx.has_sessions);
        if let Some(ref rt) = ref_title
            && !suppress
            && (ctx.shift_headings < 0 || backend.places_bibliography || !start.is_empty())
            && cites
            && !REFS_DIV_RE.is_match(&body)
        {
            let hashes = "#".repeat((1 - ctx.shift_headings) as usize);
            let tail = format!("\n\n{start}{hashes} {rt} {{.unnumbered}}\n\n::: {{#refs}}\n:::\n");
            body = format!("{}{tail}", body.trim_end_matches('\n'));
            appended_refs = Some(tail);
            ref_title = None;
        }
        let cite_cache = match cache.as_deref_mut() {
            Some(pc) => pc.citation_cache(&cfg.root, &out_path, lua_filter.as_deref())?,
            None => citation_cache(&cfg.root, &out_path, lua_filter.as_deref())?,
        };
        cite_args = match mdconvert::citeproc_args(
            Path::new(bib_file_str),
            ctx.csl.as_deref(),
            csl_locale,
            ref_title.as_deref(),
            link_citations,
            suppress,
            lua_filter.as_deref(),
            Some(&cite_cache),
            None,
        ) {
            Ok(a) => a,
            Err(e) => {
                return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
            }
        };
        if lua_filter.is_some() {
            let ja_args = match cache.as_deref_mut() {
                Some(pc) => pc.ja_form_meta_args(&cfg),
                None => templates::ja_form_meta_args(&cfg),
            }
            .map_err(|_| BuildRefused("ja_form_meta_args failed"))?;
            cite_args.extend(ja_args);
        }
        cite_args.extend(citation_name_args(
            &cfg,
            doc,
            backend,
            &ctx,
            &sheet_keys,
            doc_src_text.as_deref(),
        )?);
        let bib_name = Path::new(bib_file_str)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let csl_desc = match &ctx.csl {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            None => tr_text("pandoc's default (chicago-author-date)", &[]),
        };
        let sup_tail = if suppress {
            format!(" {}", tr_text("(no bibliography list)", &[]))
        } else {
            String::new()
        };
        ctx.say(format!("{} {bib_name} + {csl_desc}{sup_tail}", tag("bib")));
    }
    let t_csl = timing.then(std::time::Instant::now);

    // ---- backend.final_markdown ------------------------------------------
    let mut script_req_saved: Option<Value> = None;
    if backend.name == "typst-notes" {
        let slides_attrs = config::backend_attrs("typst-slides")
            .ok_or(BuildRefused("missing typst-slides attrs"))?;
        let slides_stem = file_stem(slides_attrs, &ctx.doc_name, doc.part.as_deref());
        let deck_pdf = cfg
            .out_dir("typst-slides", Some(doc))
            .map_err(|_| BuildRefused("typst-slides out_dir failed"))?
            .join(format!("{slides_stem}.pdf"));
        let mut script_req = json!({
            "stage": "script",
            "body": body,
            "pages_name": format!("{}.notes.json", ctx.doc_name),
            "deck_shown": cfg.rel(&deck_pdf),
            "deck": relpath(&deck_pdf, &ctx.out_dir),
        });
        let script_ans = deck::deck(&script_req);
        script_req["body"] = Value::Null;
        for line in render_msg_array(&script_ans["report"]) {
            ctx.say(line);
        }
        body = script_ans["text"]
            .as_str()
            .map(str::to_string)
            .ok_or(BuildRefused("script stage missing text"))?;
        script_req_saved = Some(script_req);
    }
    if let Some(ref pl) = poster_layout {
        match poster::final_markdown(&body, pl.grid) {
            Ok((wrapped, cell_count)) => {
                body = wrapped;
                ctx.say(tr_tagged(
                    "poster",
                    "{n} {n|cell|cells} in a {cols}×{rows} grid",
                    &[
                        ("n", json!(cell_count)),
                        ("cols", json!(pl.grid.0)),
                        ("rows", json!(pl.grid.1)),
                    ],
                ));
            }
            Err(problem) => {
                return Ok(build_failed(vec![format!("{} {problem}", tag("stopped"))]));
            }
        }
    }

    // ---- conversion (mdconvert) ------------------------------------------
    let east_asian = cfg
        .values
        .get("east_asian_line_breaks")
        .is_some_and(py_truthy);
    if by_pandoc {
        return through_pandoc(ctx, &body, &abstract_text, &cite_args, east_asian, src, &out_path, |ctx| {
            abstract_citations(ctx, use_citeproc, lua_filter.as_deref(), doc_src_text.as_deref())
        });
    }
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
    args.extend(resource_path(&ctx));

    let out_stem = out_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    remove_old_names(&ctx, &out_stem);

    let store_path = out_path.with_file_name(format!(".{out_stem}.octavo-md2typst.json"));
    let mut conv = mdconvert::run_with_pieces_cached(&body, &args, &out_dir, Some(&store_path), cache.as_deref_mut());
    // What is not read here exactly as pandoc reads it goes through pandoc whole
    let (major, minor) = backend.min_pandoc;
    let what = json!(tr_text(&backend.label, &[]));
    let why = tr_text("needed to write {what}", &[("what", what)]);
    if matches!(conv, Ok(None)) {
        if let Some(failed) = pandoc_missing(&[major, minor], &why) {
            return Ok(failed);
        }
        conv = mdconvert::pandoc_text(&body, &args, &out_dir, false).map(|t| Some(mdconvert::Converted::whole(t)));
    }
    let conv = match conv {
        Ok(Some(c)) => c,
        Ok(None) => unreachable!("pandoc answers or fails"),
        Err(e) => {
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
        }
    };
    let converted = conv.typst;
    let cite_pieces = conv.pieces;
    let t_mdconv = timing.then(std::time::Instant::now);

    // ---- rust_finish (deck stage) + prepare_source + put_text ------------
    let mut deck_req = build_deck_request(
        &ctx,
        &converted,
        poster_layout.as_ref(),
        &poster_logos,
        poster_qr_file.as_ref().map(|(n, _)| n.as_str()),
        cache.as_deref_mut(),
    )?;
    let deck_ans = deck::deck(&deck_req);
    deck_req["text"] = Value::Null;
    for line in render_msg_array(&deck_ans["report"]) {
        ctx.say(line);
    }
    let mut text = deck_ans["text"]
        .as_str()
        .map(str::to_string)
        .ok_or(BuildRefused("deck stage missing text"))?;
    let t_deck = timing.then(std::time::Instant::now);

    let root_path = typst_root_path(&cfg, &ctx.out_dir)?;
    let root_arg = relpath(&root_path, &ctx.out_dir);
    let mut precut: Option<(Vec<String>, Vec<String>)> = None;
    let mut cut_ats: Vec<usize> = Vec::new();
    let mut unmarked_precut_text: Option<String> = None;
    if backend.is_slides {
        let cont = if ctx.lang() == "ja" {
            "（続き）"
        } else {
            " (cont.)"
        };
        let resolved_out =
            py_resolve(&out_path).map_err(|_| BuildRefused("resolve out_path"))?;
        let (cut_text, mut used, done, ats) =
            slidecuts::precut_text_with_ats(&resolved_out, &root_path, cont, &text);
        used.sort();
        used.dedup();
        precut = Some((used, done));
        if !ats.is_empty() {
            unmarked_precut_text = Some(text);
            cut_ats = ats;
        }
        text = cut_text;
    }
    let t_precut = timing.then(std::time::Instant::now);

    if let Some((ref qr_name, ref qr_content)) = poster_qr_file
        && let Err(e) = put_text(&out_dir.join(qr_name), qr_content)
    {
        return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    }
    if let Err(e) = put_text(&out_path, &text) {
        return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    }
    // Remove any stale sidecar now; a fresh sidecar is computed only if Typst typesetting fails.
    crate::linemap::remove_sidecar(&out_path);
    let t_write = timing.then(std::time::Instant::now);

    backend_check(&text, &mut ctx, cache)?;
    let t_check = timing.then(std::time::Instant::now);
    let mut outputs = vec![out_path.clone()];
    ctx.say(format!("{} {}", tag("wrote"), out_path.display()));

    // ---- paper parts -----------------------------------------------------
    if doc.profile == "paper" && !ctx.standalone() {
        ctx.counts = Some(paper_counts(&cfg, doc, &ctx)?);
        ctx.appendix_apart = appendix_apart(&cfg, doc, backend);
        if doc.appendix.is_none() && splits_appendix(&layout_text(doc, backend)) {
            let apx_file = out_dir.join(format!("appendix{}", backend.ext));
            if let Err(e) = fs::write(&apx_file, "") {
                return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
            }
            crate::linemap::remove_sidecar(&apx_file);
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
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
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
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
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
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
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
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
        }
        crate::linemap::remove_sidecar(&p);
        outputs.push(p);
    }
    if !abstract_text.is_empty() && backend.wants_abstract_file && !appendix {
        let mut ab_args = base_pandoc_args;
        ab_args.extend(match abstract_citations(&ctx, use_citeproc, lua_filter.as_deref(), doc_src_text.as_deref())? {
            Ok(a) => a,
            Err(e) => return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))])),
        });
        let ab_store = out_dir.join(".abstract.octavo-md2typst.json");
        let mut converted = mdconvert::run(&abstract_text, &ab_args, &out_dir, Some(&ab_store));
        if matches!(converted, Ok(None)) {
            if let Some(failed) = pandoc_missing(&[major, minor], &why) {
                return Ok(failed);
            }
            converted = mdconvert::pandoc_text(&abstract_text, &ab_args, &out_dir, true).map(Some);
        }
        let ab_raw = match converted {
            Ok(Some(s)) => {
                let mrefs: Vec<&str> = ctx.math_macros.iter().map(String::as_str).collect();
                md::drop_output_macros(&s, &mrefs)
            }
            Ok(None) | Err(_) => abstract_text.clone(),
        };
        let ab_clean = HYPERTARGET_RE.replace_all(&ab_raw, "$1\n");
        let p = out_dir.join(format!("abstract{}", backend.ext));
        if let Err(e) = fs::write(&p, format!("{}\n", py_strip(&ab_clean))) {
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
        }
        crate::linemap::remove_sidecar(&p);
        outputs.push(p.clone());
        ctx.say(format!("{} {}", tag("abstract"), p.display()));
    }

    length_report(&mut ctx, src)?;

    let standalone = ctx.standalone();
    let is_handout = ctx.is_handout();
    let lang = ctx.lang().to_string();
    let meta_title = ctx.meta.get("title").cloned();
    let fixes = fixes_numbers(doc, backend);
    let envs_for_linemap = if fixes && !appendix {
        ctx.envs().ok()
    } else {
        None
    };
    let linemap = Some(Box::new(LineMapState {
        src: src.to_path_buf(),
        line_marks,
        fixes_numbers: fixes,
        envs: envs_for_linemap,
        prep_req,
        appended_refs,
        script_req: script_req_saved,
        poster_grid: poster_layout.as_ref().map(|p| p.grid),
        mdconvert_args: args,
        cite_pieces,
        deck_req,
        cut_ats,
        unmarked_precut_text,
    }));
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
        speaker_notes: backend.writes_pdfpc.then_some(ctx.speaker_notes),
        linemap,
    };

    if timing {
        let ms = |a: Option<std::time::Instant>, b: Option<std::time::Instant>| -> f64 {
            match (a, b) {
                (Some(a), Some(b)) => (b - a).as_secs_f64() * 1000.0,
                _ => 0.0,
            }
        };
        let t_end = Some(std::time::Instant::now());
        eprintln!(
            "octavo build times: for_doc {:.2}, bib {:.2}, values {:.2}, early {:.2}, read_md {:.2}, session {:.2}, prep_req {:.2}, prep {:.2}, csl {:.2}, mdconv {:.2}, deck {:.2}, precut {:.2}, write {:.2}, check {:.2}, tail {:.2} (total {:.2} ms)",
            ms(t_start, t_for_doc),
            ms(t_for_doc, t_bib),
            ms(t_bib, t_values),
            ms(t_values, t_early),
            ms(t_early, t_read_md),
            ms(t_read_md, t_session),
            ms(t_session, t_prep_req),
            ms(t_prep_req, t_prep),
            ms(t_prep, t_csl),
            ms(t_csl, t_mdconv),
            ms(t_mdconv, t_deck),
            ms(t_deck, t_precut),
            ms(t_precut, t_write),
            ms(t_write, t_check),
            ms(t_check, t_end),
            ms(t_start, t_end),
        );
    }

    Ok(PreparedBuild {
        ok: true,
        outputs,
        report: ctx.report,
        info: Some(info),
        latex: None,
        needs: Vec::new(),
    })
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
        let typst = config::backend_attrs("typst").unwrap();
        assert!(!includes_appendix("// #include \"appendix.typ\"\n", typst));
        assert!(includes_appendix("#include \"appendix.typ\"\n", typst));
        let latex = config::backend_attrs("latex").unwrap();
        assert!(!includes_appendix("50\\% % \\input{appendix}\n", latex));
        assert!(includes_appendix("\\input{appendix.tex}\n", latex));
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
        // report lines follow the display language: the tag in it, the English text only in English
        let anon = format!("{} ", tag("anonymous"));
        assert!(handout.report.iter().any(|l| l.starts_with(&anon)));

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
        let script = if crate::i18n::language() == "en" {
            "[script] 1 note under the slides of ".to_string()
        } else {
            format!("{} ", tag("script"))
        };
        assert!(notes.report.iter().any(|l| l.starts_with(&script)));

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

        // Online: there is no such style to fetch (or no network), and the report says so
        let res = build_typst(&cfg, "handout", "typst", false, false, true, false, "2026-05-01")
            .expect("a style that cannot be fetched should not refuse");
        assert!(!res.ok && res.report[0].contains("definitely-not-a-cached-csl-xyz-999"));

        // Offline: returns ok=false with [stopped] message
        let res = build_typst(&cfg, "handout", "typst", false, false, true, true, "2026-05-01")
            .expect("offline missing CSL should return ok=false, not refuse");
        assert!(!res.ok);
        assert!(res.report[0].contains("definitely-not-a-cached-csl-xyz-999"));

        // Non-Typst refused; typst-poster builds natively
        assert!(build_typst(&cfg, "handout", "latex", false, false, false, true, "2026-05-01").is_err());
        let poster = build_typst(&cfg, "handout", "typst-poster", false, false, false, true, "2026-05-01")
            .expect("typst-poster should build natively");
        assert!(poster.ok);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn renders_report_messages_in_english_and_japanese() {
        let m_plural = json!({
            "tag": "conditional",
            "text": "dropped {n} {n|block that does|blocks that do} not belong in this output",
            "slots": {"n": 2},
        });
        assert_eq!(
            render_msg_value_in(&m_plural, "en"),
            "[conditional] dropped 2 blocks that do not belong in this output"
        );
        assert_eq!(
            render_msg_value_in(&m_plural, "ja"),
            "[条件付き] 用途に合わないブロック 2 個を落とした"
        );

        let m_fig = json!({
            "tag": "figure",
            "text": "{label} -> {path}",
            "slots": {"label": "fig-trend", "path": "../assets/figures/trend.pdf"},
        });
        assert_eq!(
            render_msg_value_in(&m_fig, "en"),
            "[figure] fig-trend -> ../assets/figures/trend.pdf"
        );
        assert_eq!(
            render_msg_value_in(&m_fig, "ja"),
            "[図] fig-trend -> ../assets/figures/trend.pdf"
        );

        let m_compound = json!({
            "tag": "values][warning",
            "text": "{name} is not in {dir}/ (left as it is)",
            "slots": {"name": "{{n_obs}}", "dir": "values"},
        });
        assert_eq!(
            render_msg_value_in(&m_compound, "en"),
            "[values][warning] {{n_obs}} is not in values/ (left as it is)"
        );
        assert_eq!(
            render_msg_value_in(&m_compound, "ja"),
            "[値][警告] {{n_obs}} が values/ にない（そのまま残した）"
        );
    }

    #[test]
    fn line_map_sidecars_only_on_typeset_failure_and_removed_on_success() {
        let dir = temp_dir("linemap-e2e");
        fs::write(
            dir.join("octavo.toml"),
            "lang = \"en\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        fs::write(dir.join("literature.bib"), "").unwrap();

        let fonts = std::sync::Arc::new(crate::typeset::fonts());
        let mut pstate = crate::preview::PreviewState::new(fonts);
        let opts = crate::preview::BuildOpts {
            anonymous: false,
            citations: false,
            offline: true,
        };

        // 1. Paper with raw typst (including blank lines), code block, math block, and appendix.md
        let paper_dir = dir.join("docs/paper");
        fs::create_dir_all(&paper_dir).unwrap();
        fs::write(
            paper_dir.join("main.typ"),
            "#include \"body.typ\"\n#include \"appendix.typ\"\n",
        )
        .unwrap();
        let paper_md_ok = "\
---
title: Paper
outputs: [pdf]
---

# Intro {#sec-intro}

First paragraph
on two lines.

```{=typst}
#let ok = 1
```

Last paragraph.
";
        let paper_md_err = "\
---
title: Paper
outputs: [pdf]
---

# Intro {#sec-intro}

First paragraph
on two lines.

```{=typst}
#let ok = 1


#nosuchfunc()
```

```python
code_line_1 = 1
code_line_2 = 2
```

$$
x + y = z
$$ {#eq-xyz}

Last paragraph.
";
        let apx_md_ok = "# Extra {#sec-extra}\n\nAppendix tail.\n";
        let apx_md_err = "\
# Extra {#sec-extra}

```{=typst}
#apx_nosuchfunc()
```

Appendix tail.
";
        let paper_src = paper_dir.join("paper.md");
        let apx_src = paper_dir.join("appendix.md");
        fs::write(&paper_src, paper_md_ok).unwrap();
        fs::write(&apx_src, apx_md_ok).unwrap();

        let cfg_path = dir.join("octavo.toml");
        let lookup = |typ_path: &Path, needle: &str, md: &str, expected_src: &Path| {
            let typ_bytes = fs::read(typ_path).unwrap();
            let typ_text = String::from_utf8(typ_bytes.clone()).unwrap();
            assert!(!typ_text.contains("/*ol:"));
            let side_path = crate::linemap::sidecar_path(typ_path);
            let side: Value = serde_json::from_str(&fs::read_to_string(&side_path).unwrap()).unwrap();
            assert_eq!(
                py_resolve(Path::new(side["source"].as_str().unwrap())).unwrap(),
                py_resolve(expected_src).unwrap()
            );
            assert_eq!(
                side["sha256"].as_str().unwrap(),
                crate::linemap::sha256_hex(&typ_bytes)
            );
            let t = typ_text
                .split('\n')
                .enumerate()
                .find_map(|(i, l)| l.contains(needle).then_some(i + 1))
                .unwrap_or_else(|| panic!("missing {needle:?} in {typ_text}"));
            let entries = side["lines"].as_array().unwrap();
            let start = entries
                .iter()
                .filter(|e| e[0].as_u64().unwrap() as usize <= t)
                .max_by_key(|e| e[0].as_u64().unwrap())
                .unwrap_or_else(|| panic!("no entry <= {t} in {entries:?}"));
            let md_line = start[1].as_u64().unwrap() as usize + (t - start[0].as_u64().unwrap() as usize);
            let got_md = md.split('\n').nth(md_line - 1).unwrap();
            assert!(
                got_md.contains(needle),
                "needle {needle:?} at typ line {t} mapped to md line {md_line} ({got_md:?})"
            );
        };

        // Successful build writes NO sidecar
        let base_cfg = config::load(Some(&cfg_path)).unwrap();
        let paper_doc = base_cfg.document("paper").unwrap();
        let r_apx_ok = crate::preview::build_and_compile_one(
            &mut pstate, &base_cfg, &paper_doc, "typst", true, false, false, opts, "2026-05-01",
        )
        .unwrap();
        assert!(r_apx_ok.ok);
        let apx_typ = r_apx_ok.outputs[0].clone();
        let r_ok = crate::preview::build_and_compile_one(
            &mut pstate, &base_cfg, &paper_doc, "typst", false, true, false, opts, "2026-05-01",
        )
        .unwrap();
        assert!(r_ok.ok);
        let body_typ = r_ok.outputs[0].clone();
        assert!(!crate::linemap::sidecar_path(&body_typ).exists());
        assert!(!crate::linemap::sidecar_path(&apx_typ).exists());

        // Failing body build writes exact sidecar
        fs::write(&paper_src, paper_md_err).unwrap();
        let r_err = crate::preview::build_and_compile_one(
            &mut pstate, &base_cfg, &paper_doc, "typst", false, true, false, opts, "2026-05-01",
        )
        .unwrap();
        assert!(!r_err.ok);
        lookup(&body_typ, "#let ok = 1", paper_md_err, &paper_src);
        lookup(&body_typ, "#nosuchfunc()", paper_md_err, &paper_src);
        lookup(&body_typ, "code_line_2 = 2", paper_md_err, &paper_src);
        lookup(&body_typ, "x + y = z", paper_md_err, &paper_src);
        lookup(&body_typ, "Last paragraph.", paper_md_err, &paper_src);

        // Preview mode failing build keeps /*o:N*/ and writes accurate sidecar
        let r_prev_err = crate::preview::build_and_compile_one(
            &mut pstate, &base_cfg, &paper_doc, "typst", false, true, true, opts, "2026-05-01",
        )
        .unwrap();
        assert!(!r_prev_err.ok);
        let prev_text = fs::read_to_string(&body_typ).unwrap();
        assert!(prev_text.contains("/*o:"));
        assert!(!prev_text.contains("/*ol:"));
        lookup(&body_typ, "#nosuchfunc()", paper_md_err, &paper_src);
        lookup(&body_typ, "Last paragraph.", paper_md_err, &paper_src);

        // Fixing the error removes the stale sidecar
        fs::write(&paper_src, paper_md_ok).unwrap();
        let r_fixed = crate::preview::build_and_compile_one(
            &mut pstate, &base_cfg, &paper_doc, "typst", false, true, false, opts, "2026-05-01",
        )
        .unwrap();
        assert!(r_fixed.ok);
        assert!(!crate::linemap::sidecar_path(&body_typ).exists());

        // Failing appendix build writes appendix sidecar pointing to appendix.md
        fs::write(&apx_src, apx_md_err).unwrap();
        let r_apx_err = crate::preview::build_and_compile_one(
            &mut pstate, &base_cfg, &paper_doc, "typst", true, true, false, opts, "2026-05-01",
        )
        .unwrap();
        assert!(!r_apx_err.ok);
        lookup(&apx_typ, "#apx_nosuchfunc()", apx_md_err, &apx_src);
        lookup(&apx_typ, "Appendix tail.", apx_md_err, &apx_src);

        // Failing build whose source contains literal `/*ol:` writes no sidecar (and removes stale)
        fs::write(&apx_src, "# Extra\n\nHas /*ol:1*/\n\n```{=typst}\n#bad()\n```\n").unwrap();
        let r_unmappable = crate::preview::build_and_compile_one(
            &mut pstate, &base_cfg, &paper_doc, "typst", true, true, false, opts, "2026-05-01",
        )
        .unwrap();
        assert!(!r_unmappable.ok);
        assert!(!crate::linemap::sidecar_path(&apx_typ).exists());

        // 2. Slides and speaker script (typst-slides + typst-notes) on error
        let talk_dir = dir.join("docs/talk");
        fs::create_dir_all(&talk_dir).unwrap();
        let talk_md = "\
---
title: Talk
outputs: [slides, script]
---

# First Slide

Slide bullet text.

```{=typst}
#slide_nosuchfunc()
```

::: notes
Speaker note line.
:::
";
        let talk_src = talk_dir.join("talk.md");
        fs::write(&talk_src, talk_md).unwrap();
        let base_cfg2 = config::load(Some(&cfg_path)).unwrap();
        let talk_doc = base_cfg2.document("talk").unwrap();

        let r_slides_err = crate::preview::build_and_compile_one(
            &mut pstate, &base_cfg2, &talk_doc, "typst-slides", false, true, false, opts, "2026-05-01",
        )
        .unwrap();
        assert!(!r_slides_err.ok);
        lookup(&r_slides_err.outputs[0], "Slide bullet text.", talk_md, &talk_src);
        lookup(&r_slides_err.outputs[0], "#slide_nosuchfunc()", talk_md, &talk_src);

        let talk_notes_err = "\
---
title: Talk
outputs: [slides, script]
---

# First Slide

Slide bullet text.

::: notes
Speaker note line.

```{=typst}
#note_nosuchfunc()
```
:::
";
        fs::write(&talk_src, talk_notes_err).unwrap();
        let r_notes_err = crate::preview::build_and_compile_one(
            &mut pstate, &base_cfg2, &talk_doc, "typst-notes", false, true, false, opts, "2026-05-01",
        )
        .unwrap();
        assert!(!r_notes_err.ok);
        lookup(&r_notes_err.outputs[0], "Speaker note line.", talk_notes_err, &talk_src);
        lookup(&r_notes_err.outputs[0], "#note_nosuchfunc()", talk_notes_err, &talk_src);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fonts_have_no_proportional_bizud_and_end_with_platform_fallbacks() {
        let mut names: Vec<String> = FONTS
            .iter()
            .flat_map(|(latin, cjk)| std::iter::once(*latin).chain(cjk.iter().copied()))
            .map(str::to_string)
            .collect();
        let re = Regex::new(r#""(BIZ [^"]+)""#).unwrap();
        for tmpl in [
            "paper/ja/main.typ",
            "paper/en/main.typ",
            "slides/typst-slides.typ",
            "slides/typst-notes.typ",
        ] {
            let text = templates::read_template(tmpl, None).unwrap();
            for cap in re.captures_iter(&text) {
                names.push(cap[1].to_string());
            }
        }
        assert!(names.iter().any(|n| n.starts_with("BIZ UD")));
        assert!(!names.iter().any(|n| n.starts_with("BIZ UDP")));

        assert!(font_expr("en", "sans").starts_with("(\"Inter\", "));
        assert!(font_expr("ja", "sans").contains("covers: \"latin-in-cjk\""));

        let mac: &[&str] = &["Hiragino Mincho ProN", "Hiragino Kaku Gothic ProN"];
        let win: &[&str] = &["Yu Mincho", "Yu Gothic"];
        for &(_, cjk) in FONTS {
            assert!(cjk.iter().any(|n| mac.contains(n)), "missing macOS fallback in {cjk:?}");
            assert!(cjk.iter().any(|n| win.contains(n)), "missing Windows fallback in {cjk:?}");
            let tail = &cjk[cjk.len() - 2..];
            assert!(
                tail.iter().all(|n| mac.contains(n) || win.contains(n)),
                "platform fallbacks must be at the end: {cjk:?}"
            );
        }
    }

    #[test]
    fn typst_notes_keeps_the_same_classes_as_slides() {
        let dir = temp_dir("notes-keep");
        fs::write(
            dir.join("octavo.toml"),
            "[documents.deck]\nsrc = \"deck.md\"\nprofile = \"slides\"\n\
             targets = [\"typst-slides\", \"typst-notes\"]\n",
        )
        .unwrap();
        fs::write(dir.join("deck.md"), "## Slide\n\nBody.\n").unwrap();
        let cfg = dir.join("octavo.toml");
        let classes = |target: &str| -> BTreeSet<String> {
            let reqs = requests(&cfg, "deck", target, false, false, false, true, "2026-05-01").unwrap();
            reqs[0].1["ctx"]["keep_classes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect()
        };
        let mut slides = classes("typst-slides");
        let mut notes = classes("typst-notes");
        slides.remove("typst-slides");
        notes.remove("typst-notes");
        notes.remove("script");
        assert_eq!(slides, notes);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn slide_bib_defaults_and_legacy_values() {
        let dir = temp_dir("slide-bib");
        fs::create_dir_all(dir.join("docs/notes")).unwrap();
        fs::create_dir_all(dir.join("docs/talk")).unwrap();
        fs::write(
            dir.join("octavo.toml"),
            "lang = \"ja\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/notes/notes.md"),
            "---\ntitle: Notes\noutputs: [pdf, slides]\nsessions: true\n---\n\n# One\n\nBody.\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/talk/talk.md"),
            "---\ntitle: Talk\noutputs: [slides]\n---\n\n## Slide\n\nBody.\n",
        )
        .unwrap();
        let cfg = config::load(Some(&dir.join("octavo.toml"))).unwrap();
        assert_eq!(slide_bib_mode(&cfg, &cfg.document("notes").unwrap()), "slide");
        assert_eq!(slide_bib_mode(&cfg, &cfg.document("talk").unwrap()), "off");
        assert_eq!(config::slide_bib(&json!(true)).as_deref(), Some("slide"));
        assert_eq!(config::slide_bib(&json!(false)).as_deref(), Some("off"));
        assert_eq!(config::slide_bib(&json!("both")).as_deref(), Some("both"));
        assert_eq!(config::slide_bib(&json!("none")).as_deref(), Some("off"));
        let _ = fs::remove_dir_all(&dir);
    }
}
