//! Native Rust implementation of `octavo init` and `octavo new` (`octavo/cli.py::cmd_init`,
//! `cmd_new`, and `octavo/scaffold.py`).
//!
//! Uses `crate::build::templates` (project -> user -> bundled disk/embedded) for all template
//! files, `crate::cli_json` (`tr`, `tr_pairs`, `py_json_dumps`, `analysis_units`,
//! `analysis_engines`, `instruction_file`) for messages and `--json` output, and
//! `crate::config::load` (which refuses old `octavo.config.py` projects).
//!
//! Refuses `--env`, old `octavo.config.py` projects, and any unported options or situations so
//! `main.rs` hands them unchanged to Python.

use std::collections::{HashMap, HashSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::Local;
use regex::Regex;
use serde_json::{Map, Value};

use crate::build::font_expr;
use crate::build::templates;
use crate::cli_json::{
    analysis_engines, analysis_units, instruction_file, parse_config_flag, py_json_dumps, tr,
    tr_pairs,
};
use crate::config::{self, Config, py_resolve};
use crate::prepare::md;
use crate::prepare::preprocess::is_py_ws;
use crate::values as val_loader;

// ---------------------------------------------------------------- constants (`octavo/scaffold.py`)

const CONFIG_FILE: &str = "octavo.toml";
const DOCS_SRC: &str = "docs/*/";
const SHARED_LANG: &str = "en";
const INSTRUCTIONS: &str = "AGENTS.md";
const EXAMPLE_PAPER: &str = "example-paper";
const PLACEHOLDER_MARK: &str = "octavo:placeholder";
const TABLE_MADE_BY: &str = "octavo build";
const TABLE_FORMATS: &[&str] = &[".typ", ".tex", ".md"];

pub const PARTS: &[&str] = &["analysis", "paper", "slides", "lecture", "poster"];
const ENGINES: &[&str] = &["r", "python"];

/// Exact 960x540 PNG output of `octavo/scaffold.py::write_placeholder_png` (zlib level 6).
const PLACEHOLDER_TREND_PNG: &[u8] = include_bytes!("placeholder_trend.png");

struct KindSpec {
    name: &'static str,
    group: &'static str,
    src: &'static str,
    appendix: Option<&'static str>,
    profile: &'static str,
    targets: &'static [&'static str],
    split_slides: bool,
    front: &'static [&'static str],
    docs_only: bool,
    comment_en: &'static [&'static str],
    comment_ja: &'static [&'static str],
}

impl KindSpec {
    fn src_for(&self, name: &str) -> String {
        self.src.replace("{}", name)
    }

    fn appendix_for(&self, name: &str) -> Option<String> {
        self.appendix.map(|pat| pat.replace("{}", name))
    }

    fn claude_section(&self) -> &'static str {
        match self.name {
            "paper" => "paper",
            "slides" | "lecture" => "slides",
            "poster" => "poster",
            _ => self.name,
        }
    }
}

const KINDS: &[KindSpec] = &[
    KindSpec {
        name: "paper",
        group: "papers",
        src: "papers/{}/paper.md",
        appendix: Some("papers/{}/appendix.md"),
        profile: "paper",
        targets: &["typst"],
        split_slides: false,
        front: &["outputs: [pdf]"],
        docs_only: false,
        comment_en: &[
            "Papers. The appendix and the layout (main.typ / main.tex) sit in the same folder",
            "add \"docx\" to targets for Word as well",
        ],
        comment_ja: &[
            "論文。付録・体裁（main.typ / main.tex）は同じフォルダに置く",
            "Word も出すなら targets に 'docx' を足す",
        ],
    },
    KindSpec {
        name: "slides",
        group: "slides",
        src: "slides/{}.md",
        appendix: None,
        profile: "slides",
        targets: &["typst-slides"],
        split_slides: false,
        front: &["outputs: [slides]"],
        docs_only: false,
        comment_en: &["Talk slides"],
        comment_ja: &["発表スライド"],
    },
    KindSpec {
        name: "lecture",
        group: "lectures",
        src: "lectures/{}.md",
        appendix: None,
        profile: "handout",
        targets: &["typst", "typst-slides"],
        split_slides: true,
        front: &["outputs: [pdf, slides]", "sessions: true"],
        docs_only: false,
        comment_en: &[
            "Lecture notes. One A4 handout, and a deck per `#` session: <name>-01, -02, …",
        ],
        comment_ja: &[
            "講義ノート。A4 プリントは1本、スライドは `#` の回ごとに <名前>-01, -02, …",
        ],
    },
    KindSpec {
        name: "poster",
        group: "docs",
        src: "docs/{}/{}.md",
        appendix: None,
        profile: "poster",
        targets: &["typst-poster"],
        split_slides: false,
        front: &["outputs: [poster]"],
        docs_only: true,
        comment_en: &[],
        comment_ja: &[],
    },
];

const DOCUMENTS_HEAD_EN: &[&str] = &[
    "# Add manuscripts with octavo new paper|slides|lecture <name>; no need to edit this",
    "# docs/<name>/<name>.md is one document; what it makes is outputs: in its front",
    "# matter (pdf / word / tex / slides / beamer / script). The three below are the older places",
];

const DOCUMENTS_HEAD_JA: &[&str] = &[
    "# octavo new paper|slides|lecture <名前> で原稿を足す。ここは書き換えなくてよい",
    "# docs/<名前>/<名前>.md が1つの文書。何を作るかは原稿の冒頭の outputs: で決める",
    "# （pdf / word / tex / slides / beamer / script）。その下の3つは前からの置き場所",
];

fn find_kind(kind: &str) -> Option<&'static KindSpec> {
    KINDS.iter().find(|k| k.name == kind)
}

fn is_valid_new_kind(kind: &str) -> bool {
    find_kind(kind).is_some() || matches!(kind, "analysis" | "figure" | "table")
}

// ---------------------------------------------------------------- CLI command & argument parsing

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Init {
        dir: PathBuf,
        lang: String,
        with_parts: Option<String>,
        all: bool,
        example: bool,
        engine: String,
        force: bool,
    },
    New {
        config: Option<PathBuf>,
        kind: String,
        name: String,
        example: bool,
        appendix: bool,
        tex: bool,
        lang: Option<String>,
        engine: String,
        json: bool,
        force: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct RunOpts<'a> {
    pub cwd: Option<&'a Path>,
    pub user_templates_dir: Option<&'a Path>,
    pub use_disk_bundled: bool,
    pub today: Option<&'a str>,
    pub lang: &'a str,
}

/// Parse `octavo init ...` or `octavo new ...`. Returns `None` for `--env`, `--help`, invalid
/// argparse choices, unknown flags, or any argument shape that Python's argparse should handle.
pub fn parse_args(args: &[String]) -> Option<Command> {
    let head = args.first()?.as_str();
    let rest = &args[1..];
    match head {
        "init" => parse_init(rest),
        "new" => parse_new(rest),
        _ => None,
    }
}

fn parse_opt_value<'a>(
    args: &'a [String],
    i: usize,
    flag: &str,
) -> Option<(&'a str, usize)> {
    let a = args[i].as_str();
    if a == flag {
        let val = args.get(i + 1)?;
        if val.starts_with('-') {
            return None;
        }
        Some((val.as_str(), i + 2))
    } else if let Some(val) = a.strip_prefix(flag).and_then(|s| s.strip_prefix('=')) {
        Some((val, i + 1))
    } else {
        None
    }
}

fn parse_init(args: &[String]) -> Option<Command> {
    let mut dir: Option<PathBuf> = None;
    let mut lang = "ja".to_string();
    let mut with_parts: Option<String> = None;
    let mut all = false;
    let mut example = false;
    let mut engine = "r".to_string();
    let mut force = false;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--all" {
            all = true;
            i += 1;
        } else if a == "--example" {
            example = true;
            i += 1;
        } else if a == "--force" {
            force = true;
            i += 1;
        } else if a == "--env" {
            // `--env` runs `octavo env` -> hand to Python.
            return None;
        } else if let Some((val, next)) = parse_opt_value(args, i, "--lang") {
            if val != "ja" && val != "en" {
                return None;
            }
            lang = val.to_string();
            i = next;
        } else if let Some((val, next)) = parse_opt_value(args, i, "--with") {
            with_parts = Some(val.to_string());
            i = next;
        } else if let Some((val, next)) = parse_opt_value(args, i, "--engine") {
            if !ENGINES.contains(&val) {
                return None;
            }
            engine = val.to_string();
            i = next;
        } else if a.starts_with('-') {
            return None;
        } else if dir.is_none() {
            dir = Some(PathBuf::from(a));
            i += 1;
        } else {
            return None;
        }
    }

    Some(Command::Init {
        dir: dir?,
        lang,
        with_parts,
        all,
        example,
        engine,
        force,
    })
}

fn parse_new(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut kind: Option<String> = None;
    let mut name: Option<String> = None;
    let mut example = false;
    let mut appendix = false;
    let mut tex = false;
    let mut lang: Option<String> = None;
    let mut engine = "r".to_string();
    let mut json = false;
    let mut force = false;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--example" {
            example = true;
            i += 1;
        } else if a == "--appendix" {
            appendix = true;
            i += 1;
        } else if a == "--tex" {
            tex = true;
            i += 1;
        } else if a == "--json" {
            json = true;
            i += 1;
        } else if a == "--force" {
            force = true;
            i += 1;
        } else if a == "--env" {
            // `--env` runs `octavo env` -> hand to Python.
            return None;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else if let Some((val, next)) = parse_opt_value(args, i, "--lang") {
            if val != "ja" && val != "en" {
                return None;
            }
            lang = Some(val.to_string());
            i = next;
        } else if let Some((val, next)) = parse_opt_value(args, i, "--engine") {
            if !ENGINES.contains(&val) {
                return None;
            }
            engine = val.to_string();
            i = next;
        } else if a.starts_with('-') {
            return None;
        } else if kind.is_none() {
            if !is_valid_new_kind(a) {
                return None;
            }
            kind = Some(a.to_string());
            i += 1;
        } else if name.is_none() {
            name = Some(a.to_string());
            i += 1;
        } else {
            return None;
        }
    }

    Some(Command::New {
        config,
        kind: kind?,
        name: name?,
        example,
        appendix,
        tex,
        lang,
        engine,
        json,
        force,
    })
}

