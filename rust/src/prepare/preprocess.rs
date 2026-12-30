//! Whole Markdown preprocessing (`octavo/build.py:preprocess`) for every output (LaTeX, Beamer and Word: `tex.rs`),
//! together with the backend hooks and context helpers it calls.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::{Captures, Regex};
use serde_json::{Map, Value, json};

use super::Msg;
use super::crossref::{
    self, Env, HEADING, IMAGE, Item, TABLE_CAPTION, appendix_heading, label_in, lines_outside_code,
};
use super::md;
use super::pdfpc;
use super::tex;
use super::theorems::{self, Block};
use super::values;

static H1_SEARCH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^# \S").unwrap());
static ISO_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{4})-(\d{1,2})-(\d{1,2})$").unwrap());
static FOOTNOTE_REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\^[^\]]+\]").unwrap());
static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#([\w.:-]+)").unwrap());
static REFS_DIV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{#refs\}").unwrap());

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

// ---------------------------------------------------------------- request types

struct SelectCfg {
    mark: String,
    keep_also: Vec<String>,
    key: String,
}

struct BackendCfg {
    name: String,
    is_slides: bool,
    keeps_notes: bool,
    notes_wrap: Option<(String, String)>,
    notes_mark: Option<String>,
    writes_pdfpc: bool,
    tidy_headings: bool,
    wants_abstract_file: bool,
    select: Option<SelectCfg>,
    figure_box: Option<String>,
    figure_ext: String,
    table_ext: String,
    uses_citeproc: bool,
    /// Beamer: the caption under a figure (`beamer_figure_captions`).
    figure_captions: bool,
}

impl BackendCfg {
    /// LaTeX, Beamer, Word: their forms are in `tex.rs`.
    fn is_typst(&self) -> bool {
        self.name.starts_with("typst")
    }
}

struct DocCfg {
    profile: String,
    derived: bool,
    part: Option<String>,
}

struct Cfg {
    meta: Map<String, Value>,
    lang: String,
    date_format: Option<String>,
    slide_deeper_headings: String,
    slides_numbering: bool,
    pagebreak: String,
    appendix_after_references: bool,
    typst_citations: String,
    reference_section_title: Option<String>,
    anonymous_drop_meta: Vec<String>,
    values_dir: String,
    value_thousands_sep: bool,
    value_float_format: String,
    figure_width: f64,
    root: PathBuf,
    figure_dir: PathBuf,
    table_dir: PathBuf,
    figure_files: HashSet<String>,
    table_files: HashSet<String>,
    table_src_dir: PathBuf,
    poscite_lang: Option<String>,
}

struct Ctx {
    doc_meta: Map<String, Value>,
    out_dir: PathBuf,
    out_dir_resolved: PathBuf,
    profile: String,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    values: BTreeMap<String, values::Value>,
    keep_classes: HashSet<String>,
    abstract_opt: bool,
    standalone: bool,
    is_handout: bool,
    numbering_mode: String,
    first_section: i64,
    section_start: i64,
    section_before: Option<i64>,
    crossref_section: Option<i64>,
    crossrefs: Vec<(String, Item)>,
    crossref_local: BTreeSet<String>,
    slide_level: Option<usize>,
    math_macros: Vec<String>,
    envs: Vec<(String, Env)>,
    theorem_blocks: Vec<Block>,
    poscite: HashMap<String, Option<String>>,
    cite_names: pdfpc::Names,
    // Mutable state updated by preprocess.
    meta: Map<String, Value>,
    has_sessions: bool,
    shift_headings: i32,
    has_inline_appendix: bool,
    report: Vec<Msg>,
}

impl Ctx {
    fn lang<'a>(&'a self, cfg: &'a Cfg) -> String {
        self.meta
            .get("lang_short")
            .filter(|v| py_truthy(v))
            .map(py_str)
            .unwrap_or_else(|| cfg.lang.clone())
    }

    fn rel(&self, p: &Path) -> String {
        relpath(&norm_path(p), &norm_path(&self.out_dir))
    }

    /// Resolve a figure link to this backend's extension (and language variant if present).
    fn figure_target(&self, path: &str, backend: &BackendCfg, cfg: &Cfg) -> String {
        let bare = if path.starts_with('<') && path.len() >= 2 {
            &path[1..path.len() - 1]
        } else {
            path
        };
        if bare.contains("://") || bare.starts_with("data:") || bare.starts_with('#') {
            return path.to_string();
        }
        let p = norm_path(&self.out_dir_resolved.join(bare));
        let fig_dir = norm_path(&cfg.figure_dir);
        if p.parent() != Some(fig_dir.as_path()) {
            return path.to_string();
        }
        let target = py_with_suffix(&p, &backend.figure_ext);
        let lang = self.lang(cfg);
        let target_name = target
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (stem, suffix) = split_stem_suffix(&target_name);
        let own_name = format!("{stem}.{lang}{suffix}");
        let chosen = if cfg.figure_files.contains(&own_name) {
            target.with_file_name(own_name)
        } else {
            target
        };
        self.rel(&chosen)
    }

    fn table_path(&self, name: &str, ext: Option<&str>, backend: &BackendCfg, cfg: &Cfg) -> PathBuf {
        let ext = ext.unwrap_or(&backend.table_ext);
        cfg.table_dir.join(format!("{name}{ext}"))
    }
}

impl Cfg {
    fn rel(&self, p: &Path) -> String {
        match p.strip_prefix(&self.root) {
            Ok(rel) => {
                if rel.as_os_str().is_empty() {
                    ".".to_string()
                } else {
                    rel.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/")
                }
            }
            Err(_) => p.to_string_lossy().into_owned(),
        }
    }
}

// ---------------------------------------------------------------- Python helpers

pub(crate) fn is_py_ws(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\x1c'..='\x1f')
}

pub(crate) fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_ws)
}

pub(crate) fn py_split_ws(s: &str) -> Vec<&str> {
    s.split(is_py_ws).filter(|t| !t.is_empty()).collect()
}

pub(crate) fn py_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n
            .as_i64()
            .map(|x| x != 0)
            .or_else(|| n.as_f64().map(|x| x != 0.0))
            .unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

pub(crate) fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Lexically normalize `.` and `..` without touching the filesystem.
fn norm_path(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(Component::Normal(_)) => {
                    parts.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => parts.push(Component::ParentDir),
            },
            c => parts.push(c),
        }
    }
    let mut out = PathBuf::new();
    for c in parts {
        out.push(c.as_os_str());
    }
    out
}

