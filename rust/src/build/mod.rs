//! `octavo build`: from a project on disk to the files of its outputs. Here is what the parts share; each part is in a file of its own.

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

mod checks;
mod context;
mod layout;
mod lines;
mod paper;
mod paths;
mod report;
mod request;
mod typst;
#[cfg(test)]
mod tests;

use checks::*;
pub(crate) use context::*;
pub(crate) use layout::*;
pub(crate) use lines::*;
use paper::*;
pub(crate) use paths::*;
pub(crate) use report::*;
pub(crate) use request::*;
pub(crate) use typst::*;