// ---------------------------------------------------------------- entry points

/// Execute a parsed `init` or `new` command using the process working directory, default template
/// search paths, current date, and environment language.
pub fn run(cmd: &Command) -> Result<Output, &'static str> {
    let opts = RunOpts {
        cwd: None,
        user_templates_dir: None,
        use_disk_bundled: true,
        today: None,
        lang: crate::i18n::language(),
    };
    run_with(cmd, opts)
}

/// Execute a parsed `init` or `new` command with explicit options (for tests).
pub fn run_with(cmd: &Command, opts: RunOpts<'_>) -> Result<Output, &'static str> {
    match cmd {
        Command::Init {
            dir,
            lang,
            with_parts,
            all,
            example,
            engine,
            force,
        } => run_init(
            dir,
            lang,
            with_parts.as_deref(),
            *all,
            *example,
            engine,
            *force,
            opts,
        ),
        Command::New {
            config,
            kind,
            name,
            example,
            appendix,
            tex,
            lang,
            engine,
            json,
            force,
        } => run_new(
            config.as_deref(),
            kind,
            name,
            *example,
            *appendix,
            *tex,
            lang.as_deref(),
            engine,
            *json,
            *force,
            opts,
        ),
    }
}

// ---------------------------------------------------------------- pure helpers

static MULTI_NEWLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());
static FRONT_MATTER_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A---\n((?s:.*?)\n)---\n").unwrap());
static TOML_BARE_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]+$").unwrap());
static REQ_PKG_SEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[<>=!~\[ ;#]").unwrap());

fn norm_lang(value: &str) -> &'static str {
    if value == "ja" { "ja" } else { "en" }
}

fn decode_universal_utf8(bytes: Vec<u8>) -> Result<String, &'static str> {
    let s = String::from_utf8(bytes).map_err(|_| "non-UTF-8 template")?;
    if s.contains('\r') {
        Ok(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Ok(s)
    }
}

fn read_text_universal(path: &Path) -> Result<String, &'static str> {
    let bytes = fs::read(path).map_err(|_| "cannot read file")?;
    decode_universal_utf8(bytes)
}

fn py_ljust(s: &str, width: usize) -> String {
    let len = s.chars().count();
    if len >= width {
        s.to_string()
    } else {
        let mut out = String::with_capacity(s.len() + (width - len));
        out.push_str(s);
        for _ in 0..(width - len) {
            out.push(' ');
        }
        out
    }
}

pub(crate) fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\x7f' => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn name_ok(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if is_py_ws(first) || first == '/' || first == '\\' || first == '.' {
        return false;
    }
    chars.all(|c| !is_py_ws(c) && c != '/' && c != '\\')
}

fn toml_key(k: &str) -> String {
    if TOML_BARE_KEY.is_match(k) {
        k.to_string()
    } else {
        py_json_dumps(&Value::String(k.to_string()))
    }
}

fn toml_str(s: &str) -> String {
    py_json_dumps(&Value::String(s.to_string()))
}

fn toml_str_list(items: &[&str]) -> String {
    let inner: Vec<String> = items.iter().map(|s| toml_str(s)).collect();
    format!("[{}]", inner.join(", "))
}

/// Port of `octavo/scaffold.py::documents_block`.
pub fn documents_block(lang: &str) -> String {
    let is_ja = lang == "ja";
    let mut lines: Vec<String> = (if is_ja {
        DOCUMENTS_HEAD_JA
    } else {
        DOCUMENTS_HEAD_EN
    })
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    lines.push("[documents.docs]".to_string());
    lines.push(format!("src = {}", toml_str(DOCS_SRC)));
    for k in KINDS {
        if k.docs_only {
            continue;
        }
        lines.push(String::new());
        let comments = if is_ja { k.comment_ja } else { k.comment_en };
        for c in comments {
            lines.push(format!("# {c}"));
        }
        lines.push(format!("[documents.{}]", toml_key(k.group)));
        lines.push(format!("src = {}", toml_str(&k.src_for("*"))));
        if let Some(ap) = k.appendix_for("*") {
            lines.push(format!("appendix = {}", toml_str(&ap)));
        }
        lines.push(format!("profile = {}", toml_str(k.profile)));
        lines.push(format!("targets = {}", toml_str_list(k.targets)));
        if k.split_slides {
            lines.push("split_slides = true".to_string());
        }
    }
    lines.join("\n")
}

/// Port of `octavo/scaffold.py::render`.
pub fn render(text: &str, subs: &[(&str, &str)], markdown: bool) -> String {
    let mut out = text.to_string();
    for &(k, v) in subs {
        let pat = format!("@@{k}@@");
        if out.contains(&pat) {
            out = out.replace(&pat, v);
        }
    }
    if markdown {
        MULTI_NEWLINE.replace_all(&out, "\n\n").into_owned()
    } else {
        out
    }
}

fn render_template(
    rel: &str,
    subs: &[(&str, &str)],
    root: Option<&Path>,
    opts: RunOpts<'_>,
) -> Result<String, &'static str> {
    let raw = templates::read_template_with(rel, root, opts.user_templates_dir, opts.use_disk_bundled)
        .map_err(|_| "missing template")?;
    Ok(render(&raw, subs, rel.ends_with(".md")))
}

/// Port of `octavo/scaffold.py::project_target`.
fn project_target(rel: &str) -> String {
    if rel == "literature.bib" {
        return "literature/literature.bib".to_string();
    }
    let mut parts: Vec<String> = rel.split('/').map(str::to_string).collect();
    if let Some(last) = parts.last_mut() {
        if last == "gitignore" {
            *last = ".gitignore".to_string();
        }
        if let Some(stripped) = last.strip_suffix(".tmpl") {
            *last = stripped.to_string();
        }
    }
    parts.join("/")
}

/// Port of `octavo/scaffold.py::with_front`.
pub fn with_front(text: &str, lines: &[&str]) -> String {
    let Some(caps) = FRONT_MATTER_HEAD.captures(text) else {
        let mut out = String::from("---\n");
        for x in lines {
            out.push_str(x);
            out.push('\n');
        }
        out.push_str("---\n\n");
        out.push_str(text);
        return out;
    };
    let whole = caps.get(0).unwrap();
    let fm = caps.get(1).unwrap().as_str();
    let have: HashSet<&str> = fm
        .split('\n')
        .filter_map(|ln| ln.split_once(':').map(|(k, _)| k.trim()))
        .collect();
    let mut add = String::new();
    for &x in lines {
        let key = x.split_once(':').map_or(x, |(k, _)| k).trim();
        if !have.contains(key) {
            add.push_str(x);
            add.push('\n');
        }
    }
    format!("---\n{fm}{add}---\n{}", &text[whole.end()..])
}

/// Port of `octavo/scaffold.py::parse_parts`.
fn parse_parts(spec: &str, ui_lang: &str) -> Result<HashMap<String, String>, String> {
    let mut out = HashMap::new();
    for raw in spec.split(',') {
        let item = raw.trim();
        if item.is_empty() {
            continue;
        }
        let (kind_raw, name_raw) = match item.split_once('=') {
            Some((k, n)) => (k, n),
            None => (item, ""),
        };
        let kind = kind_raw.trim();
        let name = if name_raw.trim().is_empty() {
            kind
        } else {
            name_raw.trim()
        };
        if !PARTS.contains(&kind) {
            return Err(tr_pairs(
                "unknown part: {part} (one of {allowed})",
                ui_lang,
                &[("part", kind), ("allowed", &PARTS.join(", "))],
            ));
        }
        out.insert(kind.to_string(), name.to_string());
    }
    Ok(out)
}

fn show_rel(p: &Path, root: Option<&Path>) -> String {
    if let Some(r) = root
        && let Ok(rel) = p.strip_prefix(r)
    {
        return rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
    }
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn write_managed(
    p: &Path,
    text: &str,
    force: bool,
    made: &mut Vec<String>,
    root: Option<&Path>,
    ui_lang: &str,
) -> Result<(), &'static str> {
    let shown = show_rel(p, root);
    if p.exists() && !force {
        made.push(format!(
            "  {}  {shown} {}",
            tr("left alone", ui_lang),
            tr("(already there)", ui_lang)
        ));
        return Ok(());
    }
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(|_| "cannot create parent directory")?;
    }
    fs::write(p, text.as_bytes()).map_err(|_| "cannot write file")?;
    made.push(format!("  {}  {shown}", tr("made", ui_lang)));
    Ok(())
}

fn touch_file(path: &Path) -> Result<(), &'static str> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "cannot create directory")?;
    }
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|_| "cannot touch file")?;
    Ok(())
}

// ---------------------------------------------------------------- placeholder figures

fn write_placeholder_png(path: &Path) -> Result<(), &'static str> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "cannot create figure directory")?;
    }
    fs::write(path, PLACEHOLDER_TREND_PNG).map_err(|_| "cannot write placeholder png")
}