/// POSIX relative path from `base` to `target` (like Python `os.path.relpath`).
fn relpath(target: &Path, base: &Path) -> String {
    let t: Vec<_> = target.components().collect();
    let b: Vec<_> = base.components().collect();
    let common = t.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = Vec::new();
    for _ in common..b.len() {
        parts.push("..".to_string());
    }
    for comp in &t[common..] {
        parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// Split a filename into `(stem, suffix)` matching Python's `Path.stem` / `Path.suffix`.
fn split_stem_suffix(name: &str) -> (&str, &str) {
    if let Some(idx) = name.rfind('.')
        && idx > 0
        && idx < name.len() - 1
    {
        (&name[..idx], &name[idx..])
    } else {
        (name, "")
    }
}

/// Replace the final suffix of `path` with `suffix` (including leading `.`), as Python `Path.with_suffix`.
fn py_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (stem, _) = split_stem_suffix(&name);
    path.with_file_name(format!("{stem}{suffix}"))
}

/// A value of `ctx.values` as `octavo/prepare.py` sends it (the dataclass's fields).
fn parse_value_entry(key: &str, raw: &Value) -> values::Value {
    let s = |k: &str| raw.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    values::Value {
        name: raw.get("name").and_then(Value::as_str).unwrap_or(key).to_string(),
        value: raw.get("value").cloned().unwrap_or(Value::Null),
        fmt: s("fmt"),
        note: s("note"),
        source: s("source"),
    }
}

// ---------------------------------------------------------------- date & meta

/// Format title-block `date` (`today` / `now` / `YYYY-M-D`), leaving other strings unchanged.
fn display_date(value: &Value, fmt: Option<&str>, lang: &str, today: &str) -> String {
    let s = py_strip(&py_str(value)).to_string();
    let d = if s.eq_ignore_ascii_case("today") || s.eq_ignore_ascii_case("now") {
        match NaiveDate::parse_from_str(today, "%Y-%m-%d") {
            Ok(d) => d,
            Err(_) => return s,
        }
    } else {
        let Some(m) = ISO_DATE.captures(&s) else {
            return s;
        };
        let Ok(y) = m[1].parse::<i32>() else {
            return s;
        };
        let Ok(mo) = m[2].parse::<u32>() else {
            return s;
        };
        let Ok(da) = m[3].parse::<u32>() else {
            return s;
        };
        match NaiveDate::from_ymd_opt(y, mo, da) {
            Some(d) => d,
            None => return s,
        }
    };
    let default_fmt = if lang == "ja" {
        "%Y年%-m月%-d日"
    } else {
        "%B %-d, %Y"
    };
    let fmt = fmt.filter(|f| !f.is_empty()).unwrap_or(default_fmt);
    let expanded = fmt
        .replace("%-m", &chrono::Datelike::month(&d).to_string())
        .replace("%-d", &chrono::Datelike::day(&d).to_string())
        .replace("%B", MONTHS[(chrono::Datelike::month(&d) - 1) as usize]);
    d.format(&expanded).to_string()
}

/// Metadata passed to pandoc as a YAML block for standalone outputs (`build._pandoc_meta`).
fn pandoc_meta(cfg: &Cfg, ctx: &Ctx) -> Map<String, Value> {
    const KEYS: [&str; 9] = [
        "title",
        "subtitle",
        "author",
        "institute",
        "date",
        "keywords",
        "abstract",
        "description",
        "thanks",
    ];
    let drop: HashSet<&str> = if ctx.anonymous {
        cfg.anonymous_drop_meta.iter().map(String::as_str).collect()
    } else {
        HashSet::new()
    };
    let mut m = Map::new();
    for (k, v) in &ctx.meta {
        if KEYS.contains(&k.as_str()) && !drop.contains(k.as_str()) {
            m.insert(k.clone(), v.clone());
        }
    }
    let lang = ctx.lang(cfg);
    m.entry("lang".to_string()).or_insert_with(|| {
        Value::String(if lang == "ja" { "ja-JP" } else { "en-US" }.to_string())
    });
    m
}

// ---------------------------------------------------------------- Typst helpers & backend hooks

pub(crate) fn typst_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(crate) fn typst_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('#', "\\#")
        .replace('@', "\\@")
        .replace('<', "\\<")
        .replace('$', "\\$")
}

pub(crate) fn content_escape(s: &str) -> String {
    typst_escape(s).replace('[', "\\[").replace(']', "\\]")
}

/// A caption starting with line mark(s) (`` `/*o:N*/`{=typst} `` and/or `` `/*ol:N*/`{=typst} ``):
/// the marks as Typst comments, and the remaining caption text.
fn take_line_mark(mut alt: &str) -> (String, &str) {
    let mut marks = String::new();
    loop {
        let prefix = if alt.starts_with("`/*ol:") {
            Some(("`/*ol:", "/*ol:"))
        } else if alt.starts_with("`/*o:") {
            Some(("`/*o:", "/*o:"))
        } else {
            None
        };
        let Some((open, typ_open)) = prefix else { break };
        let rest = &alt[open.len()..];
        if let Some(end) = rest.find("*/`{=typst}")
            && !rest[..end].is_empty()
            && rest[..end].bytes().all(|b| b.is_ascii_digit())
        {
            marks.push_str(typ_open);
            marks.push_str(&rest[..end]);
            marks.push_str("*/");
            alt = &rest[end + "*/`{=typst}".len()..];
            continue;
        }
        break;
    }
    (marks, alt)
}

/// Put the line mark before the figure's image call (nothing if there is no mark).
fn with_mark(mark: &str, typst: String) -> String {
    if mark.is_empty() {
        return typst;
    }
    typst.replacen("image(\"", &format!("{mark}image(\""), 1)
}

fn fitted_figure(rel: &str, cap: &str, tail: &str) -> String {
    let c = typst_escape(cap);
    format!(
        "layout(size => {{\n  let used = measure(figure(box(width: 100%, height: 0pt), caption: [{c}]),\n                     width: size.width).height\n  [#figure(image(\"{rel}\", width: 100%, height: size.height - used, fit: \"contain\"),\n           caption: [{c}]){tail}]\n}})"
    )
}

fn missing_table(cfg: &Cfg, path: &Path, name: &str) -> Msg {
    let csv = cfg.rel(&cfg.table_src_dir.join(format!("{name}.csv")));
    Msg::new(
        Some("table"),
        "{path} is missing (octavo analysis run, or write {csv} and octavo build)",
        [("path", json!(cfg.rel(path))), ("csv", json!(csv))],
    )
}

fn fmt_ref(item: &Item, short: bool, backend: &BackendCfg, cfg: &Cfg, ctx: &Ctx) -> String {
    let lang = ctx.lang(cfg);
    if !backend.is_typst() {
        return tex::fmt_ref(&backend.name, item, short, &lang, &ctx.crossref_local);
    }
    if backend.name == "typst-notes" {
        return crossref::text_of(item, &lang, short);
    }
    if let Some(ref lab) = item.label
        && ctx.crossref_local.contains(lab)
    {
        let sup = if short { ", supplement: []" } else { "" };
        return format!("`#ref(<{lab}>{sup})`{{=typst}}");
    }
    crossref::text_of(item, &lang, short)
}

fn fmt_session(attrs: &BTreeMap<String, String>, backend: &BackendCfg, ctx: &Ctx) -> String {
    if !backend.is_typst() {
        return tex::fmt_session(&backend.name, ctx.standalone);
    }
    if !ctx.is_handout {
        return String::new();
    }
    let tt = match attrs.get("title").filter(|t| !t.is_empty()) {
        Some(t) => format!(", title: {}", typst_string(t)),
        None => String::new(),
    };
    let id = attrs.get("id").map(String::as_str).unwrap_or("");
    format!(
        "\n```{{=typst}}\n#octavo-session({}{tt})\n```\n",
        typst_string(id)
    )
}

fn fmt_pagebreak(backend: &BackendCfg) -> &'static str {
    if !backend.is_typst() {
        tex::fmt_pagebreak(&backend.name)
    } else if backend.is_slides {
        ""
    } else {
        "```{=typst}\n#pagebreak()\n```"
    }
}