fn write_placeholder_pdf(path: &Path, w: i32, h: i32) -> Result<(), &'static str> {
    let tx = ((w as f64) / 2.0 - 62.0).round() as i32;
    let ty = ((h as f64) / 2.0 - 4.0).round() as i32;
    let content = format!(
        "0.6 w 0.55 0.55 0.55 RG\n4 4 {} {} re S\n\
         4 4 m {} {} l S\n\
         4 {} m {} 4 l S\n\
         BT /F1 12 Tf 0.35 0.35 0.35 rg {tx} {ty} Td (placeholder figure) Tj ET\n",
        w - 8,
        h - 8,
        w - 4,
        h - 4,
        h - 4,
        w - 4,
    );
    let objs = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w} {h}]\
             /Resources<</Font<</F1 5 0 R>>>>/Contents 4 0 R>>"
        ),
        format!("<</Length {}>>stream\n{content}endstream", content.len()),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string(),
    ];
    let mut out = format!("%PDF-1.4\n%{PLACEHOLDER_MARK}\n");
    let mut offsets = Vec::with_capacity(objs.len());
    for (idx, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        let i = idx + 1;
        let _ = write!(out, "{i} 0 obj\n{body}\nendobj\n");
    }
    let xref_at = out.len();
    let _ = write!(out, "xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for o in offsets {
        let _ = writeln!(out, "{o:010} 00000 n ");
    }
    let _ = write!(
        out,
        "trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{xref_at}\n%%EOF\n",
        objs.len() + 1
    );
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "cannot create figure directory")?;
    }
    fs::write(path, out.as_bytes()).map_err(|_| "cannot write placeholder pdf")
}

// ---------------------------------------------------------------- config & project helpers

fn resolve_from_cwd(path: &Path, cwd: Option<&Path>) -> Result<PathBuf, &'static str> {
    let joined = match cwd {
        Some(dir) if !path.is_absolute() => dir.join(path),
        _ => path.to_path_buf(),
    };
    py_resolve(&joined).map_err(|_| "cannot resolve path")
}

fn load_config(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<Config, &'static str> {
    let owned: PathBuf;
    let target: Option<&Path> = match (config_arg, cwd) {
        (Some(p), Some(dir)) if !p.is_absolute() => {
            owned = dir.join(p);
            Some(&owned)
        }
        (Some(p), _) => Some(p),
        (None, Some(dir)) => Some(dir),
        (None, None) => None,
    };
    config::load(target).map_err(|_| "config::load refused")
}

fn cfg_path(cfg: &Config, key: &str) -> Result<PathBuf, &'static str> {
    cfg.values
        .get(key)
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .ok_or("missing config path key")
}

fn uses_docs(cfg: &Config) -> bool {
    let want = DOCS_SRC.trim_end_matches('/');
    let Some(Value::Object(spec)) = cfg.values.get("documents") else {
        return false;
    };
    spec.values().any(|entry| {
        entry
            .as_object()
            .and_then(|d| d.get("src"))
            .and_then(Value::as_str)
            .is_some_and(|s| s.trim_end_matches('/') == want)
    })
}

fn doc_path(cfg: &Config, k: &KindSpec, name: &str) -> PathBuf {
    if uses_docs(cfg) {
        cfg.root.join("docs").join(name).join(format!("{name}.md"))
    } else {
        cfg.root.join(k.src_for(name))
    }
}

fn appendix_path(cfg: &Config, k: &KindSpec, name: &str) -> PathBuf {
    if uses_docs(cfg) {
        cfg.root.join("docs").join(name).join("appendix.md")
    } else {
        cfg.root.join(k.appendix_for(name).unwrap_or_default())
    }
}

fn doc_lang(cfg: &Config, k: &KindSpec, name: &str) -> Option<&'static str> {
    let src = doc_path(cfg, k, name);
    let text = read_text_universal(&src).ok()?;
    let (meta, _) = md::split_front_matter(&text);
    let raw = match meta.get("lang") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    };
    let prefix: String = raw.chars().take(2).collect::<String>().to_lowercase();
    match prefix.as_str() {
        "ja" => Some("ja"),
        "en" => Some("en"),
        _ => None,
    }
}

fn meta_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Null => "None".to_string(),
        other => other.to_string(),
    }
}

fn first_author(cfg: &Config) -> String {
    let Some(Value::Object(meta)) = cfg.values.get("meta") else {
        return String::new();
    };
    match meta.get("author") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr.first().map(meta_str).unwrap_or_default(),
        Some(Value::Null) | None => String::new(),
        Some(other) => meta_str(other),
    }
}

fn add_claude_section(
    root: &Path,
    section: &str,
    made: &mut Vec<String>,
    opts: RunOpts<'_>,
) -> Result<(), &'static str> {
    let Some(p) = instruction_file(root)? else {
        return Ok(());
    };
    let text = read_text_universal(&p)?;
    let mark = format!("<!-- octavo:section {section} -->");
    if text.contains(&mark) {
        return Ok(());
    }
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let frag = render_template(
        &format!("claude/{SHARED_LANG}/{section}.md"),
        &[("NAME", &root_name)],
        Some(root),
        opts,
    )?;
    let updated = format!("{}\n\n{frag}", text.trim_end_matches('\n'));
    fs::write(&p, updated.as_bytes()).map_err(|_| "cannot update AGENTS.md")?;
    let fname = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    made.push(format!(
        "  {}  {fname} {}",
        tr("appended", opts.lang),
        tr_pairs("({section} section)", opts.lang, &[("section", section)])
    ));
    Ok(())
}

// ---------------------------------------------------------------- analysis / example / figure / table

fn qmd_header_subs(cfg: &Config, name: &str, lang: &str, opts: RunOpts<'_>) -> Vec<(String, String)> {
    let quote = |s: &str| {
        format!(
            "\"{}\"",
            s.replace('\\', "\\\\").replace('"', "\\\"")
        )
    };
    let meta = cfg.values.get("meta").and_then(Value::as_object);
    let authors: Vec<String> = match meta.and_then(|m| m.get("author")) {
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        Some(Value::Array(arr)) if !arr.is_empty() => arr.iter().map(meta_str).collect(),
        _ => Vec::new(),
    };
    let truthy_str = |k: &str| -> Option<String> {
        let v = meta.and_then(|m| m.get(k))?;
        match v {
            Value::Null | Value::Bool(false) => None,
            Value::String(s) if s.is_empty() => None,
            _ => Some(meta_str(v)),
        }
    };
    let aff = truthy_str("affiliation").or_else(|| truthy_str("institute"));
    let email = truthy_str("email");

    let mut block = String::new();
    if !authors.is_empty() {
        block.push_str("author:\n");
        for a in &authors {
            let _ = writeln!(block, "  - name: {}", quote(a));
            if let Some(ref af) = aff {
                let _ = writeln!(block, "    affiliation: {}", quote(af));
            }
            if let Some(ref em) = email {
                let _ = writeln!(block, "    email: {}", quote(em));
            }
        }
    }

    let date = opts
        .today
        .map(str::to_string)
        .unwrap_or_else(|| Local::now().format("%Y-%m-%d").to_string());

    vec![
        ("NAME".into(), name.into()),
        ("TITLE".into(), name.into()),
        ("AUTHOR".into(), block),
        ("DATE".into(), date),
        ("LANG".into(), lang.into()),
    ]
}

fn req_pkg(line: &str) -> String {
    let trimmed = line.trim();
    let head = match REQ_PKG_SEP.find(trimmed) {
        Some(m) => &trimmed[..m.start()],
        None => trimmed,
    };
    head.to_lowercase().replace('_', "-")
}

fn add_requirements(
    root: &Path,
    made: &mut Vec<String>,
    opts: RunOpts<'_>,
) -> Result<(), &'static str> {
    let req_tmpl = templates::read_template_with(
        "analysis/python-requirements.txt",
        Some(root),
        opts.user_templates_dir,
        opts.use_disk_bundled,
    )
    .map_err(|_| "missing python-requirements.txt template")?;
    let lines: Vec<&str> = req_tmpl.lines().collect();
    let p = root.join("requirements.txt");
    let text = if p.is_file() {
        read_text_universal(&p)?
    } else {
        String::new()
    };

    let have: HashSet<String> = text
        .lines()
        .filter(|ln| !ln.trim().is_empty() && !ln.trim_start().starts_with('#'))
        .map(req_pkg)
        .collect();
    let add: Vec<&str> = lines
        .into_iter()
        .filter(|ln| ln.trim().starts_with('#') || !have.contains(&req_pkg(ln)))
        .collect();
    if !add.iter().any(|ln| !ln.trim().starts_with('#')) {
        return Ok(());
    }
    let sep = if text.trim().is_empty() { "" } else { "\n\n" };
    let updated = format!("{}{sep}{}\n", text.trim_end_matches('\n'), add.join("\n"));
    fs::write(&p, updated.as_bytes()).map_err(|_| "cannot write requirements.txt")?;
    made.push(format!(
        "  {}  requirements.txt {}",
        tr("appended", opts.lang),
        tr("(for Python analyses)", opts.lang)
    ));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn new_analysis(
    cfg: &Config,
    name: &str,
    lang: &str,
    force: bool,
    example: bool,
    made: &mut Vec<String>,
    engine: &str,
    opts: RunOpts<'_>,
) -> Result<PathBuf, &'static str> {
    let root = &cfg.root;
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let python = engine == "python";
    let base_folder = format!("analysis/{SHARED_LANG}");
    let extra_folder = if python {
        "analysis/python"
    } else {
        "analysis/common"
    };
    let folders = [base_folder.as_str(), extra_folder];

    for (rel, bytes) in
        templates::tree_with(&folders, Some(root), opts.user_templates_dir, opts.use_disk_bundled)
    {
        let dest = root.join(&rel);
        if force || !dest.exists() {
            let raw = decode_universal_utf8(bytes)?;
            let rendered = render(&raw, &[("NAME", &root_name)], rel.ends_with(".md"));
            write_managed(&dest, &rendered, true, made, Some(root), opts.lang)?;
        }
    }
    if python {
        add_requirements(root, made, opts)?;
    }

    let table_dir = cfg_path(cfg, "table_dir")?;
    for d in [root.join("data/derived"), table_dir.clone()] {
        fs::create_dir_all(&d).map_err(|_| "cannot create analysis directory")?;
        touch_file(&d.join(".gitkeep"))?;
    }

    let folder = if example {
        format!("manuscripts/{lang}/example")
    } else {
        format!("manuscripts/{lang}")
    };
    let qmd = root.join("analysis").join(format!("{name}.qmd"));
    let owned_subs = qmd_header_subs(cfg, name, lang, opts);
    let sub_refs: Vec<(&str, &str)> = owned_subs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let qmd_tmpl = format!("{folder}/analysis{}.qmd", if python { "-python" } else { "" });
    let qmd_text = render_template(&qmd_tmpl, &sub_refs, Some(root), opts)?;
    write_managed(&qmd, &qmd_text, force, made, Some(root), opts.lang)?;

    if example {
        let ex_prefix = format!("example/{lang}");
        let ex = templates::tree_with(
            &[ex_prefix.as_str()],
            Some(root),
            opts.user_templates_dir,
            opts.use_disk_bundled,
        );
        let values_dir = cfg_path(cfg, "values_dir")?;
        let val_bytes = ex
            .iter()
            .find(|(k, _)| k == "values/analysis.json")
            .map(|(_, b)| b.clone())
            .ok_or("missing example values/analysis.json")?;
        let val_text = decode_universal_utf8(val_bytes)?;
        write_managed(
            &values_dir.join(format!("{name}.json")),
            &val_text,
            force,
            made,
            Some(root),
            opts.lang,
        )?;
        for (rel, bytes) in &ex {
            if rel.starts_with("tables/") {
                let fname = rel.rsplit('/').next().unwrap_or(rel);
                let text = decode_universal_utf8(bytes.clone())?;
                write_managed(&table_dir.join(fname), &text, force, made, Some(root), opts.lang)?;
            }
        }
        let fig_dir = cfg_path(cfg, "figure_dir")?;
        let trend_png = fig_dir.join("trend.png");
        if force || !trend_png.exists() {
            write_placeholder_png(&trend_png)?;
            write_placeholder_pdf(&fig_dir.join("trend.pdf"), 480, 270)?;
            let rel_fig = cfg.rel(&trend_png);
            made.push(format!(
                "  {}  {}",
                tr("made", opts.lang),
                tr_pairs(
                    "{path} (and .pdf — placeholders)",
                    opts.lang,
                    &[("path", &rel_fig)]
                )
            ));
        }
    }

    add_claude_section(root, "analysis", made, opts)?;
    if python {
        add_claude_section(root, "analysis-python", made, opts)?;
    }
    Ok(qmd)
}

fn example_support(
    cfg: &Config,
    lang: &str,
    force: bool,
    made: &mut Vec<String>,
    opts: RunOpts<'_>,
) -> Result<(), &'static str> {
    let root = &cfg.root;
    let values_dir = cfg_path(cfg, "values_dir")?;
    let (have, _) = val_loader::load(&values_dir);
    if !(have.contains_key("n_obs") && have.contains_key("coef_x") && have.contains_key("p_x")) {
        let name = if root.join("analysis").join("analysis.qmd").exists() {
            "example"
        } else {
            "analysis"
        };
        new_analysis(cfg, name, lang, force, true, made, "r", opts)?;
    }
    let bib = cfg_path(cfg, "bib_file")?;
    let text = if bib.is_file() {
        read_text_universal(&bib)?
    } else {
        String::new()
    };
    if !text.contains("yamada2020") {
        let ex_prefix = format!("example/{lang}");
        let ex = templates::tree_with(
            &[ex_prefix.as_str()],
            Some(root),
            opts.user_templates_dir,
            opts.use_disk_bundled,
        );
        let entries_bytes = ex
            .iter()
            .find(|(k, _)| k == "literature.bib")
            .map(|(_, b)| b.clone())
            .ok_or("missing example literature.bib")?;
        let entries = decode_universal_utf8(entries_bytes)?;
        let sep = if text.trim().is_empty() { "" } else { "\n\n" };
        let updated = format!("{}{sep}{entries}", text.trim_end_matches('\n'));
        if let Some(parent) = bib.parent() {
            fs::create_dir_all(parent).map_err(|_| "cannot create bib directory")?;
        }
        fs::write(&bib, updated.as_bytes()).map_err(|_| "cannot write bib file")?;
        made.push(format!(
            "  {}  {} {}",
            tr("appended", opts.lang),
            cfg.rel(&bib),
            tr("(example entries)", opts.lang)
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn new_figure(
    cfg: &Config,
    name: &str,
    lang: &str,
    force: bool,
    quiet: bool,
    made: &mut Vec<String>,
    stdout: &mut String,
    stderr: &mut String,
    opts: RunOpts<'_>,
) -> Result<u8, &'static str> {
    let src = cfg_path(cfg, "figure_src_dir")?.join(format!("{name}.typ"));
    let out_dir = cfg_path(cfg, "figure_dir")?;
    let taken: Vec<PathBuf> = [
        out_dir.join(format!("{name}.pdf")),
        out_dir.join(format!("{name}.png")),
    ]
    .into_iter()
    .filter(|p| p.exists())
    .collect();
    if let Some(first_taken) = taken.first()
        && !src.exists()
        && !force
    {
        let rel = cfg.rel(first_taken);
        let _ = writeln!(
            stderr,
            "{}",
            tr_pairs(
                "{path} is already there (a figure from the analysis?) — drawing {name}.typ would overwrite it. Pick another name",
                opts.lang,
                &[("path", &rel), ("name", name)]
            )
        );
        return Ok(1);
    }
    let font = font_expr(lang, "sans");
    let rendered = render_template(
        &format!("manuscripts/{lang}/figure.typ"),
        &[("NAME", name), ("FONT", &font)],
        Some(&cfg.root),
        opts,
    )?;
    write_managed(&src, &rendered, force, made, Some(&cfg.root), opts.lang)?;
    if quiet {
        return Ok(0);
    }
    for m in made.iter() {
        let _ = writeln!(stdout, "{m}");
    }
    let _ = writeln!(stdout, "\n{}", tr("Next:", opts.lang));
    let fig = cfg.rel(&out_dir);
    let files = format!("{fig}/{name}.pdf, .png");
    let steps = [
        (
            "octavo build".to_string(),
            tr_pairs("draws it into {files}", opts.lang, &[("files", &files)]),
        ),
        (
            format!("![…](../../{fig}/{name}.png){{#fig-{name}}}"),
            tr_pairs(
                "in a paper (from slides or lecture notes: ../{folder}/)",
                opts.lang,
                &[("folder", &fig)],
            ),
        ),
    ];
    let width = steps.iter().map(|(c, _)| c.chars().count()).max().unwrap_or(0);
    for (cmd, why) in &steps {
        let _ = writeln!(stdout, "  {}   # {why}", py_ljust(cmd, width));
    }
    Ok(0)
}

fn table_is_foreign(path: &Path) -> bool {
    let Ok(text) = read_text_universal(path) else {
        return false;
    };
    let first = text.split('\n').next().unwrap_or("");
    !first.contains(TABLE_MADE_BY) && !first.contains(PLACEHOLDER_MARK)
}

#[allow(clippy::too_many_arguments)]
fn new_table(
    cfg: &Config,
    name: &str,
    lang: &str,
    force: bool,
    quiet: bool,
    made: &mut Vec<String>,
    stdout: &mut String,
    stderr: &mut String,
    opts: RunOpts<'_>,
) -> Result<u8, &'static str> {
    let src = cfg_path(cfg, "table_src_dir")?.join(format!("{name}.csv"));
    let table_dir = cfg_path(cfg, "table_dir")?;
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    let taken: Vec<PathBuf> = TABLE_FORMATS
        .iter()
        .map(|ext| table_dir.join(format!("{stem}{ext}")))
        .filter(|p| p.exists() && table_is_foreign(p))
        .collect();
    if let Some(first_taken) = taken.first()
        && !src.exists()
        && !force
    {
        let rel = cfg.rel(first_taken);
        let _ = writeln!(
            stderr,
            "{}",
            tr_pairs(
                "{path} is already there (a table from the analysis?) — making {name}.csv would overwrite it. Pick another name",
                opts.lang,
                &[("path", &rel), ("name", name)]
            )
        );
        return Ok(1);
    }
    let rendered = render_template(
        &format!("manuscripts/{lang}/table.csv"),
        &[],
        Some(&cfg.root),
        opts,
    )?;
    write_managed(&src, &rendered, force, made, Some(&cfg.root), opts.lang)?;
    if quiet {
        return Ok(0);
    }
    for m in made.iter() {
        let _ = writeln!(stdout, "{m}");
    }
    let _ = writeln!(stdout, "\n{}", tr("Next:", opts.lang));
    let files = format!("{}/{name}.typ, .tex, .md", cfg.rel(&table_dir));
    let steps = [
        (
            cfg.rel(&src),
            tr(
                "fill it in (in VS Code, the Edit as a Table button; Excel works too)",
                opts.lang,
            )
            .to_string(),
        ),
        (
            format!(": … {{#tbl-{name}}}"),
            tr("the caption line in the manuscript places it", opts.lang).to_string(),
        ),
        (
            "octavo build".to_string(),
            tr_pairs("makes {files}", opts.lang, &[("files", &files)]),
        ),
    ];
    let width = steps.iter().map(|(c, _)| c.chars().count()).max().unwrap_or(0);
    for (cmd, why) in &steps {
        let _ = writeln!(stdout, "  {}   # {why}", py_ljust(cmd, width));
    }
    Ok(0)
}

#[allow(clippy::too_many_arguments)]
fn new_translation(
    cfg: &Config,
    k: &KindSpec,
    name: &str,
    lang: &str,
    src: &Path,
    force: bool,
    example: bool,
    appendix: bool,
    quiet: bool,
    made: &mut Vec<String>,
    stdout: &mut String,
    opts: RunOpts<'_>,
) -> Result<u8, &'static str> {
    let root = &cfg.root;
    let author = first_author(cfg);
    let subs = [("NAME", name), ("AUTHOR", author.as_str())];
    let folder = if example {
        format!("manuscripts/{lang}/example")
    } else {
        format!("manuscripts/{lang}")
    };
    let other = src.with_file_name(format!("{name}.{lang}.md"));
    let raw = render_template(&format!("{folder}/{}.md", k.name), &subs, Some(root), opts)?;
    let lang_line = format!("lang: {lang}");
    let with_lang = with_front(&raw, &[lang_line.as_str()]);
    let old_dir = root.join(k.src_for(name));
    let src_parent = src.parent().ok_or("missing src parent")?;
    let text = md::rebase_links(
        &with_lang,
        old_dir.parent().unwrap_or(root),
        src_parent,
    );
    write_managed(&other, &text, force, made, Some(root), opts.lang)?;

    let main_appendix = src_parent.join("appendix.md");
    if k.name == "paper" && (appendix || main_appendix.is_file()) {
        let ap_raw = render_template(&format!("{folder}/appendix.md"), &subs, Some(root), opts)?;
        let old_ap = root.join(k.appendix_for(name).unwrap_or_default());
        let ap = md::rebase_links(&ap_raw, old_ap.parent().unwrap_or(root), src_parent);
        write_managed(
            &src_parent.join(format!("appendix.{lang}.md")),
            &ap,
            force,
            made,
            Some(root),
            opts.lang,
        )?;
    }
    if quiet {
        return Ok(0);
    }
    for m in made.iter() {
        let _ = writeln!(stdout, "{m}");
    }
    let _ = writeln!(stdout, "\n{}", tr("Next:", opts.lang));
    let steps = [
        (
            format!("octavo translation {name}.{lang}"),
            tr(
                "which sections the two manuscripts still differ in",
                opts.lang,
            ),
        ),
        (
            format!("octavo build {name}.{lang} --compile"),
            tr("typeset this language through to PDF", opts.lang),
        ),
    ];
    let width = steps.iter().map(|(c, _)| c.chars().count()).max().unwrap_or(0);
    for (cmd, why) in &steps {
        let _ = writeln!(stdout, "  {}   # {why}", py_ljust(cmd, width));
    }
    Ok(0)
}