fn fmt_poscite(key: &str, backend: &BackendCfg, cfg: &Cfg, ctx: &mut Ctx) -> String {
    if !backend.uses_citeproc {
        return format!(
            "`#cite(<{key}>, form: \"author\")'s (#cite(<{key}>, form: \"year\"))`{{=typst}}"
        );
    }
    let lang = cfg
        .poscite_lang
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| ctx.lang(cfg));
    match ctx.poscite.get(key).and_then(|v| v.as_deref()) {
        None => {
            ctx.report.push(Msg::new(
                Some("warning"),
                r"\poscite{{{key}}}: no such key in the .bib",
                [("key", json!(key))],
            ));
            format!("[-@{key}]")
        }
        Some(who) => {
            if lang == "ja" {
                format!("{who}[-@{key}]")
            } else {
                format!("{who} [-@{key}]")
            }
        }
    }
}

fn fmt_figure(
    m: &Captures<'_>,
    label: Option<&str>,
    note: bool,
    backend: &BackendCfg,
    cfg: &Cfg,
    ctx: &mut Ctx,
) -> String {
    let alt = m.name("alt").map_or("", |x| x.as_str());
    let path_arg = m.name("path").map_or("", |x| x.as_str());
    if matches!(backend.name.as_str(), "typst" | "latex" | "docx") {
        let mut attr = py_strip(m.name("attr").map_or("", |x| x.as_str())).to_string();
        if !attr.contains("width=") {
            let w = (cfg.figure_width * 100.0) as i64;
            attr = py_strip(&format!("{attr} width={w}%")).to_string();
        }
        let path = ctx.figure_target(path_arg, backend, cfg);
        let display_label = label
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let s: String = take_line_mark(alt).1.chars().take(30).collect();
                (!s.is_empty()).then_some(s)
            })
            .unwrap_or_else(|| "-".to_string());
        ctx.report.push(Msg::new(
            Some("figure"),
            "{label} -> {path}",
            [("label", json!(display_label)), ("path", json!(path))],
        ));
        let title = m.name("title").map_or("", |x| x.as_str());
        return format!("![{alt}]({path}{title}){{{attr}}}");
    }

    if backend.name == "beamer" {
        let rel = ctx.figure_target(path_arg, backend, cfg);
        let cap = py_split_ws(alt).join(" ");
        let shown = label.filter(|l| !l.is_empty()).map(str::to_string).unwrap_or_else(|| {
            if cap.is_empty() { "-".into() } else { cap.chars().take(30).collect() }
        });
        ctx.report.push(Msg::new(
            Some("figure"),
            "{label} -> {rel}",
            [("label", json!(shown)), ("rel", json!(rel))],
        ));
        return tex::beamer_figure(&rel, &cap, label, backend.figure_captions);
    }

    // TypstSlidesBackend.fmt_figure (used by typst-slides, typst-slides-handout, typst-notes, typst-poster).
    let rel = ctx.figure_target(path_arg, backend, cfg);
    // the preview's line mark (`syncmarks`) goes before the image call, not into the caption's text
    let (mark, alt) = take_line_mark(alt);
    let stripped = FOOTNOTE_REF.replace_all(alt, "");
    let cap = py_split_ws(&stripped).join(" ");
    let display_label = label
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let s: String = cap.chars().take(30).collect();
            (!s.is_empty()).then_some(s)
        })
        .unwrap_or_else(|| "-".to_string());
    ctx.report.push(Msg::new(
        Some("figure"),
        "{label} -> {rel}",
        [("label", json!(display_label)), ("rel", json!(rel))],
    ));
    let tail = label
        .filter(|l| !l.is_empty())
        .map(|l| format!(" <{l}>"))
        .unwrap_or_default();
    let fig_box = backend.figure_box.as_deref().unwrap_or("height: 1fr");
    if note && fig_box == "height: 1fr" {
        if cap.is_empty() && label.is_none_or(str::is_empty) {
            return with_mark(&mark, format!(
                "\n```{{=typst}}\n#block(width: 100%, height: h, align(center + horizon,\n  image(\"{rel}\", width: 100%, height: 100%, fit: \"contain\")))\n```\n"
            ));
        }
        return with_mark(&mark, format!(
            "\n```{{=typst}}\n#block(width: 100%, height: h, {})\n```\n",
            fitted_figure(&rel, &cap, &tail)
        ));
    }
    let img = format!(
        "block(width: 100%, {fig_box}, align(center + horizon,\n  image(\"{rel}\", width: 100%, height: 100%, fit: \"contain\")))"
    );
    if cap.is_empty() && label.is_none_or(str::is_empty) {
        return with_mark(&mark, format!("\n```{{=typst}}\n#{img}\n```\n"));
    }
    if fig_box == "height: 1fr" {
        return with_mark(&mark, format!(
            "\n```{{=typst}}\n#block(width: 100%, height: 1fr, {})\n```\n",
            fitted_figure(&rel, &cap, &tail)
        ));
    }
    with_mark(&mark, format!(
        "\n```{{=typst}}\n#figure(\n  {img},\n  caption: [{}],\n){tail}\n```\n",
        typst_escape(&cap)
    ))
}

fn fmt_figure_note(part: &str, kind: &str, backend: &BackendCfg) -> String {
    if !backend.is_typst() {
        return tex::fmt_figure_note(&backend.name, part);
    }
    let raw = if backend.figure_box.as_deref() == Some("height: 1fr") {
        if kind == "tbl" {
            match part {
                "open" => "#octavo-figure-group(size: 0.62em)[",
                "middle" => "][",
                "close" => "]",
                _ => "",
            }
        } else {
            match part {
                "open" => "#octavo-figure-group(size: 0.62em, h => [",
                "middle" => "])[",
                "close" => "]",
                _ => "",
            }
        }
    } else {
        match part {
            "open" => "#octavo-figure-group[",
            "middle" => "][",
            "close" => "]",
            _ => "",
        }
    };
    format!("\n```{{=typst}}\n{raw}\n```\n")
}

fn fmt_external_table(
    name: &str,
    caption: &str,
    label: &str,
    backend: &BackendCfg,
    cfg: &Cfg,
    ctx: &mut Ctx,
) -> String {
    let p = ctx.table_path(name, None, backend, cfg);
    let fname = format!("{name}{}", backend.table_ext);
    if backend.name == "docx" {
        // Word reads neither .typ nor .tex: the Markdown version becomes a table of the text
        let Ok(text) = std::fs::read_to_string(&p) else {
            ctx.report.push(missing_table(cfg, &p, name));
            return format!("**[{name}.md ?]**\n\n: {caption} {{#{label}}}");
        };
        ctx.report.push(Msg::new(
            Some("table"),
            "{label} -> {rel}",
            [("label", json!(label)), ("rel", json!(cfg.rel(&p)))],
        ));
        let text = text.replace("\r\n", "\n");
        return format!("{}\n\n: {caption} {{#{label}}}", py_strip(&text));
    }
    if !backend.is_typst() {
        let beamer = backend.name == "beamer";
        if !beamer && !cfg.table_files.contains(&fname) {
            ctx.report.push(missing_table(cfg, &p, name));
        }
        let rel = ctx.rel(&p);
        let rel = rel.strip_suffix(&backend.table_ext).unwrap_or(&rel);
        ctx.report.push(Msg::new(
            Some("table"),
            "{label} -> {rel}",
            [
                ("label", json!(label)),
                ("rel", json!(format!("\\{}{{{rel}}}", if beamer { "input" } else { "inputtable" }))),
            ],
        ));
        return tex::table(&backend.name, name, rel, caption, label);
    }
    if !cfg.table_files.contains(&fname) {
        ctx.report.push(missing_table(cfg, &p, name));
    }
    let rel = ctx.rel(&p);
    ctx.report.push(Msg::new(
        Some("table"),
        "{label} -> #include \"{rel}\"",
        [("label", json!(label)), ("rel", json!(rel))],
    ));
    format!(
        "\n```{{=typst}}\n#figure(\n  include \"{rel}\",\n  caption: [{}],\n  kind: table,\n) <{label}>\n```\n",
        typst_escape(caption)
    )
}