// ---------------------------------------------------------------- core `scaffold::new` & `scaffold::init`

struct NewArgs<'a> {
    config_arg: Option<&'a Path>,
    kind: &'a str,
    name: &'a str,
    force: bool,
    quiet: bool,
    example: bool,
    appendix: bool,
    tex: bool,
    engine: &'a str,
    lang: Option<&'a str>,
}

fn scaffold_new(
    a: &NewArgs<'_>,
    made_out: Option<&mut Vec<String>>,
    stdout: &mut String,
    stderr: &mut String,
    opts: RunOpts<'_>,
) -> Result<u8, &'static str> {
    if !is_valid_new_kind(a.kind) {
        let mut allowed: Vec<&str> = KINDS.iter().map(|k| k.name).collect();
        allowed.extend(["analysis", "figure", "table"]);
        let _ = writeln!(
            stderr,
            "{}",
            tr_pairs(
                "unknown kind: {kind} (one of {allowed})",
                opts.lang,
                &[("kind", a.kind), ("allowed", &allowed.join(" / "))]
            )
        );
        return Ok(1);
    }

    let ext = match a.kind {
        "analysis" => Some(".qmd"),
        "figure" => Some(".typ"),
        "table" => Some(".csv"),
        _ => None,
    };
    let name = match ext {
        Some(e) => a.name.strip_suffix(e).unwrap_or(a.name),
        None => a.name,
    };
    if !name_ok(name) {
        let repr = py_repr_str(name);
        let _ = writeln!(
            stderr,
            "{}",
            tr_pairs(
                "that name will not do: {name} (no spaces, no / or \\, and it cannot start with a dot)",
                opts.lang,
                &[("name", &repr)]
            )
        );
        return Ok(1);
    }
    if !ENGINES.contains(&a.engine) {
        let _ = writeln!(
            stderr,
            "{}",
            tr_pairs(
                "unknown engine: {engine} (one of {allowed})",
                opts.lang,
                &[("engine", a.engine), ("allowed", &ENGINES.join(" / "))]
            )
        );
        return Ok(1);
    }
    if (a.appendix || a.tex) && a.kind != "paper" {
        let _ = writeln!(
            stderr,
            "{}",
            tr("--appendix and --tex are for papers only", opts.lang)
        );
        return Ok(1);
    }

    let cfg = load_config(a.config_arg, opts.cwd)?;
    let root = cfg.root.clone();
    let project_lang = norm_lang(
        cfg.values
            .get("lang")
            .and_then(Value::as_str)
            .unwrap_or("en"),
    );
    let asked = a.lang.map(norm_lang);
    let kind_spec = find_kind(a.kind);
    let doc_lg = kind_spec.and_then(|k| doc_lang(&cfg, k, name));
    let lang = asked.or(doc_lg).unwrap_or(project_lang);

    let quiet_made = made_out.is_some();
    let mut local_made = Vec::new();
    let made = made_out.unwrap_or(&mut local_made);
    let quiet = a.quiet || quiet_made;

    if a.kind == "analysis" {
        let qmd = new_analysis(&cfg, name, lang, a.force, a.example, made, a.engine, opts)?;
        if quiet {
            return Ok(0);
        }
        for m in made.iter() {
            let _ = writeln!(stdout, "{m}");
        }
        let _ = writeln!(stdout, "\n{}", tr("Next:", opts.lang));
        let steps = [
            (
                format!("octavo analysis run {}", cfg.rel(&qmd)),
                tr("run it", opts.lang),
            ),
            ("octavo values".to_string(), tr("see the values it wrote", opts.lang)),
            (
                "octavo env".to_string(),
                tr("the analysis environment (.venv and renv)", opts.lang),
            ),
        ];
        let width = steps.iter().map(|(c, _)| c.chars().count()).max().unwrap_or(0);
        for (cmd, why) in &steps {
            let _ = writeln!(stdout, "  {}   # {why}", py_ljust(cmd, width));
        }
        return Ok(0);
    }
    if a.kind == "figure" {
        return new_figure(&cfg, name, lang, a.force, quiet, made, stdout, stderr, opts);
    }
    if a.kind == "table" {
        return new_table(&cfg, name, lang, a.force, quiet, made, stdout, stderr, opts);
    }

    let k = kind_spec.expect("kind validated above");
    let in_docs = uses_docs(&cfg);
    if k.docs_only && !in_docs {
        let _ = writeln!(
            stderr,
            "{}",
            tr_pairs(
                "a {kind} needs the docs/ layout: run octavo migrate --docs first, or add [documents.docs] src = \"docs/*/\" to octavo.toml",
                opts.lang,
                &[("kind", k.name)]
            )
        );
        return Ok(1);
    }
    let src = doc_path(&cfg, k, name);
    if in_docs
        && let Some(asked_lang) = asked
        && src.is_file()
        && asked_lang != doc_lang(&cfg, k, name).unwrap_or(project_lang)
    {
        return new_translation(
            &cfg, k, name, asked_lang, &src, a.force, a.example, a.appendix, quiet, made, stdout,
            opts,
        );
    }

    let src_resolved = py_resolve(&src).map_err(|_| "cannot resolve src path")?;
    if let Some(existing) = cfg.documents.iter().find(|d| d.name == name)
        && existing.src != src_resolved
    {
        let existing_rel = cfg.rel(&existing.src);
        let _ = writeln!(
            stderr,
            "{}\n  {}",
            tr_pairs(
                "a document called {name} already exists ({path})",
                opts.lang,
                &[("name", name), ("path", &existing_rel)]
            ),
            tr(
                "octavo build <name> could not tell them apart — pick another",
                opts.lang
            )
        );
        return Ok(1);
    }

    let author = first_author(&cfg);
    let subs = [("NAME", name), ("AUTHOR", author.as_str())];
    if a.example {
        example_support(&cfg, lang, a.force, made, opts)?;
    }
    let folder = if a.example {
        format!("manuscripts/{lang}/example")
    } else {
        format!("manuscripts/{lang}")
    };
    let mut text = render_template(&format!("{folder}/{}.md", k.name), &subs, Some(&root), opts)?;
    let src_parent = src.parent().ok_or("missing src parent")?;
    if in_docs {
        text = with_front(&text, k.front);
        let old_src = root.join(k.src_for(name));
        text = md::rebase_links(&text, old_src.parent().unwrap_or(&root), src_parent);
    }
    if lang != project_lang {
        let lang_line = format!("lang: {lang}");
        text = with_front(&text, &[lang_line.as_str()]);
    }
    write_managed(&src, &text, a.force, made, Some(&root), opts.lang)?;

    if a.appendix {
        let mut ap = render_template(&format!("{folder}/appendix.md"), &subs, Some(&root), opts)?;
        if in_docs {
            let old_ap = root.join(k.appendix_for(name).unwrap_or_default());
            ap = md::rebase_links(&ap, old_ap.parent().unwrap_or(&root), src_parent);
        }
        let ap_dest = appendix_path(&cfg, k, name);
        write_managed(&ap_dest, &ap, a.force, made, Some(&root), opts.lang)?;
    }
    add_claude_section(&root, k.claude_section(), made, opts)?;

    // Reload config to verify the newly written manuscript is picked up.
    let reloaded = load_config(a.config_arg, opts.cwd)?;
    let doc = reloaded.documents.iter().find(|d| d.name == name);
    if doc.is_none() {
        let glob = if in_docs {
            DOCS_SRC.to_string()
        } else {
            k.src_for("*")
        };
        made.push(format!(
            "  {}  {}",
            tr("note", opts.lang),
            tr_pairs(
                "documents in octavo.toml is not picking up {glob} — check it",
                opts.lang,
                &[("glob", &glob)]
            )
        ));
    } else if k.profile == "paper" {
        let exts: &[&str] = if a.tex { &[".typ", ".tex"] } else { &[".typ"] };
        for ext in exts {
            let rel = format!("paper/{lang}/main{ext}");
            if let Ok(layout) = templates::read_template_with(
                &rel,
                Some(&root),
                opts.user_templates_dir,
                opts.use_disk_bundled,
            ) {
                write_managed(
                    &src_parent.join(format!("main{ext}")),
                    &layout,
                    a.force,
                    made,
                    Some(&root),
                    opts.lang,
                )?;
            }
        }
    }

    if quiet {
        return Ok(0);
    }
    for m in made.iter() {
        let _ = writeln!(stdout, "{m}");
    }
    let _ = writeln!(stdout, "\n{}", tr("Next:", opts.lang));
    let mut steps: Vec<(String, &str)> = match k.name {
        "lecture" => vec![
            (
                format!("octavo build {name} --to pdf --compile"),
                tr("the A4 handout, through to PDF", opts.lang),
            ),
            (
                format!("octavo build {name} --to slides --compile"),
                tr("the slides, one PDF per session", opts.lang),
            ),
            (
                format!("octavo build {name}-01 --to slides"),
                tr("just one session", opts.lang),
            ),
        ],
        "slides" => vec![(
            format!("octavo build {name} --compile"),
            tr("the slides, through to PDF", opts.lang),
        )],
        "poster" => vec![(
            format!("octavo build {name} --compile"),
            tr("the poster, through to PDF", opts.lang),
        )],
        "paper" => {
            let mut v = vec![
                (
                    format!("octavo build {name} --compile"),
                    tr("typeset main.typ through to PDF", opts.lang),
                ),
                (
                    format!("octavo build {name} --to word"),
                    tr("a Word file for your coauthors", opts.lang),
                ),
            ];
            if !a.appendix {
                v.push((
                    format!("octavo new paper {name} --appendix"),
                    tr("add an appendix later", opts.lang),
                ));
            }
            if !a.tex {
                v.push((
                    format!("octavo new paper {name} --tex"),
                    tr("add main.tex, to typeset with LaTeX", opts.lang),
                ));
            }
            v
        }
        _ => Vec::new(),
    };
    let width = steps.iter().map(|(c, _)| c.chars().count()).max().unwrap_or(0);
    for (cmd, why) in steps.drain(..) {
        let _ = writeln!(stdout, "  {}   # {why}", py_ljust(&cmd, width));
    }
    Ok(0)
}