fn fmt_appendix_start(backend: &BackendCfg, cfg: &Cfg, ctx: &Ctx) -> String {
    // lecture notes begin each session on a new page; the appendix has none, so its sections do
    let each = ctx.is_handout && ctx.has_sessions && cfg.pagebreak == "session";
    if !backend.is_typst() {
        return tex::fmt_appendix_start(&backend.name, ctx.standalone, each);
    }
    let brk = if ctx.is_handout {
        "#pagebreak(weak: true)\n"
    } else {
        ""
    };
    let bare = backend.is_slides && !cfg.slides_numbering;
    let mut opts = Vec::new();
    if bare {
        opts.push("heading-numbering: none");
    }
    if ctx.standalone && !ctx.is_handout {
        opts.push("page-numbers: false");
    }
    let show = if opts.is_empty() {
        "octavo-appendix".to_string()
    } else {
        format!("octavo-appendix.with({})", opts.join(", "))
    };
    format!("\n```{{=typst}}\n{brk}#show: {show}\n```\n")
}

/// Before each section (`#`) of the appendix: a new page, and the mark `octavo extract` cuts it by. (Here
/// and not in `handout.typ`: a lecture may carry a copy of that.)
fn fmt_appendix_section(key: &str, title: &str, backend: &BackendCfg, cfg: &Cfg, ctx: &Ctx) -> String {
    if !backend.is_typst() || !ctx.is_handout || cfg.pagebreak.is_empty() {
        return String::new();
    }
    let mark = if key.is_empty() {
        String::new()
    } else {
        format!(
            "#context {{ let pn = here().page-numbering(); [#metadata((key: {}, title: {}, page: here().page(), shown: if pn == none {{ none }} else {{ numbering(pn, ..counter(page).get()) }})) <octavo-appendix-section>] }}\n",
            typst_string(key),
            typst_string(title)
        )
    };
    format!("\n```{{=typst}}\n#pagebreak(weak: true)\n{mark}```\n")
}

fn fmt_theorem(
    env: &Env,
    item: Option<&Item>,
    title: &str,
    body: &str,
    lang: &str,
) -> String {
    let kind_name = env
        .counter
        .as_deref()
        .filter(|c| !c.is_empty())
        .unwrap_or(&env.name);
    let mut args = vec![
        format!("\"{kind_name}\""),
        format!("[{}]", content_escape(&env.word)),
        format!("lang: \"{lang}\""),
    ];
    if !title.is_empty() {
        args.push(format!("title: [{}]", content_escape(title)));
    }
    if env.counter.as_deref().is_none_or(str::is_empty) {
        args.push("numbered: false".to_string());
    }
    let lab = item
        .and_then(|it| it.label.as_deref())
        .filter(|l| !l.is_empty())
        .map(|l| format!(" <{l}>"))
        .unwrap_or_default();
    format!(
        "```{{=typst}}\n#octavo-theorem({})[\n```\n\n{}\n\n```{{=typst}}\n]{lab}\n```",
        args.join(", "),
        body.trim_matches('\n')
    )
}

fn fmt_restate(
    env: &Env,
    item: Option<&Item>,
    title: &str,
    body: &str,
    short: bool,
    lang: &str,
    crossref_local: &BTreeSet<String>,
) -> String {
    let mut args = vec![
        format!("word: [{}]", content_escape(&env.word)),
        format!("lang: \"{lang}\""),
    ];
    if let Some(it) = item {
        if let Some(ref lab) = it.label
            && !lab.is_empty()
            && crossref_local.contains(lab)
        {
            args.push(format!("target: <{lab}>"));
        }
        args.push(format!("number: \"{}\"", it.number));
    }
    if !title.is_empty() {
        args.push(format!("title: [{}]", content_escape(title)));
    }
    if short {
        args.push("short: true".to_string());
        return format!("```{{=typst}}\n#octavo-restate({})[]\n```", args.join(", "));
    }
    format!(
        "```{{=typst}}\n#octavo-restate({})[\n```\n\n{}\n\n```{{=typst}}\n]\n```",
        args.join(", "),
        body.trim_matches('\n')
    )
}

// ---------------------------------------------------------------- preprocess pipeline

fn select_marked_step(
    doc: &DocCfg,
    backend: &BackendCfg,
    ctx: &mut Ctx,
    body: &str,
) -> String {
    let Some(ref sel) = backend.select else {
        return body.to_string();
    };
    if doc.part.is_none() {
        let keep: HashSet<&str> = ctx.keep_classes.iter().map(String::as_str).collect();
        let whole = md::filter_divs(body, &keep, backend.keeps_notes, None, None, None);
        let whole_nums = crossref::number(
            &whole,
            &ctx.numbering_mode,
            false,
            None,
            None,
            ctx.first_section,
            Some(&ctx.envs),
        );
        // Merge `{**whole_labels, **ctx.crossrefs}` preserving Python dict order.
        let mut merged = whole_nums.labels_ordered();
        for (k, v) in std::mem::take(&mut ctx.crossrefs) {
            if let Some(existing) = merged.iter_mut().find(|(ek, _)| ek == &k) {
                existing.1 = v;
            } else {
                merged.push((k, v));
            }
        }
        ctx.crossrefs = merged;
    }
    let keep_also: Vec<&str> = sel.keep_also.iter().map(String::as_str).collect();
    let picked = md::select_marked(body, &sel.mark, &keep_also);
    ctx.report.push(Msg::new(
        Some("select"),
        "only the parts marked .{mark} ({key}: marked)",
        [("mark", json!(sel.mark)), ("key", json!(sel.key))],
    ));
    picked
}

fn references_before_appendix(
    body: &str,
    heading: &Captures<'_>,
    backend: &BackendCfg,
    cfg: &Cfg,
    ctx: &Ctx,
) -> String {
    if !(ctx.is_handout && cfg.appendix_after_references) {
        return String::new();
    }
    if !ctx.citations || (backend.name == "typst" && cfg.typst_citations == "native") {
        return String::new();
    }
    if REFS_DIV.is_match(body) {
        return String::new();
    }
    let kinds_owned = crossref::kinds_of(Some(&ctx.envs));
    let kinds: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
    let has_cites = !md::cited_keys(body, Some(&kinds)).is_empty()
        || ctx.meta.get("nocite").is_some_and(py_truthy);
    if !has_cites {
        return String::new();
    }
    let title = cfg
        .reference_section_title
        .as_deref()
        .unwrap_or("None");
    let hash = heading.name("hash").map_or("", |m| m.as_str());
    let start = references_start(&backend.name, ctx.is_handout, ctx.has_sessions);
    format!("{start}{hash} {title} {{.unnumbered}}\n\n::: {{#refs}}\n:::\n\n")
}

/// `fmt_references_start`: lecture notes start each session on a new page, and so the reference list.
/// Weak: no empty page when the last session ended with a full one.
pub(crate) fn references_start(backend: &str, is_handout: bool, has_sessions: bool) -> &'static str {
    if backend == "typst" && is_handout && has_sessions {
        "```{=typst}\n#pagebreak(weak: true)\n```\n\n"
    } else {
        ""
    }
}