#[allow(clippy::too_many_arguments)]
fn run_init(
    dir: &Path,
    lang_arg: &str,
    with_parts: Option<&str>,
    all: bool,
    example: bool,
    engine: &str,
    force: bool,
    opts: RunOpts<'_>,
) -> Result<Output, &'static str> {
    let mut parts = match parse_parts(with_parts.unwrap_or(""), opts.lang) {
        Ok(p) => p,
        Err(msg) => {
            return Ok(Output {
                stdout: String::new(),
                stderr: format!("{msg}\n"),
                code: 2,
            });
        }
    };
    if all {
        let mut merged: HashMap<String, String> = PARTS
            .iter()
            .map(|&k| (k.to_string(), k.to_string()))
            .collect();
        for (k, v) in parts {
            merged.insert(k, v);
        }
        parts = merged;
    }

    let dest = resolve_from_cwd(dir, opts.cwd)?;
    fs::create_dir_all(&dest).map_err(|_| "cannot create project directory")?;
    let mut made: Vec<String> = Vec::new();
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let lang = norm_lang(lang_arg);
    let author = if lang == "ja" { "著者名" } else { "Author Name" };
    let docs_block = documents_block(SHARED_LANG);
    let subs = [
        ("NAME", name.as_str()),
        ("LANG", lang),
        ("AUTHOR", author),
        ("DOCUMENTS", docs_block.as_str()),
    ];

    let shared_layer = format!("project/{SHARED_LANG}");
    let mut layers: Vec<&str> = vec!["project/common", &shared_layer];
    if lang == "ja" {
        layers.push("project/ja");
    }
    for (rel, bytes) in
        templates::tree_with(&layers, None, opts.user_templates_dir, opts.use_disk_bundled)
    {
        let raw = decode_universal_utf8(bytes)?;
        let rendered = render(&raw, &subs, rel.ends_with(".md"));
        let target = dest.join(project_target(&rel));
        write_managed(&target, &rendered, force, &mut made, Some(&dest), opts.lang)?;
    }

    let common_claude = render_template(
        &format!("claude/{SHARED_LANG}/common.md"),
        &[("NAME", name.as_str())],
        None,
        opts,
    )?;
    write_managed(
        &dest.join(INSTRUCTIONS),
        &common_claude,
        force,
        &mut made,
        Some(&dest),
        opts.lang,
    )?;

    let stub_claude = render_template(
        &format!("claude/{SHARED_LANG}/stub.md"),
        &[("NAME", name.as_str())],
        None,
        opts,
    )?;
    write_managed(
        &dest.join("CLAUDE.md"),
        &stub_claude,
        force,
        &mut made,
        Some(&dest),
        opts.lang,
    )?;

    let figs = dest.join("figures");
    fs::create_dir_all(&figs).map_err(|_| "cannot create figures directory")?;
    touch_file(&figs.join(".gitkeep"))?;

    if example && parts.is_empty() {
        parts.insert("analysis".to_string(), "analysis".to_string());
        parts.insert("paper".to_string(), EXAMPLE_PAPER.to_string());
    }

    let mut stdout = String::new();
    let mut stderr = String::new();
    let cfg_path_buf = dest.join(CONFIG_FILE);
    for &kind in PARTS {
        if let Some(part_name) = parts.get(kind) {
            let new_args = NewArgs {
                config_arg: Some(&cfg_path_buf),
                kind,
                name: part_name,
                force,
                quiet: true,
                example,
                appendix: example && kind == "paper",
                tex: false,
                engine,
                lang: None,
            };
            let rc = scaffold_new(&new_args, Some(&mut made), &mut stdout, &mut stderr, opts)?;
            if rc != 0 {
                return Ok(Output {
                    stdout,
                    stderr,
                    code: rc,
                });
            }
        }
    }

    let dest_str = dest.to_string_lossy().into_owned();
    let _ = writeln!(
        stdout,
        "{}",
        tr_pairs(
            "Wrote a project skeleton in {path}:",
            opts.lang,
            &[("path", &dest_str)]
        )
    );
    for m in &made {
        let _ = writeln!(stdout, "{m}");
    }
    let _ = writeln!(stdout, "\n{}", tr("Next:", opts.lang));
    let _ = writeln!(stdout, "  cd {dest_str}");
    let _ = writeln!(
        stdout,
        "{}# {}",
        py_ljust("  octavo doctor", 38),
        tr("see whether the tools are there", opts.lang)
    );
    if parts.contains_key("analysis") {
        let _ = writeln!(
            stdout,
            "{}# {}",
            py_ljust("  octavo env", 38),
            tr("the analysis environment (.venv and renv)", opts.lang)
        );
        let _ = writeln!(
            stdout,
            "  {}",
            tr(
                "(put the raw data in data/raw/ and say where it came from in data/raw/README.md)",
                opts.lang
            )
        );
    }
    for kind in ["paper", "slides", "lecture"] {
        if let Some(part_name) = parts.get(kind) {
            let cmd = format!("  octavo build {part_name} --compile");
            let why = if example {
                tr(
                    "typeset the example (fake data — for looking only)",
                    opts.lang,
                )
            } else {
                tr("typeset it through to PDF", opts.lang)
            };
            let _ = writeln!(stdout, "{}# {why}", py_ljust(&cmd, 38));
        }
    }
    let name_word = tr("name", opts.lang);
    let new_ms = format!("  octavo new paper|slides|lecture <{name_word}>");
    let _ = writeln!(
        stdout,
        "{}# {}",
        py_ljust(&new_ms, 38),
        tr("add a manuscript (as many as you like)", opts.lang)
    );
    let new_an = format!("  octavo new analysis <{name_word}>");
    let _ = writeln!(
        stdout,
        "{}# {}",
        py_ljust(&new_an, 38),
        tr("add an analysis (.qmd)", opts.lang)
    );
    let _ = writeln!(
        stdout,
        "\n  {}",
        tr(
            "The working rules are in AGENTS.md; the manual is Octavo's guide.",
            opts.lang
        )
    );

    Ok(Output {
        stdout,
        stderr,
        code: 0,
    })
}

fn envsetup_pending(cfg: &Config) -> Result<bool, &'static str> {
    if analysis_units(cfg)?.is_empty() {
        return Ok(false);
    }
    if !cfg.root.join("renv").join("activate.R").exists()
        && analysis_engines(cfg)?.contains("r")
    {
        return Ok(true);
    }
    Ok(!cfg.root.join(".venv").exists())
}

#[allow(clippy::too_many_arguments)]
fn run_new(
    config_arg: Option<&Path>,
    kind: &str,
    name: &str,
    example: bool,
    appendix: bool,
    tex: bool,
    lang: Option<&str>,
    engine: &str,
    json_mode: bool,
    force: bool,
    opts: RunOpts<'_>,
) -> Result<Output, &'static str> {
    let new_args = NewArgs {
        config_arg,
        kind,
        name,
        force,
        quiet: json_mode,
        example,
        appendix,
        tex,
        engine,
        lang,
    };

    if !json_mode {
        let mut stdout = String::new();
        let mut stderr = String::new();
        let rc = scaffold_new(&new_args, None, &mut stdout, &mut stderr, opts)?;
        return Ok(Output {
            stdout,
            stderr,
            code: rc,
        });
    }

    let mut made = Vec::new();
    let mut ignored_stdout = String::new();
    let mut err_buf = String::new();
    let rc = scaffold_new(
        &new_args,
        Some(&mut made),
        &mut ignored_stdout,
        &mut err_buf,
        opts,
    )?;

    let mut opened: Option<String> = None;
    let mut env_needed = false;
    if rc == 0 {
        let cfg = load_config(config_arg, opts.cwd)?;
        if kind == "analysis" {
            let stem = name.strip_suffix(".qmd").unwrap_or(name);
            opened = Some(
                cfg.root
                    .join("analysis")
                    .join(format!("{stem}.qmd"))
                    .to_string_lossy()
                    .into_owned(),
            );
            env_needed = envsetup_pending(&cfg)?;
        } else if kind == "figure" || kind == "table" {
            let (ext, key) = if kind == "figure" {
                (".typ", "figure_src_dir")
            } else {
                (".csv", "table_src_dir")
            };
            let stem = name.strip_suffix(ext).unwrap_or(name);
            opened = Some(
                cfg_path(&cfg, key)?
                    .join(format!("{stem}{ext}"))
                    .to_string_lossy()
                    .into_owned(),
            );
        } else if let Some(lg) = lang
            && let Some(doc) = cfg
                .documents
                .iter()
                .find(|d| d.name == format!("{name}.{lg}"))
        {
            opened = Some(doc.src.to_string_lossy().into_owned());
        } else if let Some(doc) = cfg.documents.iter().find(|d| d.name == name) {
            let target = if tex {
                doc.src
                    .parent()
                    .map(|p| p.join("main.tex"))
                    .unwrap_or_else(|| doc.src.clone())
            } else if appendix && let Some(ref ap) = doc.appendix {
                ap.clone()
            } else {
                doc.src.clone()
            };
            opened = Some(target.to_string_lossy().into_owned());
        }
    }

    let err_trimmed = err_buf.trim();
    let mut obj = Map::new();
    obj.insert("ok".into(), Value::Bool(rc == 0));
    obj.insert(
        "error".into(),
        if err_trimmed.is_empty() {
            Value::Null
        } else {
            Value::String(err_trimmed.to_string())
        },
    );
    obj.insert(
        "open".into(),
        opened.map_or(Value::Null, Value::String),
    );
    obj.insert(
        "made".into(),
        Value::Array(
            made.into_iter()
                .map(|m| Value::String(m.trim().to_string()))
                .collect(),
        ),
    );
    obj.insert("env_needed".into(), Value::Bool(env_needed));

    let mut out = py_json_dumps(&Value::Object(obj));
    out.push('\n');
    Ok(Output {
        stdout: out,
        stderr: String::new(),
        code: rc,
    })
}