fn apply_crossrefs(
    body: &str,
    backend: &BackendCfg,
    cfg: &Cfg,
    ctx: &mut Ctx,
) -> (String, HashMap<String, Item>) {
    let top = if ctx.crossref_section.is_some() {
        1
    } else {
        crossref::top_level(body)
    };
    let nums = crossref::number(
        body,
        &ctx.numbering_mode,
        ctx.appendix,
        Some(top),
        ctx.section_before,
        ctx.section_start,
        Some(&ctx.envs),
    );
    for lab in nums.duplicates() {
        ctx.report.push(Msg::new(
            Some("crossref"),
            "the label {label} is used twice",
            [("label", json!(format!("#{lab}")))],
        ));
    }
    let here = nums.labels_ordered();
    for (lab, _) in &here {
        ctx.crossref_local.insert(lab.clone());
    }
    let mut known: HashMap<String, Item> = ctx.crossrefs.iter().cloned().collect();
    for (lab, it) in here {
        known.insert(lab, it);
    }

    let body = if backend.name == "docx" {
        // Word does not count (`numbers_itself` is false): the numbers go in as text
        let slides = ctx.profile == "slides";
        let lang = ctx.lang(cfg);
        let mut lines: Vec<String> = body.split('\n').map(str::to_string).collect();
        for it in &nums.items {
            lines[it.line] = tex::number_in_text(&lines[it.line], it, slides, &lang);
        }
        let mut tag = |lab: &str| known.get(lab).map_or_else(String::new, |it| format!("({})", it.number));
        crossref::label_equations(&lines.join("\n"), Some(&mut tag))
    } else {
        crossref::label_equations(body, None)
    };
    let kinds_owned = crossref::kinds_of(Some(&ctx.envs));
    let kinds: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
    let mut ref_report = Vec::new();
    let body = crossref::replace_references(
        &body,
        &known,
        |it, short| fmt_ref(it, short, backend, cfg, ctx),
        Some(&mut ref_report),
        Some(&kinds),
    );
    ctx.report.extend(ref_report);

    let mut lines: Vec<String> = body.split('\n').map(str::to_string).collect();
    let external: HashMap<usize, &Item> = nums
        .items
        .iter()
        .filter(|it| it.external)
        .map(|it| (it.line, it))
        .collect();
    let line_refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (groups, stray) = crossref::figure_notes(&line_refs);
    for i in stray {
        ctx.report.push(Msg::new(
            Some("figure"),
            "line {n}: ::: {.figure-note} is not right after a figure or table, so it is set as a plain paragraph",
            [("n", json!(i + 1))],
        ));
    }
    let noted: HashSet<usize> = groups
        .iter()
        .filter(|g| g.3 == "fig")
        .map(|g| g.0)
        .collect();
    let mut appendix_started = ctx.appendix;
    for (i, line) in lines_outside_code(&body) {
        let s = py_strip(&line);
        if s.starts_with("![")
            && let Some(m) = IMAGE.captures(s)
        {
            let lab = label_in(m.name("attr").map(|a| a.as_str()), Some("fig"));
            lines[i] = fmt_figure(&m, lab.as_deref(), noted.contains(&i), backend, cfg, ctx);
            continue;
        }
        if let Some(it) = external.get(&i) {
            let cap = TABLE_CAPTION
                .captures(s)
                .and_then(|c| c.name("cap"))
                .map_or("", |m| m.as_str());
            let lab = it.label.as_deref().unwrap_or("");
            let name = lab.strip_prefix("tbl-").unwrap_or(lab);
            lines[i] = fmt_external_table(name, cap, lab, backend, cfg, ctx);
            continue;
        }
        if !appendix_started
            && line.starts_with('#')
            && line.contains(".appendix")
            && let Some(h) = HEADING.captures(&line)
            && appendix_heading(h.name("attr").map(|a| a.as_str()))
        {
            appendix_started = true;
            ctx.has_inline_appendix = true;
            let refs = references_before_appendix(&body, &h, backend, cfg, ctx);
            let app = fmt_appendix_start(backend, cfg, ctx);
            lines[i] = format!("{refs}{app}\n{}", lines[i]);
        }
        if appendix_started
            && !ctx.appendix
            && line.starts_with('#')
            && let Some(h) = HEADING.captures(&line)
            && h["hash"].len() == top
        {
            // its name when cut out: `{#report}` if it has one, else A, B, …
            let own = h.name("attr").and_then(|a| ID.captures(a.as_str())).map(|c| c[1].to_string());
            let number = || {
                nums.items.iter().find(|it| it.line == i && it.kind == "sec" && it.level == 1).map(|it| it.number.clone())
            };
            let key = own.map(|k| k.strip_prefix("sec-").unwrap_or(&k).to_string()).or_else(number).unwrap_or_default();
            let before = fmt_appendix_section(&key, py_strip(&h["title"]), backend, cfg, ctx);
            if !before.is_empty() {
                let at = lines[i].len() - line.len(); // after what begins the appendix
                lines[i] = format!("{}{before}\n{line}", &lines[i][..at]);
            }
        }
    }
    for (start, open, close, kind) in groups {
        lines[close] = fmt_figure_note("close", kind, backend);
        lines[open] = fmt_figure_note("middle", kind, backend);
        let head = fmt_figure_note("open", kind, backend);
        if !head.is_empty() {
            lines[start] = format!("{head}\n{}", lines[start]);
        }
    }

    let env_names: HashSet<&str> = ctx.envs.iter().map(|(k, _)| k.as_str()).collect();
    let items_by_line: HashMap<usize, &Item> = nums
        .items
        .iter()
        .filter(|it| env_names.contains(it.kind.as_str()))
        .map(|it| (it.line, it))
        .collect();
    let lang = ctx.lang(cfg);
    let local_ref = &ctx.crossref_local;
    let lines = theorems::render(
        lines,
        &items_by_line,
        &ctx.theorem_blocks,
        &ctx.envs,
        |env, item, title, body| {
            if !backend.is_typst() {
                return tex::fmt_theorem(&backend.name, env, item, title, body, &lang);
            }
            fmt_theorem(env, item, title, body, &lang)
        },
        |env, item, title, body, short| {
            if !backend.is_typst() {
                return tex::fmt_restate(&backend.name, env, item, title, body, short, &lang, local_ref);
            }
            fmt_restate(env, item, title, body, short, &lang, local_ref)
        },
    );
    (lines.join("\n"), known)
}

// ---------------------------------------------------------------- request parsing & entry point