/// Helper used by `scaffold_cases.rs` and tests: returns the default cwd if needed.
#[allow(dead_code)]
pub(crate) fn default_cwd() -> PathBuf {
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

// ---------------------------------------------------------------- unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn tmp_dir(label: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let d = env::temp_dir().join(format!(
            "octavo-scaffold-test-{label}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parse_args_handles_init_and_new_and_refuses_env_and_help() {
        assert_eq!(
            parse_args(&v(&["init", "proj", "--lang", "en", "--all", "--example"])),
            Some(Command::Init {
                dir: PathBuf::from("proj"),
                lang: "en".into(),
                with_parts: None,
                all: true,
                example: true,
                engine: "r".into(),
                force: false,
            })
        );
        assert_eq!(parse_args(&v(&["init", "proj", "--env"])), None);
        assert_eq!(parse_args(&v(&["init", "--help"])), None);
        assert_eq!(parse_args(&v(&["init", "proj", "--lang", "fr"])), None);
        assert_eq!(parse_args(&v(&["init"])), None);

        assert_eq!(
            parse_args(&v(&["new", "paper", "p1", "--appendix", "--tex", "--json", "-c", "sub"])),
            Some(Command::New {
                config: Some(PathBuf::from("sub")),
                kind: "paper".into(),
                name: "p1".into(),
                example: false,
                appendix: true,
                tex: true,
                lang: None,
                engine: "r".into(),
                json: true,
                force: false,
            })
        );
        assert_eq!(parse_args(&v(&["new", "analysis", "a1", "--env"])), None);
        assert_eq!(parse_args(&v(&["new", "unknown", "x"])), None);
        assert_eq!(parse_args(&v(&["new", "paper"])), None);
    }

    #[test]
    fn placeholder_png_has_valid_header_and_mark() {
        assert!(PLACEHOLDER_TREND_PNG.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(
            PLACEHOLDER_TREND_PNG
                .windows(PLACEHOLDER_MARK.len())
                .any(|w| w == PLACEHOLDER_MARK.as_bytes())
        );
        assert!(PLACEHOLDER_TREND_PNG.ends_with(b"\x00\x00\x00\x00IEND\xaeB`\x82"));
    }

    #[test]
    fn embedded_only_init_and_new_en_and_ja_and_refusals() {
        let root = tmp_dir("embedded");
        let empty_user = root.join("empty-user");
        fs::create_dir_all(&empty_user).unwrap();

        let opts_ja = RunOpts {
            cwd: Some(&root),
            user_templates_dir: Some(&empty_user),
            use_disk_bundled: false,
            today: Some("2026-12-08"),
            lang: "ja",
        };
        let cmd = parse_args(&v(&["init", "demo", "--lang", "ja", "--example"])).unwrap();
        let out = run_with(&cmd, opts_ja).unwrap();
        assert_eq!(out.code, 0, "stderr: {}", out.stderr);
        assert!(out.stdout.contains("にひな型を作った:"));
        assert!(out.stdout.contains("次にやること:"));
        assert!(out.stdout.contains("作った"));
        assert!(root.join("demo/octavo.toml").is_file());
        assert!(root.join("demo/docs/example-paper/example-paper.md").is_file());
        assert!(root.join("demo/assets/figures/trend.png").is_file());

        // Old octavo.config.py project must be refused.
        let old = root.join("old-proj");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("octavo.config.py"), "CONFIG = {'lang': 'en'}\n").unwrap();
        let new_old = parse_args(&v(&["new", "paper", "p1"])).unwrap();
        let opts_old = RunOpts {
            cwd: Some(&old),
            user_templates_dir: Some(&empty_user),
            use_disk_bundled: false,
            today: Some("2026-12-08"),
            lang: "en",
        };
        assert!(run_with(&new_old, opts_old).is_err());

        // Invalid part name in init --with returns code 2 with translated message.
        let bad_part = parse_args(&v(&["init", "bad", "--with", "bogus"])).unwrap();
        let bad_out = run_with(&bad_part, opts_ja).unwrap();
        assert_eq!(bad_out.code, 2);
        assert!(bad_out.stderr.contains("不明な部品: bogus"));

        // Invalid name and --appendix on non-paper return code 1.
        let opts_demo = RunOpts {
            cwd: Some(&root.join("demo")),
            user_templates_dir: Some(&empty_user),
            use_disk_bundled: false,
            today: Some("2026-12-08"),
            lang: "en",
        };
        let bad_name = parse_args(&v(&["new", "paper", ".hidden"])).unwrap();
        let res = run_with(&bad_name, opts_demo).unwrap();
        assert_eq!(res.code, 1);
        assert!(res.stderr.contains("that name will not do: '.hidden'"));

        let bad_flag = parse_args(&v(&["new", "slides", "s1", "--appendix", "--json"])).unwrap();
        let res = run_with(&bad_flag, opts_demo).unwrap();
        assert_eq!(res.code, 1);
        assert!(res.stderr.is_empty());
        assert!(res.stdout.contains("\"ok\": false"));
        assert!(res.stdout.contains("--appendix and --tex are for papers only"));

        // Translation file when --lang differs from existing doc's lang.
        let tr_cmd = parse_args(&v(&["new", "paper", "example-paper", "--lang", "en"])).unwrap();
        let res = run_with(&tr_cmd, opts_demo).unwrap();
        assert_eq!(res.code, 0, "stderr: {}", res.stderr);
        assert!(root.join("demo/docs/example-paper/example-paper.en.md").is_file());
        assert!(root.join("demo/docs/example-paper/appendix.en.md").is_file());
        assert!(res.stdout.contains("octavo translation example-paper.en"));

        // --json for translation opens the translated file; --tex opens main.tex; --appendix opens appendix.md.
        let tr_json = parse_args(&v(&["new", "paper", "example-paper", "--lang", "en", "--json"])).unwrap();
        let res = run_with(&tr_json, opts_demo).unwrap();
        assert_eq!(res.code, 0);
        let j: Value = serde_json::from_str(&res.stdout).unwrap();
        // a native path (backslashes on Windows, as Python prints str(path) there)
        assert!(j["open"].as_str().unwrap().replace('\\', "/").ends_with("docs/example-paper/example-paper.en.md"));

        let tex_json = parse_args(&v(&["new", "paper", "example-paper", "--tex", "--json"])).unwrap();
        let res = run_with(&tex_json, opts_demo).unwrap();
        assert_eq!(res.code, 0);
        let j: Value = serde_json::from_str(&res.stdout).unwrap();
        assert!(j["open"].as_str().unwrap().replace('\\', "/").ends_with("docs/example-paper/main.tex"));
        assert!(root.join("demo/docs/example-paper/main.tex").is_file());

        let ap_json = parse_args(&v(&["new", "paper", "example-paper", "--appendix", "--json"])).unwrap();
        let res = run_with(&ap_json, opts_demo).unwrap();
        assert_eq!(res.code, 0);
        let j: Value = serde_json::from_str(&res.stdout).unwrap();
        assert!(j["open"].as_str().unwrap().replace('\\', "/").ends_with("docs/example-paper/appendix.md"));

        // Figure clash with existing analysis figure (trend.png) -> exit 1.
        let fig_clash = parse_args(&v(&["new", "figure", "trend"])).unwrap();
        let res = run_with(&fig_clash, opts_demo).unwrap();
        assert_eq!(res.code, 1);
        assert!(res.stderr.contains("trend.pdf is already there"));

        // Table clash: placeholder summary.typ is allowed, foreign analysis table is refused.
        let tbl_ok = parse_args(&v(&["new", "table", "summary"])).unwrap();
        let res = run_with(&tbl_ok, opts_demo).unwrap();
        assert_eq!(res.code, 0, "stderr: {}", res.stderr);
        fs::write(root.join("demo/assets/tables/foreign.typ"), "// generated by ov_table\n").unwrap();
        let tbl_clash = parse_args(&v(&["new", "table", "foreign"])).unwrap();
        let res = run_with(&tbl_clash, opts_demo).unwrap();
        assert_eq!(res.code, 1);
        assert!(res.stderr.contains("foreign.typ is already there"));

        // env_needed becomes false once .venv and renv/activate.R exist.
        fs::create_dir_all(root.join("demo/.venv")).unwrap();
        fs::create_dir_all(root.join("demo/renv")).unwrap();
        fs::write(root.join("demo/renv/activate.R"), "").unwrap();
        let an_json = parse_args(&v(&["new", "analysis", "m2", "--engine", "python", "--json"])).unwrap();
        let res = run_with(&an_json, opts_demo).unwrap();
        assert_eq!(res.code, 0);
        let j: Value = serde_json::from_str(&res.stdout).unwrap();
        assert_eq!(j["env_needed"], Value::Bool(false));

        // Second Python analysis does not re-append requirements.txt.
        let an_py2 = parse_args(&v(&["new", "analysis", "m3", "--engine", "python", "--json"])).unwrap();
        let res = run_with(&an_py2, opts_demo).unwrap();
        assert_eq!(res.code, 0);
        let j: Value = serde_json::from_str(&res.stdout).unwrap();
        assert!(
            !j["made"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str().unwrap_or("").contains("requirements.txt"))
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_layout_conflicts_claude_fallback_and_template_overrides() {
        let root = tmp_dir("legacy");
        let user_dir = root.join("user-templates");
        let proj = root.join("proj");
        fs::create_dir_all(user_dir.join("project/en")).unwrap();
        fs::create_dir_all(&proj).unwrap();

        // Legacy project without [documents.docs], with old CLAUDE.md (no AGENTS.md).
        fs::write(
            proj.join("octavo.toml"),
            "lang = \"en\"\n\n[documents.papers]\nsrc = \"papers/*/paper.md\"\nappendix = \"papers/*/appendix.md\"\nprofile = \"paper\"\ntargets = [\"typst\"]\n",
        )
        .unwrap();
        fs::write(proj.join("CLAUDE.md"), "<!-- octavo:section common -->\n# Custom\n").unwrap();

        let opts = RunOpts {
            cwd: Some(&proj),
            user_templates_dir: Some(&user_dir),
            use_disk_bundled: false,
            today: Some("2026-12-08"),
            lang: "ja",
        };

        // Poster requires docs/ layout.
        let po = parse_args(&v(&["new", "poster", "p1"])).unwrap();
        let res = run_with(&po, opts).unwrap();
        assert_eq!(res.code, 1);
        assert!(res.stderr.contains("docs/ の置き方でしか作れない"));

        // Paper goes into papers/p1/paper.md and appends to CLAUDE.md.
        let p = parse_args(&v(&["new", "paper", "p1"])).unwrap();
        let res = run_with(&p, opts).unwrap();
        assert_eq!(res.code, 0, "stderr: {}", res.stderr);
        assert!(proj.join("papers/p1/paper.md").is_file());
        assert!(proj.join("papers/p1/main.typ").is_file());
        let claude = fs::read_to_string(proj.join("CLAUDE.md")).unwrap();
        assert!(claude.contains("<!-- octavo:section paper -->"));

        // Slides with same name "p1" collides with existing paper p1.
        let dup = parse_args(&v(&["new", "slides", "p1"])).unwrap();
        let res = run_with(&dup, opts).unwrap();
        assert_eq!(res.code, 1);
        assert!(res.stderr.contains("同じ名前の文書が既にある: p1"));

        // Slides with new name s1 triggers "not picking up" note.
        let s = parse_args(&v(&["new", "slides", "s1"])).unwrap();
        let res = run_with(&s, opts).unwrap();
        assert_eq!(res.code, 0);
        assert!(res.stdout.contains("documents が slides/*.md に一致していない"));

        // User template override applies during init.
        fs::write(user_dir.join("project/en/README.md"), "# CUSTOM @@NAME@@\n").unwrap();
        let init_cmd = parse_args(&v(&["init", "overridden", "--lang", "en"])).unwrap();
        let res = run_with(
            &init_cmd,
            RunOpts {
                cwd: Some(&root),
                user_templates_dir: Some(&user_dir),
                use_disk_bundled: false,
                today: Some("2026-12-08"),
                lang: "en",
            },
        )
        .unwrap();
        assert_eq!(res.code, 0);
        assert_eq!(
            fs::read_to_string(root.join("overridden/README.md")).unwrap(),
            "# CUSTOM overridden\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn every_scaffold_message_has_japanese_translation_with_matching_slots() {
        let msgs = [
            "(already there)",
            "made",
            "left alone",
            "unknown part: {part} (one of {allowed})",
            "({section} section)",
            "appended",
            "Wrote a project skeleton in {path}:",
            "Next:",
            "see whether the tools are there",
            "add a manuscript (as many as you like)",
            "add an analysis (.qmd)",
            "The working rules are in AGENTS.md; the manual is Octavo's guide.",
            "the analysis environment (.venv and renv)",
            "(put the raw data in data/raw/ and say where it came from in data/raw/README.md)",
            "typeset the example (fake data — for looking only)",
            "typeset it through to PDF",
            "name",
            "(for Python analyses)",
            "{path} (and .pdf — placeholders)",
            "(example entries)",
            "{path} is already there (a figure from the analysis?) — drawing {name}.typ would overwrite it. Pick another name",
            "draws it into {files}",
            "in a paper (from slides or lecture notes: ../{folder}/)",
            "{path} is already there (a table from the analysis?) — making {name}.csv would overwrite it. Pick another name",
            "fill it in (in VS Code, the Edit as a Table button; Excel works too)",
            "the caption line in the manuscript places it",
            "makes {files}",
            "which sections the two manuscripts still differ in",
            "typeset this language through to PDF",
            "unknown kind: {kind} (one of {allowed})",
            "that name will not do: {name} (no spaces, no / or \\, and it cannot start with a dot)",
            "unknown engine: {engine} (one of {allowed})",
            "--appendix and --tex are for papers only",
            "a {kind} needs the docs/ layout: run octavo migrate --docs first, or add [documents.docs] src = \"docs/*/\" to octavo.toml",
            "run it",
            "see the values it wrote",
            "octavo build <name> could not tell them apart — pick another",
            "documents in octavo.toml is not picking up {glob} — check it",
            "a document called {name} already exists ({path})",
            "the A4 handout, through to PDF",
            "the slides, one PDF per session",
            "just one session",
            "the slides, through to PDF",
            "the poster, through to PDF",
            "note",
            "typeset main.typ through to PDF",
            "a Word file for your coauthors",
            "add main.tex, to typeset with LaTeX",
            "add an appendix later",
        ];
        let slots = |s: &str| {
            let mut v: Vec<String> = s
                .split('{')
                .skip(1)
                .filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string()))
                .collect();
            v.sort();
            v
        };
        for en in msgs {
            let ja = crate::cli_json::ja_of(en)
                .unwrap_or_else(|| panic!("missing JA translation for: {en}"));
            assert_eq!(slots(en), slots(ja), "slot mismatch for: {en}");
        }
    }
}