fn parse_request(req: &Value) -> (String, String, BackendCfg, DocCfg, Cfg, Ctx) {
    let raw = req["raw"].as_str().unwrap_or("").to_string();
    let today = req["today"].as_str().unwrap_or("").to_string();

    let b = &req["backend"];
    let notes_wrap = b["notes_wrap"].as_array().and_then(|a| {
        (a.len() == 2).then(|| {
            (
                a[0].as_str().unwrap_or("").to_string(),
                a[1].as_str().unwrap_or("").to_string(),
            )
        })
    });
    let select = b["select"].as_object().map(|o| SelectCfg {
        mark: o["mark"].as_str().unwrap_or("").to_string(),
        keep_also: o["keep_also"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        key: o["key"].as_str().unwrap_or("").to_string(),
    });
    let backend = BackendCfg {
        name: b["name"].as_str().unwrap_or("typst").to_string(),
        is_slides: b["is_slides"].as_bool().unwrap_or(false),
        keeps_notes: b["keeps_notes"].as_bool().unwrap_or(false),
        notes_wrap,
        notes_mark: b["notes_mark"].as_str().map(str::to_string),
        writes_pdfpc: b["writes_pdfpc"].as_bool().unwrap_or(false),
        tidy_headings: b["tidy_headings"].as_bool().unwrap_or(true),
        wants_abstract_file: b["wants_abstract_file"].as_bool().unwrap_or(false),
        select,
        figure_box: b["figure_box"].as_str().map(str::to_string),
        figure_ext: b["figure_ext"].as_str().unwrap_or(".pdf").to_string(),
        table_ext: b["table_ext"].as_str().unwrap_or(".typ").to_string(),
        uses_citeproc: b["uses_citeproc"].as_bool().unwrap_or(true),
        figure_captions: b["figure_captions"].as_bool().unwrap_or(false),
    };

    let d = &req["doc"];
    let doc = DocCfg {
        profile: d["profile"].as_str().unwrap_or("paper").to_string(),
        derived: d["derived"].as_bool().unwrap_or(false),
        part: d["part"].as_str().map(str::to_string),
    };

    let c = &req["cfg"];
    let str_set = |v: &Value| -> HashSet<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let str_vec = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let cfg = Cfg {
        meta: c["meta"].as_object().cloned().unwrap_or_default(),
        lang: c["lang"].as_str().unwrap_or("ja").to_string(),
        date_format: c["date_format"].as_str().map(str::to_string),
        slide_deeper_headings: c["slide_deeper_headings"]
            .as_str()
            .unwrap_or("subheading")
            .to_string(),
        slides_numbering: c["slides_numbering"].as_bool().unwrap_or(false),
        // null: no page breaks; an older Python does not send it
        pagebreak: c.get("pagebreak").map_or("session", |v| v.as_str().unwrap_or("")).to_string(),
        appendix_after_references: c["appendix_after_references"].as_bool().unwrap_or(true),
        typst_citations: c["typst_citations"].as_str().unwrap_or("csl").to_string(),
        reference_section_title: c["reference_section_title"].as_str().map(str::to_string),
        anonymous_drop_meta: str_vec(&c["anonymous_drop_meta"]),
        values_dir: c["values_dir"].as_str().unwrap_or("").to_string(),
        value_thousands_sep: c["value_thousands_sep"].as_bool().unwrap_or(true),
        value_float_format: c["value_float_format"]
            .as_str()
            .unwrap_or(".3f")
            .to_string(),
        figure_width: c["figure_width"].as_f64().unwrap_or(1.0),
        root: PathBuf::from(c["root"].as_str().unwrap_or("")),
        figure_dir: PathBuf::from(c["figure_dir"].as_str().unwrap_or("")),
        table_dir: PathBuf::from(c["table_dir"].as_str().unwrap_or("")),
        figure_files: str_set(&c["figure_files"]),
        table_files: str_set(&c["table_files"]),
        table_src_dir: PathBuf::from(c["table_src_dir"].as_str().unwrap_or("")),
        poscite_lang: c.get("poscite_lang").and_then(Value::as_str).map(str::to_string),
    };

    let x = &req["ctx"];
    let mut vals = BTreeMap::new();
    if let Some(map) = x["values"].as_object() {
        for (k, v) in map {
            vals.insert(k.clone(), parse_value_entry(k, v));
        }
    }
    let mut crossrefs = Vec::new();
    if let Some(map) = x["crossrefs"].as_object() {
        for (k, v) in map {
            if let Ok(item) = serde_json::from_value::<Item>(v.clone()) {
                crossrefs.push((k.clone(), item));
            }
        }
    }
    let crossref_local: BTreeSet<String> = x["crossref_local"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let envs: Vec<(String, Env)> = x["envs"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|pair| {
                    let arr = pair.as_array()?;
                    let k = arr.first()?.as_str()?.to_string();
                    let env: Env = serde_json::from_value(arr.get(1)?.clone()).ok()?;
                    Some((k, env))
                })
                .collect()
        })
        .unwrap_or_default();
    let theorem_blocks: Vec<Block> = x["theorem_blocks"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| serde_json::from_value::<Block>(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let mut poscite = HashMap::new();
    if let Some(map) = x["poscite"].as_object() {
        for (k, v) in map {
            poscite.insert(k.clone(), v.as_str().map(str::to_string));
        }
    }

    let mut cite_names = pdfpc::Names::new();
    if let Some(map) = x["cite_names"].as_object() {
        for (k, v) in map {
            let part = |i: usize| v[i].as_str().unwrap_or("").to_string();
            cite_names.insert(k.clone(), (part(0), part(1), part(2)));
        }
    }

    let ctx = Ctx {
        doc_meta: x["doc_meta"].as_object().cloned().unwrap_or_default(),
        out_dir: PathBuf::from(x["out_dir"].as_str().unwrap_or("")),
        out_dir_resolved: PathBuf::from(x["out_dir_resolved"].as_str().unwrap_or("")),
        profile: x["profile"].as_str().unwrap_or("paper").to_string(),
        appendix: x["appendix"].as_bool().unwrap_or(false),
        anonymous: x["anonymous"].as_bool().unwrap_or(false),
        citations: x["citations"].as_bool().unwrap_or(true),
        values: vals,
        keep_classes: str_set(&x["keep_classes"]),
        abstract_opt: x["abstract"].as_bool().unwrap_or(false),
        standalone: x["standalone"].as_bool().unwrap_or(false),
        is_handout: x["is_handout"].as_bool().unwrap_or(false),
        numbering_mode: x["numbering_mode"]
            .as_str()
            .unwrap_or("section")
            .to_string(),
        first_section: x["first_section"].as_i64().unwrap_or(1),
        section_start: x["section_start"].as_i64().unwrap_or(1),
        section_before: x["section_before"].as_i64(),
        crossref_section: x["crossref_section"].as_i64(),
        crossrefs,
        crossref_local,
        slide_level: x["slide_level"].as_u64().map(|n| n as usize),
        math_macros: str_vec(&x["math_macros"]),
        envs,
        theorem_blocks,
        poscite,
        cite_names,
        meta: Map::new(),
        has_sessions: false,
        shift_headings: -1,
        has_inline_appendix: false,
        report: Vec::new(),
    };

    (raw, today, backend, doc, cfg, ctx)
}

/// Run the full Markdown preprocessing pipeline (`octavo/build.py:preprocess`) for Typst backends.
pub fn preprocess(req: &Value) -> Value {
    let (raw, today, backend, doc, cfg, mut ctx) = parse_request(req);

    let (front, body) = md::split_front_matter(&raw);
    let val_cfg = values::Config {
        values_dir: PathBuf::from(&cfg.values_dir),
        value_thousands_sep: cfg.value_thousands_sep,
        value_float_format: cfg.value_float_format.clone(),
    };
    let (body, _) = values::substitute(&body, &ctx.values, &val_cfg, Some(&mut ctx.report));
    let body = md::keep_atx_headings(&body);

    let mut meta = cfg.meta.clone();
    for (k, v) in &ctx.doc_meta {
        meta.insert(k.clone(), v.clone());
    }
    for (k, v) in front {
        meta.insert(k, v);
    }
    if let Some(lang_val) = meta.get("lang") {
        let short: String = py_str(lang_val).chars().take(2).collect();
        meta.insert("lang_short".to_string(), Value::String(short));
    }
    ctx.meta = meta;
    if let Some(date_val) = ctx.meta.get("date").filter(|v| py_truthy(v)).cloned() {
        let lang = ctx.lang(&cfg);
        let formatted = display_date(&date_val, cfg.date_format.as_deref(), &lang, &today);
        ctx.meta
            .insert("date".to_string(), Value::String(formatted));
    }

    let body = md::drop_references(&body);
    let mut body = md::drop_math_macros(&body);
    let macros = ctx.math_macros.join("\n");

    let mut abstract_text = String::new();
    if ctx.abstract_opt {
        let (ab, rest) = md::split_abstract(&body);
        body = rest;
        if !py_strip(&md::strip_comments(&ab)).is_empty() {
            abstract_text = ab;
        }
    }
    if doc.profile == "paper" && !doc.derived {
        body = md::strip_title_block(&body);
    }

    if backend.is_slides && backend.is_typst() {
        let level = ctx.slide_level.filter(|&l| l != 0).unwrap_or_else(|| {
            let keep: HashSet<&str> = ctx.keep_classes.iter().map(String::as_str).collect();
            md::deck_slide_level(&md::filter_divs(&body, &keep, false, None, None, None))
        });
        body = md::mark_empty_sections(&body, level);
    }
    body = select_marked_step(&doc, &backend, &mut ctx, &body);
    let keep_refs: HashSet<&str> = ctx.keep_classes.iter().map(String::as_str).collect();
    let said =
        if backend.writes_pdfpc { pdfpc::raw_notes(&body, &keep_refs) } else { Vec::new() };
    let notes_wrap = backend
        .notes_wrap
        .as_ref()
        .map(|(a, b)| (a.as_str(), b.as_str()));
    body = md::filter_divs(
        &body,
        &keep_refs,
        backend.keeps_notes,
        notes_wrap,
        backend.notes_mark.as_deref(),
        Some(&mut ctx.report),
    );
    if backend.is_slides && cfg.slide_deeper_headings == "slide" {
        let level = ctx.slide_level.filter(|&l| l != 0).unwrap_or_else(|| {
            let masked = values::mask_fences_only(&body);
            md::deck_slide_level(&masked)
        });
        body = md::deeper_headings_to_slides(&body, level);
    }
    let lang = ctx.lang(&cfg);
    body = md::slide_marks(&body, backend.is_slides, &lang, ctx.slide_level);
    body = md::page_breaks(&body, fmt_pagebreak(&backend));
    if md::has_session_markers(&body) {
        ctx.has_sessions = true;
        body = md::replace_session_markers(&body, |a| fmt_session(a, &backend, &ctx));
    }
    body = theorems::expand(&body, &ctx.theorem_blocks, &ctx.envs, Some(&mut ctx.report));
    body = md::replace_poscite(&body, |k| fmt_poscite(k, &backend, &cfg, &mut ctx));
    if matches!(doc.profile.as_str(), "paper" | "handout") && backend.tidy_headings {
        body = md::tidy_headings(&body);
    }
    let (mut body, known) = apply_crossrefs(&body, &backend, &cfg, &mut ctx);
    let speaker_notes: Vec<String> = if said.is_empty() {
        Vec::new()
    } else {
        let kinds_owned = crossref::kinds_of(Some(&ctx.envs));
        let kinds: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
        said.iter().map(|n| pdfpc::readable(n, &known, &ctx.cite_names, &lang, &kinds)).collect()
    };
    if !abstract_text.is_empty() {
        let kinds_owned = crossref::kinds_of(Some(&ctx.envs));
        let kinds: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
        let mut ab_report = Vec::new();
        abstract_text = crossref::replace_references(
            &abstract_text,
            &known,
            |it, short| fmt_ref(it, short, &backend, &cfg, &ctx),
            Some(&mut ab_report),
            Some(&kinds),
        );
        ctx.report.extend(ab_report);
    }

    ctx.shift_headings = if H1_SEARCH.is_match(&body) { 0 } else { -1 };

    if !abstract_text.is_empty()
        && !backend.wants_abstract_file
        && ctx.standalone
        && backend.select.is_none()
    {
        let head = if lang == "ja" { "要旨" } else { "Abstract" };
        let lead = if ctx.shift_headings == 0 { "#" } else { "##" };
        body = format!("{lead} {head} {{.unnumbered}}\n\n{abstract_text}\n\n{body}");
    }

    if !macros.is_empty() {
        body = format!("{macros}\n\n{body}");
        if !abstract_text.is_empty() {
            abstract_text = format!("{macros}\n\n{abstract_text}");
        }
    }
    if ctx.standalone {
        let pmeta = pandoc_meta(&cfg, &ctx);
        body = format!("{}{body}", md::to_yaml_block(&pmeta));
    }
    let nocite = md::nocite_block(&raw);
    if !nocite.is_empty() {
        body = format!("{}{nocite}", body.trim_end_matches('\n'));
    }

    let mut crossrefs_map = Map::new();
    for (k, item) in ctx.crossrefs {
        crossrefs_map.insert(k, serde_json::to_value(item).unwrap());
    }
    let crossref_local: Vec<String> = ctx.crossref_local.into_iter().collect();

    json!({
        "body": body,
        "abstract": abstract_text,
        "ctx": {
            "meta": ctx.meta,
            "has_sessions": ctx.has_sessions,
            "crossrefs": crossrefs_map,
            "crossref_local": crossref_local,
            "shift_headings": ctx.shift_headings,
            "has_inline_appendix": ctx.has_inline_appendix,
            "speaker_notes": speaker_notes,
        },
        "report": ctx.report,
    })
}

/// CLI entry point for `octavo prepare`: read request JSON on stdin, write answer JSON to stdout.
/// The session stage (`stage: session`, `prepare.session_request`): what `build._build_one` does
/// to a deck's whole manuscript before `preprocess` — the labels of the other sessions and the
/// theorem blocks (`sibling_crossrefs`), the handout's numbers (`handout_numbers`), the slide
/// level, the session cut out (`md.section_part`) and the links rebased. Answer: `{raw, ctx,
/// report}`, or `{refused: true}` for what it does not do (a paper with an appendix), or
/// `{ok: false, report}` when there is no such session.
pub fn session(req: &Value) -> Value {
    let (whole, _today, backend, doc, cfg, mut ctx) = parse_request(req);
    let s = &req["session"];
    if s["paper_appendix"].as_bool().unwrap_or(false) {
        return json!({"refused": true});
    }
    let src_dir = PathBuf::from(s["src_dir"].as_str().unwrap_or(""));
    let src_name = s["src_name"].as_str().unwrap_or("");
    let val_cfg = values::Config {
        values_dir: PathBuf::from(&cfg.values_dir),
        value_thousands_sep: cfg.value_thousands_sep,
        value_float_format: cfg.value_float_format.clone(),
    };
    let keep: HashSet<&str> = ctx.keep_classes.iter().map(String::as_str).collect();
    let prepared = |text: &str| {
        let body = match md::front_matter_end(text) {
            Some(end) => &text[end..],
            None => text,
        };
        let mut body = md::drop_math_macros(&md::drop_references(body));
        if ctx.abstract_opt {
            body = md::split_abstract(&body).1;
        }
        if doc.profile == "paper" && !doc.derived {
            body = md::strip_title_block(&body);
        }
        let body = md::rebase_links(&body, &src_dir, &ctx.out_dir);
        let (body, _) = values::substitute(&body, &ctx.values, &val_cfg, None);
        md::filter_divs(&body, &keep, backend.keeps_notes, None, None, None)
    };
    let mode = ctx.numbering_mode.clone();
    let first = ctx.first_section;
    let mut crossrefs: Vec<(String, Item)> = Vec::new();
    let mut preset = 0i64;
    let mut section: Option<i64> = None;
    let text = prepared(&whole);
    if let Some(part) = &doc.part {
        let (before, own) = md::session_start_sections(&whole, part);
        if own {
            // the session's deck has a `#` of its own: count from the `#`s before it
            preset = before as i64;
        } else if before > 0 {
            // a session without `#`: the section it is in, fixed
            section = Some(before as i64 + first - 1);
        }
        crossrefs = crossref::number(&text, &mode, false, None, None, first, Some(&ctx.envs)).labels_ordered();
    }
    let blocks = theorems::collect(&[(text, false)], &ctx.envs, &mode, first);
    let mut raw = whole.clone();
    let mut fixed: Map<String, Value> = Map::new();
    if s["fixes_numbers"].as_bool().unwrap_or(false) {
        // the deck's numbers are the handout's
        raw = crossref::autolabel(&raw, Some(&ctx.envs));
        let body = match md::front_matter_end(&whole) {
            Some(end) => &whole[end..],
            None => whole.as_str(),
        };
        let body = crossref::autolabel(&md::drop_math_macros(&md::drop_references(body)), Some(&ctx.envs));
        let mut hk: HashSet<&str> = ["print", "doc", "typst", "pdf", doc.profile.as_str()].into();
        if ctx.anonymous {
            hk.insert("anonymous");
        }
        let body = md::filter_divs(&body, &hk, false, None, None, None);
        let numbering = s["handout_numbering"].as_str().unwrap_or("section");
        for (lab, it) in crossref::number(&body, numbering, false, None, None, first, Some(&ctx.envs)).labels_ordered() {
            fixed.insert(lab.clone(), Value::String(it.number.clone()));
            match crossrefs.iter_mut().find(|(k, _)| *k == lab) {
                Some(e) => e.1 = it,
                None => crossrefs.push((lab, it)),
            }
        }
    }
    let cfg_level = s["cfg_slide_level"].as_u64().filter(|&n| n != 0).map(|n| n as usize);
    let mut slide_level = if backend.is_slides { cfg_level } else { None };
    if let Some(part) = &doc.part {
        // the slide level is found over the whole notes, before they are cut into sessions
        slide_level = Some(cfg_level.unwrap_or_else(|| md::lecture_slide_level(&values::mask_fences_only(&raw))));
        let Some(cut) = md::section_part(&raw, part) else {
            let m = Msg::new(
                Some("stopped"),
                "{file} has no session {part} (the `#` heading is gone, or its {#id} changed)",
                [("file", json!(src_name)), ("part", json!(part))],
            );
            return json!({"ok": false, "report": [m]});
        };
        raw = cut;
        ctx.report.push(Msg::new(
            Some("split"),
            "building only session {part} of {file}",
            [("part", json!(part)), ("file", json!(src_name))],
        ));
    }
    let raw = md::rebase_links(&raw, &src_dir, &ctx.out_dir);
    let items: Map<String, Value> =
        crossrefs.into_iter().map(|(k, it)| (k, serde_json::to_value(it).unwrap())).collect();
    json!({
        "raw": raw,
        "ctx": {
            "slide_level": slide_level,
            "crossref_preset": preset,
            "crossref_section": section,
            "crossrefs": items,
            "theorem_blocks": blocks,
            "fixed_numbers": fixed,
        },
        "report": ctx.report,
    })
}

/// The answer of `octavo prepare` to one request.
pub fn answer(req: &Value) -> Value {
    if req["stage"].as_str() == Some("session") { session(req) } else { preprocess(req) }
}

pub fn command() -> std::process::ExitCode {
    use std::io::{Read, Write};
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return std::process::ExitCode::FAILURE;
    }
    let req: Value = match serde_json::from_str(&input) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("octavo prepare: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let ans = answer(&req);
    let mut out = std::io::stdout().lock();
    if serde_json::to_writer(&mut out, &ans).is_err() || out.write_all(b"\n").is_err() {
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::cases::{check, render_report_line};

    #[test]
    fn session_as_python() {
        check("build.session", |r| {
            let mut ans = session(&r["args"]["request"]);
            if ans["refused"] == json!(true) {
                // left to Python (a paper with an appendix)
                return r["result"].clone();
            }
            let lines: Vec<Value> = ans["report"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| Value::String(render_report_line(m)))
                .collect();
            ans["report"] = Value::Array(lines);
            ans
        });
    }

    #[test]
    fn preprocess_as_python() {
        check("build.preprocess", |r| {
            let mut ans = preprocess(&r["args"]["request"]);
            let lines: Vec<Value> = ans["report"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| Value::String(render_report_line(m)))
                .collect();
            ans["report"] = Value::Array(lines);
            // Verify dict key order matches Python for meta and crossrefs.
            let py_meta_keys: Vec<&String> = r["result"]["ctx"]["meta"]
                .as_object()
                .unwrap()
                .keys()
                .collect();
            let rs_meta_keys: Vec<&String> = ans["ctx"]["meta"]
                .as_object()
                .unwrap()
                .keys()
                .collect();
            assert_eq!(rs_meta_keys, py_meta_keys, "meta key order differs");
            let py_xref_keys: Vec<&String> = r["result"]["ctx"]["crossrefs"]
                .as_object()
                .unwrap()
                .keys()
                .collect();
            let rs_xref_keys: Vec<&String> = ans["ctx"]["crossrefs"]
                .as_object()
                .unwrap()
                .keys()
                .collect();
            assert_eq!(rs_xref_keys, py_xref_keys, "crossrefs key order differs");
            ans
        });
    }

    #[test]
    fn display_date_and_i18n_helpers() {
        assert_eq!(display_date(&json!("today"), None, "ja", "2026-10-14"), "2026年10月14日");
        assert_eq!(display_date(&json!("today"), None, "en", "2026-04-05"), "April 5, 2026");
        assert_eq!(display_date(&json!("2026-01-09"), Some("%Y/%-m/%-d"), "ja", "2026-10-14"), "2026/1/9");
        assert_eq!(display_date(&json!("2026年度前期"), None, "ja", "2026-10-14"), "2026年度前期");
        assert_eq!(display_date(&json!("2026-02-30"), None, "ja", "2026-10-14"), "2026-02-30");

        let m = json!({"tag": "conditional", "text": "dropped {n} {n|block that does|blocks that do} not belong in this output", "slots": {"n": 1}});
        assert_eq!(render_report_line(&m), "[conditional] dropped 1 block that does not belong in this output");
        let m2 = json!({"tag": "conditional", "text": "dropped {n} {n|block that does|blocks that do} not belong in this output", "slots": {"n": 3}});
        assert_eq!(render_report_line(&m2), "[conditional] dropped 3 blocks that do not belong in this output");
        let m3 = json!({"tag": "warning", "text": r"\poscite{{{key}}}: no such key in the .bib", "slots": {"key": "smith"}});
        assert_eq!(render_report_line(&m3), r"[warning] \poscite{{{key}}}: no such key in the .bib");
    }

    #[test]
    fn display_date_as_python() {
        use crate::prepare::cases::s;
        check("build.display_date", |r| {
            let args = &r["args"];
            let fmt = args.get("fmt").and_then(|v| v.as_str());
            let today = r.get("today").and_then(|v| v.as_str()).unwrap_or("");
            json!(display_date(&args["value"], fmt, s(r, "lang"), today))
        });
    }
}
