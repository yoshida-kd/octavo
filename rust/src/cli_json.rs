//! Native Rust implementation of the read-only `--json` CLI commands that the VS Code extension
//! reads frequently:
//!
//! - `octavo documents [--config PATH] --json`
//! - `octavo config [show] [--doc NAME] [--config PATH] --json`
//! - `octavo values [--unused] [--config PATH] --json`
//! - `octavo analysis [status] [--config PATH] --json`
//! - `octavo checkbib [--list] [--unused] [--config PATH] --json`
//! - `octavo migrate [--config PATH] --json`
//!
//! Ported from `octavo/cli.py` (`cmd_documents`, `cmd_config`, `cmd_values`, `cmd_analysis`,
//! `cmd_checkbib`, `cmd_migrate`, `pending_updates`), `octavo/confedit.py` (`KNOBS`, `SECTIONS`,
//! `show`), `octavo/jaforms.py` (bundled defaults), `octavo/values.py`, `octavo/analysis.py`,
//! `octavo/check.py`, `octavo/bib.py`, `octavo/handoff.py`, `octavo/configmove.py`,
//! `octavo/relocate.py`, `octavo/syntax.py`, `octavo/scaffold.py`, `octavo/rules_known.py`, and
//! `octavo/helpers.py`.
//!
//! Whenever Rust cannot guarantee byte-for-byte parity with Python (config refusal, unknown
//! arguments, `config set`/`unset`, `values --diff`, `analysis run`/`install`/`missing`/`prose`,
//! actual migrations, user template override for `japanese-forms.json`, unreadable/malformed
//! values JSON, etc.), it returns `Err(reason)` and `main.rs` hands the command unchanged to
//! Python.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode};
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::bib;
use crate::build::templates;
use crate::cli_json_known;
use crate::config::{self, Config, Document};
use crate::prepare::crossref;
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_strip, py_truthy};
use crate::prepare::values::{self as prep_values, py_float_str};
use crate::values as val_loader;

// ---------------------------------------------------------------- CLI argument parsing

/// A read-only `--json` CLI command that Rust can attempt to answer natively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Documents {
        config: Option<PathBuf>,
    },
    Config {
        config: Option<PathBuf>,
        doc: Option<String>,
    },
    Values {
        config: Option<PathBuf>,
    },
    /// `octavo values` without `--json`, and `octavo check values` (same output): the text report.
    ValuesText {
        config: Option<PathBuf>,
        unused: bool,
    },
    Analysis {
        config: Option<PathBuf>,
    },
    Checkbib {
        config: Option<PathBuf>,
    },
    /// `octavo lint` (or `check lint`) without `--json`: the text report (`lint.rs`).
    LintText {
        config: Option<PathBuf>,
    },
    /// `octavo check [--strict] [--verbose] [--anonymous] [--json] [--config PATH]` (`audit.rs`).
    Check {
        config: Option<PathBuf>,
        strict: bool,
        verbose: bool,
        anonymous: bool,
        json: bool,
    },
    /// `octavo checkbib` (or `check cites`) without `--json`: the text report.
    CheckbibText {
        config: Option<PathBuf>,
        list: bool,
        unused: bool,
    },
    Migrate {
        config: Option<PathBuf>,
    },
}

/// Parse arguments for `documents`, `config` (read-only `show`), `values`, `analysis` (status),
/// `checkbib`, or `migrate` (pending list) when `--json` is requested. Returns `None` for any
/// argument shape that should stay with Python.
pub fn parse_args(args: &[String]) -> Option<Command> {
    let head = args.first()?.as_str();
    let rest = &args[1..];
    match head {
        "documents" => parse_documents(rest),
        "config" => parse_config(rest),
        "values" => parse_values(rest),
        "check" => parse_check(rest),
        "lint" => parse_lint(rest),
        "analysis" => parse_analysis(rest),
        "checkbib" => parse_checkbib(rest),
        "migrate" => parse_migrate(rest),
        _ => None,
    }
}

pub(crate) fn parse_config_flag(args: &[String], i: usize) -> Option<(PathBuf, usize)> {
    let a = args[i].as_str();
    if a == "--config" || a == "-c" {
        let val = args.get(i + 1)?;
        if val.is_empty() || val.starts_with('-') {
            return None;
        }
        Some((PathBuf::from(val), i + 2))
    } else if let Some(val) = a.strip_prefix("--config=") {
        if val.is_empty() {
            return None;
        }
        Some((PathBuf::from(val), i + 1))
    } else if let Some(val) = a.strip_prefix("-c")
        && !val.is_empty()
    {
        Some((PathBuf::from(val), i + 1))
    } else {
        None
    }
}

fn parse_documents(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    json.then_some(Command::Documents { config })
}

fn parse_config(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut doc: Option<String> = None;
    let mut json = false;
    let mut saw_action = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if a == "--doc" {
            let val = args.get(i + 1)?;
            if val.is_empty() || val.starts_with('-') {
                return None;
            }
            doc = Some(val.clone());
            i += 2;
        } else if let Some(val) = a.strip_prefix("--doc=") {
            if val.is_empty() {
                return None;
            }
            doc = Some(val.to_string());
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else if a == "show" && !saw_action {
            saw_action = true;
            i += 1;
        } else {
            return None;
        }
    }
    json.then_some(Command::Config { config, doc })
}

fn parse_values(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut unused = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if a == "--unused" {
            // Does not affect `--json` output.
            unused = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    if json {
        Some(Command::Values { config })
    } else {
        Some(Command::ValuesText { config, unused })
    }
}

/// `octavo lint [--config PATH]` without `--json`.
fn parse_lint(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let (path, next) = parse_config_flag(args, i)?;
        config = Some(path);
        i = next;
    }
    Some(Command::LintText { config })
}

/// `octavo check` (whole-project audit, or `values`/`cites`/`lint` text reports).
fn parse_check(args: &[String]) -> Option<Command> {
    if args.first().map(String::as_str) == Some("lint") {
        return parse_lint(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("cites") {
        let (config, list, unused) = parse_checkbib_text_options(&args[1..])?;
        return Some(Command::CheckbibText { config, list, unused });
    }
    if args.first().map(String::as_str) == Some("values") {
        let mut config: Option<PathBuf> = None;
        let mut unused = false;
        let mut i = 1;
        while i < args.len() {
            let a = args[i].as_str();
            if a == "--unused" {
                unused = true;
                i += 1;
            } else if let Some((path, next)) = parse_config_flag(args, i) {
                config = Some(path);
                i = next;
            } else {
                return None;
            }
        }
        return Some(Command::ValuesText { config, unused });
    }
    // Whole-project `octavo check` (no part); `--json` gives the items, their places and the text.
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut strict = false;
    let mut verbose = false;
    let mut anonymous = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--strict" {
            strict = true;
            i += 1;
        } else if a == "--verbose" || a == "-v" {
            verbose = true;
            i += 1;
        } else if a == "--anonymous" {
            anonymous = true;
            i += 1;
        } else if a == "--json" {
            json = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    Some(Command::Check {
        config,
        strict,
        verbose,
        anonymous,
        json,
    })
}

fn parse_analysis(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut saw_action = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else if a == "status" && !saw_action {
            saw_action = true;
            i += 1;
        } else {
            return None;
        }
    }
    json.then_some(Command::Analysis { config })
}

fn parse_checkbib(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut list = false;
    let mut unused = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if a == "--list" {
            list = true;
            i += 1;
        } else if a == "--unused" {
            unused = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    if json {
        Some(Command::Checkbib { config })
    } else {
        Some(Command::CheckbibText { config, list, unused })
    }
}

/// The options of `check cites` / `checkbib` that the text report takes: `--list`, `--unused`,
/// and the config path.
fn parse_checkbib_text_options(args: &[String]) -> Option<(Option<PathBuf>, bool, bool)> {
    let mut config: Option<PathBuf> = None;
    let mut list = false;
    let mut unused = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--list" {
            list = true;
            i += 1;
        } else if a == "--unused" {
            unused = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    Some((config, list, unused))
}

fn parse_migrate(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    json.then_some(Command::Migrate { config })
}

// ---------------------------------------------------------------- Python JSON serializer

/// Serialize a `serde_json::Value` byte-for-byte like Python's
/// `json.dumps(val, ensure_ascii=False)`: `", "` and `": "` separators, non-ASCII UTF-8 kept
/// verbatim, control characters `< 0x20` escaped as `\b`/`\f`/`\n`/`\r`/`\t`/`\u00xx`, and floats
/// formatted like Python's `repr(float)` (`1523.0`, `0.1`, `1e-05`, `1e+16`).
pub fn py_json_dumps(v: &Value) -> String {
    let mut out = String::new();
    write_py_json(&mut out, v);
    out
}

/// JSON as `json.dumps` writes it by default: what is not ASCII as `\uXXXX`.
pub(crate) fn py_json_dumps_ascii(v: &Value) -> String {
    let json = py_json_dumps(v);
    let mut out = String::with_capacity(json.len());
    for ch in json.chars() {
        if ch.is_ascii() {
            out.push(ch);
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out
}

/// Like `py_json_dumps`, matching Python's `json.dumps(val, ensure_ascii=False, indent=1)`.
pub(crate) fn py_json_dumps_indent(v: &Value) -> String {
    py_json_dumps_indent_by(v, 1)
}

/// `json.dumps(val, ensure_ascii=False, indent=step)`.
pub(crate) fn py_json_dumps_indent_by(v: &Value, step: usize) -> String {
    let mut out = String::new();
    write_py_json_indent(&mut out, v, 0, step);
    out
}

fn write_py_json_indent(out: &mut String, v: &Value, depth: usize, step: usize) {
    match v {
        Value::Array(arr) if !arr.is_empty() => {
            out.push_str("[\n");
            let child_depth = depth + step;
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                for _ in 0..child_depth {
                    out.push(' ');
                }
                write_py_json_indent(out, item, child_depth, step);
            }
            out.push('\n');
            for _ in 0..depth {
                out.push(' ');
            }
            out.push(']');
        }
        Value::Object(map) if !map.is_empty() => {
            out.push_str("{\n");
            let child_depth = depth + step;
            for (idx, (k, val)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                for _ in 0..child_depth {
                    out.push(' ');
                }
                write_py_json_str(out, k);
                out.push_str(": ");
                write_py_json_indent(out, val, child_depth, step);
            }
            out.push('\n');
            for _ in 0..depth {
                out.push(' ');
            }
            out.push('}');
        }
        other => write_py_json(out, other),
    }
}

fn write_py_json(out: &mut String, v: &Value) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                let _ = write!(out, "{i}");
            } else if let Some(u) = n.as_u64() {
                let _ = write!(out, "{u}");
            } else if let Some(f) = n.as_f64() {
                out.push_str(&py_float_str(f));
            } else {
                out.push_str(&n.to_string());
            }
        }
        Value::String(s) => write_py_json_str(out, s),
        Value::Array(arr) => {
            out.push('[');
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                write_py_json(out, item);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (idx, (k, val)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                write_py_json_str(out, k);
                out.push_str(": ");
                write_py_json(out, val);
            }
            out.push('}');
        }
    }
}

fn write_py_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}


/// Python's whole table (`octavo/lang_ja.py`), English source -> Japanese. Written with
/// `python3 -c "import json; from octavo import lang_ja; open('rust/src/messages_ja.json', 'w')
/// .write(json.dumps(lang_ja.MESSAGES, ensure_ascii=False, indent=0) + '\n')"` (a test compares).
static JA_MESSAGES: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| serde_json::from_str(include_str!("messages_ja.json")).expect("messages_ja.json"));

pub(crate) fn ja_of(en: &str) -> Option<&'static str> {
    JA_MESSAGES.get(en).map(String::as_str)
}

pub(crate) fn tr<'a>(en: &'a str, lang: &str) -> &'a str {
    if lang == "ja" {
        ja_of(en).unwrap_or(en)
    } else {
        en
    }
}

static PLURAL_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\|([^{}|]*)\|([^{}|]*)\}(?!\})").unwrap());
static SLOT_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\}(?!\})").unwrap());

fn slot_value_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn slot_count(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_i64() {
        return Some(n);
    }
    if let Some(u) = v.as_u64() {
        return i64::try_from(u).ok();
    }
    slot_value_str(v).replace(',', "").parse::<i64>().ok()
}

pub(crate) fn tr_slots(en: &str, lang: &str, slots: &Map<String, Value>) -> String {
    let base = tr(en, lang);
    if slots.is_empty() {
        return base.to_string();
    }
    let after_plural = PLURAL_RE
        .replace_all(base, |caps: &fancy_regex::Captures<'_>| {
            let name = caps.get(1).unwrap().as_str();
            let one = caps.get(2).unwrap().as_str();
            let other = caps.get(3).unwrap().as_str();
            match slots.get(name) {
                Some(v) => {
                    let form = if slot_count(v) == Some(1) { one } else { other };
                    form.replace('#', &slot_value_str(v))
                }
                None => caps.get(0).unwrap().as_str().to_string(),
            }
        })
        .into_owned();
    SLOT_RE
        .replace_all(&after_plural, |caps: &fancy_regex::Captures<'_>| {
            let name = caps.get(1).unwrap().as_str();
            match slots.get(name) {
                Some(v) => slot_value_str(v),
                None => caps.get(0).unwrap().as_str().to_string(),
            }
        })
        .into_owned()
}

pub(crate) fn tr_pairs(en: &str, lang: &str, slots: &[(&str, &str)]) -> String {
    let mut map = Map::with_capacity(slots.len());
    for &(k, v) in slots {
        map.insert(k.to_string(), Value::String(v.to_string()));
    }
    tr_slots(en, lang, &map)
}

// ---------------------------------------------------------------- shared file/config helpers

pub(crate) fn load_config(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<Config, &'static str> {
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

pub(crate) fn read_text_universal(path: &Path) -> Result<String, &'static str> {
    let bytes = fs::read(path).map_err(|_| "cannot read manuscript file")?;
    let s = String::from_utf8(bytes).map_err(|_| "non-UTF-8 manuscript file")?;
    if s.contains('\r') {
        Ok(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Ok(s)
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ---------------------------------------------------------------- execution entry points

/// Execute a parsed native `--json` command using the current working directory and environment
/// language. Returns `Ok((stdout, exit_code))` or `Err(reason)` to hand off to Python.
pub fn run(cmd: &Command) -> Result<(String, ExitCode), &'static str> {
    let lang = crate::i18n::language();
    let (out, code) = run_with(cmd, None, lang)?;
    Ok((out, ExitCode::from(code)))
}

/// Execute a parsed native `--json` command with an explicit working directory (for in-process
/// tests) and language (`"en"` or `"ja"`).
pub fn run_with(
    cmd: &Command,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    match cmd {
        Command::Documents { config } => run_documents(config.as_deref(), cwd),
        Command::Config { config, doc } => run_config(config.as_deref(), doc.as_deref(), cwd, lang),
        Command::Values { config } => run_values(config.as_deref(), cwd, lang),
        Command::ValuesText { config, unused } => {
            run_values_text(config.as_deref(), cwd, lang, *unused)
        }
        Command::Analysis { config } => run_analysis(config.as_deref(), cwd),
        Command::Checkbib { config } => run_checkbib(config.as_deref(), cwd, lang),
        Command::CheckbibText {
            config,
            list,
            unused,
        } => run_checkbib_text(config.as_deref(), cwd, lang, *list, *unused),
        Command::Check {
            config,
            strict,
            verbose,
            anonymous,
            json,
        } => crate::audit::run_text(
            config.as_deref(),
            cwd,
            lang,
            *strict,
            *verbose,
            *anonymous,
            *json,
        ),
        Command::LintText { config } => crate::lint::run_text(config.as_deref(), cwd, lang),
        Command::Migrate { config } => run_migrate(config.as_deref(), cwd, lang),
    }
}

// ---------------------------------------------------------------- `octavo documents --json`

fn run_documents(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let mut rows: Vec<Value> = Vec::with_capacity(cfg.documents.len());

    for d in &cfg.documents {
        let view = cfg
            .for_document(d)
            .map_err(|_| "config::for_document refused")?;
        let exists = d.src.is_file();
        let mut handouts = false;
        let mut parts: Vec<Value> = Vec::new();
        // Per backend, the line ranges its PDF leaves out (the preview does not search them).
        let mut hidden = Map::new();
        if exists {
            let text = read_text_universal(&d.src)?;
            for name in config::backend_names() {
                let b = config::backend_attrs(name).ok_or("config: unknown backend")?;
                let keep = crate::build::keep_for(b, &d.profile, false);
                let keep: HashSet<&str> = keep.iter().map(String::as_str).collect();
                let spans = md::hidden_spans(&text, &keep, b.keeps_notes)
                    .into_iter()
                    .map(|(a, z)| serde_json::json!([a, z]))
                    .collect();
                hidden.insert(name.to_string(), Value::Array(spans));
            }
        }


        if d.sessions && exists {
            let text = read_text_universal(&d.src)?;
            handouts = d.profile == "handout" && md::has_session_markers(&text);
            for (key, title, start, end) in md::section_spans(&text) {
                let mut part = Map::new();
                part.insert("name".into(), Value::String(format!("{}-{key}", d.name)));
                part.insert("key".into(), Value::String(key));
                part.insert("title".into(), Value::String(title));
                part.insert("start_line".into(), Value::Number((start as u64).into()));
                part.insert("end_line".into(), Value::Number((end as u64).into()));
                parts.push(Value::Object(part));
            }
        }

        let mut row = Map::new();
        row.insert("name".into(), Value::String(d.name.clone()));
        row.insert("src".into(), Value::String(path_str(&d.src)));
        row.insert("rel".into(), Value::String(cfg.rel(&d.src)));
        row.insert(
            "appendix".into(),
            d.appendix
                .as_ref()
                .map_or(Value::Null, |p| Value::String(path_str(p))),
        );
        row.insert("profile".into(), Value::String(d.profile.clone()));
        row.insert(
            "targets".into(),
            Value::Array(d.targets.iter().cloned().map(Value::String).collect()),
        );
        row.insert(
            "outputs".into(),
            Value::Array(d.outputs().into_iter().map(Value::String).collect()),
        );
        row.insert("sessions".into(), Value::Bool(d.sessions));
        row.insert(
            "layout".into(),
            Value::String(if d.profile == "paper" { "own" } else { "builtin" }.into()),
        );
        row.insert("split_slides".into(), Value::Bool(d.sessions));
        row.insert("exists".into(), Value::Bool(exists));
        row.insert("parts".into(), Value::Array(parts));
        row.insert("handouts".into(), Value::Bool(handouts));
        row.insert(
            "translation_of".into(),
            d.translation_of
                .as_ref()
                .map_or(Value::Null, |s| Value::String(s.clone())),
        );
        row.insert(
            "lang".into(),
            view.values.get("lang").cloned().unwrap_or(Value::Null),
        );
        row.insert("hidden".into(), Value::Object(hidden));
        rows.push(Value::Object(row));
    }

    let mut top = Map::new();
    top.insert("root".into(), Value::String(path_str(&cfg.root)));
    top.insert(
        "config".into(),
        cfg.source
            .as_ref()
            .map_or(Value::Null, |p| Value::String(path_str(p))),
    );
    top.insert("documents".into(), Value::Array(rows));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}

// ---------------------------------------------------------------- `octavo config [--doc] --json`

pub(crate) struct Knob {
    pub(crate) key: &'static str,
    section: &'static str,
    pub(crate) kind: &'static str,
    label: &'static str,
    pub(crate) choices: &'static [Option<&'static str>],
    pub(crate) docs: &'static [&'static str],
    pub(crate) project: bool,
}

const SLIDE_DOCS: &[&str] = &["slides", "handout"];
const SLIDE_AND_PAPER: &[&str] = &["slides", "handout", "paper"];
const SLIDE_AND_POSTER: &[&str] = &["slides", "handout", "poster"];
const ALL_DOCS: &[&str] = &["paper", "slides", "handout", "poster"];

const CSL_CHOICES: &[Option<&str>] = &[
    Some("chicago-author-date"),
    Some("apa"),
    Some("american-political-science-association"),
    Some("american-sociological-association"),
    Some("modern-language-association"),
    Some("chicago-note-bibliography"),
    Some("american-medical-association"),
    Some("ieee"),
    Some("vancouver"),
    Some("nature"),
];

pub(crate) const JA_FORM_CHOICES: &[&str] = &["standard", "fullwidth", "period"];
const JA_FORM_SAMPLES: &[&str] = &[
    "山田太郎・田中花子（2020）「題」『誌名』12（3）: 1\u{2013}20.",
    "山田太郎・田中花子（2020）「題」『誌名』12巻3号、1\u{2013}20頁。",
    "山田太郎・田中花子．2020．「題」『誌名』12巻3号、1\u{2013}20頁。",
];

pub(crate) const KNOBS: &[Knob] = &[
    Knob {
        key: "lang",
        section: "document",
        kind: "choice",
        label: "Language of the documents",
        choices: &[Some("ja"), Some("en")],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "reference_section_title",
        section: "citations",
        kind: "text",
        label: "Heading of the reference list",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "csl",
        section: "citations",
        kind: "suggest",
        label: "Citation style (CSL)",
        choices: CSL_CHOICES,
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "zotero_collection",
        section: "literature",
        kind: "collections",
        label: "Main Zotero collection (the .bib)",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "zotero_linked",
        section: "literature",
        kind: "collections",
        label: "Linked Zotero collections (surveys)",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "zotero_write",
        section: "literature",
        kind: "bool",
        label: "Let octavo bib tidy change the Zotero collection",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "ai_url",
        section: "ai",
        kind: "text",
        label: "AI address (OpenAI-compatible, e.g. http://localhost:11434/v1)",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "ai_model",
        section: "ai",
        kind: "text",
        label: "AI model",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "writing",
        section: "writing",
        kind: "packs",
        label: "Writing rule packs (general first)",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "writing_off",
        section: "writing",
        kind: "list",
        label: "Writing rules turned off",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "outputs",
        section: "document",
        kind: "multi",
        label: "What to make",
        choices: &[], // filled from config::output_names()
        docs: ALL_DOCS,
        project: false,
    },
    Knob {
        key: "sessions",
        section: "document",
        kind: "bool",
        label: "Made of sessions (one deck each)",
        choices: &[],
        docs: ALL_DOCS,
        project: false,
    },
    Knob {
        key: "slides_select",
        section: "slides",
        kind: "choice",
        label: "What goes on the slides",
        choices: &[Some("all"), Some("marked")],
        docs: SLIDE_AND_PAPER,
        project: false,
    },
    Knob {
        key: "appendix_separate",
        section: "document",
        kind: "bool",
        label: "Appendix as a separate PDF",
        choices: &[],
        docs: &["paper", "handout"],
        project: true,
    },
    Knob {
        key: "appendix_after_references",
        section: "document",
        kind: "bool",
        label: "Appendix after the reference list",
        choices: &[],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "crossref_numbering",
        section: "document",
        kind: "choice",
        label: "Numbers of figures and tables",
        choices: &[None, Some("document"), Some("section")],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "slides_bibliography",
        section: "slides",
        kind: "choice",
        label: "References of the slides",
        choices: &[None, Some("slide"), Some("sheet"), Some("both"), Some("off")],
        docs: SLIDE_AND_PAPER,
        project: true,
    },
    Knob {
        key: "slides_aspect",
        section: "slides",
        kind: "choice",
        label: "Aspect ratio",
        choices: &[Some("16-9"), Some("4-3")],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slides_accent",
        section: "slides",
        kind: "color",
        label: "Accent colour",
        choices: &[],
        docs: SLIDE_AND_POSTER,
        project: true,
    },
    Knob {
        key: "slides_running_header",
        section: "slides",
        kind: "bool",
        label: "Section name in the top-left corner",
        choices: &[],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slides_section_slides",
        section: "slides",
        kind: "bool",
        label: "Divider slide for each section",
        choices: &[],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slides_numbering",
        section: "slides",
        kind: "choice",
        label: "Heading numbers",
        choices: &[None, Some("1."), Some("1.1")],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slide_level",
        section: "slides",
        kind: "int",
        label: "Heading level of one slide (# count; empty = from the manuscript)",
        choices: &[],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slide_deeper_headings",
        section: "slides",
        kind: "choice",
        label: "Headings deeper than a slide (subheading = inside it, slide = one each)",
        choices: &[Some("subheading"), Some("slide")],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "citations_by_language",
        section: "citations",
        kind: "bool",
        label: "Japanese and English works in their own forms",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "japanese_citation_form",
        section: "citations",
        kind: "choice",
        label: "Form of Japanese works",
        choices: &[], // filled from JA_FORM_CHOICES / JA_FORM_SAMPLES
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "date_format",
        section: "document",
        kind: "suggest",
        label: "Date format",
        choices: &[
            Some("%Y年%-m月%-d日"),
            Some("%Y-%m-%d"),
            Some("%B %-d, %Y"),
            Some("%-d %B %Y"),
        ],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "first_section",
        section: "handout",
        kind: "int",
        label: "Number of the first section",
        choices: &[],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "toc",
        section: "handout",
        kind: "bool",
        label: "Table of contents",
        choices: &[],
        docs: &["handout"],
        project: false,
    },
    Knob {
        key: "pagebreak",
        section: "handout",
        kind: "choice",
        label: "New page at",
        choices: &[Some("session"), Some("section"), None],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "font",
        section: "handout",
        kind: "text",
        label: "Body font",
        choices: &[],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "fontsize",
        section: "handout",
        kind: "choice",
        label: "Font size",
        choices: &[Some("10pt"), Some("10.5pt"), Some("11pt"), Some("12pt")],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "poster_size",
        section: "poster",
        kind: "suggest",
        label: "Paper size",
        choices: &[Some("a0"), Some("a1"), Some("a2"), Some("b0"), Some("b1")],
        docs: &["poster"],
        project: true,
    },
    Knob {
        key: "poster_select",
        section: "poster",
        kind: "choice",
        label: "What goes on the poster",
        choices: &[Some("all"), Some("marked")],
        docs: &["poster", "paper", "handout"],
        project: false,
    },
    Knob {
        key: "poster_orientation",
        section: "poster",
        kind: "choice",
        label: "Orientation",
        choices: &[Some("portrait"), Some("landscape")],
        docs: &["poster"],
        project: true,
    },
    Knob {
        key: "poster_grid",
        section: "poster",
        kind: "suggest",
        label: "Grid (columns x rows)",
        choices: &[Some("2x3"), Some("3x2"), Some("3x3"), Some("2x4")],
        docs: &["poster"],
        project: true,
    },
    Knob {
        key: "word_limit",
        section: "limits",
        kind: "int",
        label: "Word limit (text)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
    Knob {
        key: "char_limit",
        section: "limits",
        kind: "int",
        label: "Character limit (text)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
    Knob {
        key: "abstract_word_limit",
        section: "limits",
        kind: "int",
        label: "Word limit (abstract)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
    Knob {
        key: "abstract_char_limit",
        section: "limits",
        kind: "int",
        label: "Character limit (abstract)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
];

fn section_label(section: &str) -> &'static str {
    match section {
        "document" => "Documents",
        "citations" => "Citations",
        "handout" => "PDF (built-in layout)",
        "slides" => "Slides",
        "poster" => "Poster",
        "limits" => "Submission limits",
        "writing" => "Writing",
        "ai" => "AI",
        "literature" => "Zotero",
        _ => "",
    }
}

fn has_user_jaforms_override() -> bool {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.is_some_and(|b| {
        b.join("octavo/templates/citations/japanese-forms.json")
            .is_file()
    })
}

fn choices_and_samples(k: &Knob) -> (Vec<Value>, Vec<Value>) {
    if k.key == "japanese_citation_form" {
        let choices = JA_FORM_CHOICES
            .iter()
            .map(|s| Value::String((*s).to_string()))
            .collect();
        let samples = JA_FORM_SAMPLES
            .iter()
            .map(|s| Value::String((*s).to_string()))
            .collect();
        return (choices, samples);
    }
    if k.key == "outputs" {
        let choices = config::output_names()
            .into_iter()
            .map(|s| Value::String(s.to_string()))
            .collect();
        return (choices, Vec::new());
    }
    let choices = k
        .choices
        .iter()
        .map(|c| c.map_or(Value::Null, |s| Value::String(s.to_string())))
        .collect();
    (choices, Vec::new())
}

pub(crate) fn confedit_show(cfg: &Config, doc: Option<&Document>, lang: &str) -> Result<Vec<Value>, &'static str> {
    let mut rows = Vec::new();
    if let Some(doc) = doc {
        let view = cfg
            .for_document(doc)
            .map_err(|_| "config::for_document refused")?;
        for k in KNOBS {
            if !k.docs.contains(&doc.profile.as_str()) {
                continue;
            }
            let (mut value, mut default) = match k.key {
                "outputs" => (
                    Value::Array(doc.outputs().into_iter().map(Value::String).collect()),
                    Value::Array(
                        doc.config_outputs()
                            .into_iter()
                            .map(Value::String)
                            .collect(),
                    ),
                ),
                "sessions" => (Value::Bool(doc.sessions), Value::Bool(false)),
                _ => (
                    view.values.get(k.key).cloned().unwrap_or(Value::Null),
                    cfg.values.get(k.key).cloned().unwrap_or(Value::Null),
                ),
            };
            if k.key == "toc" {
                if value.is_null() {
                    value = Value::Bool(doc.sessions);
                }
                if default.is_null() {
                    default = Value::Bool(doc.sessions);
                }
            }
            let (choices, samples) = choices_and_samples(k);
            let explicit = view.doc_explicit.contains(k.key)
                || (k.key == "outputs" && view.doc_explicit.contains("targets"));

            let mut row = Map::new();
            row.insert("key".into(), Value::String(k.key.into()));
            row.insert("section".into(), Value::String(k.section.into()));
            row.insert(
                "section_label".into(),
                Value::String(tr(section_label(k.section), lang).into()),
            );
            row.insert("label".into(), Value::String(tr(k.label, lang).into()));
            row.insert("kind".into(), Value::String(k.kind.into()));
            row.insert("choices".into(), Value::Array(choices));
            row.insert("samples".into(), Value::Array(samples));
            row.insert("value".into(), value);
            row.insert("default".into(), default);
            row.insert("explicit".into(), Value::Bool(explicit));
            rows.push(Value::Object(row));
        }
        return Ok(rows);
    }

    for k in KNOBS {
        if !k.project {
            continue;
        }
        let (choices, samples) = choices_and_samples(k);
        let value = cfg
            .values
            .get(k.key)
            .cloned()
            .ok_or("missing project config key")?;
        let default = config::default_value(k.key).cloned().unwrap_or(Value::Null);
        let explicit = cfg.explicit.contains(k.key);

        let mut row = Map::new();
        row.insert("key".into(), Value::String(k.key.into()));
        row.insert("section".into(), Value::String(k.section.into()));
        row.insert(
            "section_label".into(),
            Value::String(tr(section_label(k.section), lang).into()),
        );
        row.insert("label".into(), Value::String(tr(k.label, lang).into()));
        row.insert("kind".into(), Value::String(k.kind.into()));
        row.insert("choices".into(), Value::Array(choices));
        row.insert("samples".into(), Value::Array(samples));
        row.insert("value".into(), value);
        row.insert("default".into(), default);
        row.insert("explicit".into(), Value::Bool(explicit));
        rows.push(Value::Object(row));
    }
    Ok(rows)
}

fn run_config(
    config_arg: Option<&Path>,
    doc_name: Option<&str>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    if has_user_jaforms_override() {
        return Err("user japanese-forms.json override present");
    }
    let cfg = load_config(config_arg, cwd)?;
    let doc = match doc_name {
        Some(name) => Some(cfg.document(name).map_err(|_| "config::document refused")?),
        None => None,
    };
    let path = match &doc {
        Some(d) => d.src.clone(),
        None => cfg.source.clone().ok_or("missing config source")?,
    };
    let rows = confedit_show(&cfg, doc.as_ref(), lang)?;

    let mut top = Map::new();
    top.insert("config".into(), Value::String(path_str(&path)));
    top.insert(
        "document".into(),
        doc.map_or(Value::Null, |d| Value::String(d.name)),
    );
    top.insert("settings".into(), Value::Array(rows));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}

// ---------------------------------------------------------------- `octavo values --json`

/// Port of `octavo/inputs.py::PREFIX`: `([A-Za-z][A-Za-z0-9_-]+):(?![/\\]{2})(.*)\Z`.
fn split_input_prefix(pat: &str) -> Option<(&str, &str)> {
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

fn has_glob_magic(s: &str) -> bool {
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

fn expand_analysis_pats(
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

static QMD_FM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---[ \t]*\n(.*?)\n---[ \t]*(?:\n|\z)").unwrap());
static QMD_OCTAVO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\Aoctavo\s*:\s*\z").unwrap());
static QMD_ITEM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s*-\s+(.*)\z").unwrap());
static QMD_KV_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\s+(manual|deps)\s*:\s*(.*)\z").unwrap());

/// Port of `octavo/analysis.py::qmd_settings`.
fn qmd_settings(src: &Path) -> (Option<bool>, Vec<String>) {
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

fn value_string_list(v: Option<&Value>) -> Result<Vec<String>, &'static str> {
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

fn dedup_preserve_order<T: Eq + std::hash::Hash + Clone>(items: Vec<T>) -> Vec<T> {
    let mut seen = HashSet::with_capacity(items.len());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

/// Port of `octavo/analysis.py::units`.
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

/// Port of `octavo/analysis.py::orphan_results`.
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

pub(crate) fn has_unported_str_value(v: &Value) -> bool {
    match v {
        Value::Object(_) => true,
        Value::Array(items) => items
            .iter()
            .any(|x| matches!(x, Value::Object(_) | Value::Array(_))),
        _ => false,
    }
}

pub(crate) fn render_values_warning(msg: &val_loader::Msg, lang: &str) -> String {
    let prefix = format!("{}{} ", tr("[values]", lang), tr("[warning]", lang));
    format!("{prefix}{}", tr_slots(&msg.text, lang, &msg.slots))
}

/// What `octavo values` works out from the values files and the manuscripts. Shared by the
/// `--json` output and the text output (`run_values_text`).
struct ValuesReport {
    values_dir: String,
    /// `(name, rendered text, source file, note)` in the order the values files give them.
    values: Vec<(String, String, String, String)>,
    /// Warnings from loading the values files, already in the display language.
    warnings: Vec<String>,
    /// Name -> the labels (document names, `name(appendix)`) of the places that use it.
    referenced: Map<String, Value>,
    missing: Vec<String>,
    unused: Vec<String>,
    orphans: Vec<String>,
    placeholder: Vec<String>,
    /// How many `*.json` files the values folder has (`valmod.files`).
    files: usize,
}

/// Labels of the places a name is used in (`refs.get(k, [])` in Python).
fn referenced_labels(refs: &Map<String, Value>, name: &str) -> Vec<String> {
    match refs.get(name) {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn values_report(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<ValuesReport, &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let values_dir_str = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or("missing values_dir")?;
    let values_dir = Path::new(values_dir_str);
    let value_float_format = cfg
        .values
        .get("value_float_format")
        .and_then(Value::as_str)
        .ok_or("non-string value_float_format")?
        .to_string();
    let value_thousands_sep = cfg
        .values
        .get("value_thousands_sep")
        .is_some_and(py_truthy);

    let loaded = val_loader::load_ordered_strict(values_dir)
        .map_err(|()| "unreadable or invalid values JSON")?;
    let vals = loaded.values;
    let warn_msgs = loaded.warnings;

    for (_, v) in &vals {
        if has_unported_str_value(&v.value) {
            return Err("complex JSON value in values file");
        }
    }

    let val_cfg = prep_values::Config {
        values_dir: values_dir.to_path_buf(),
        value_thousands_sep,
        value_float_format,
    };

    let mut refs: Map<String, Value> = Map::new();
    for (name, src, is_appendix) in cfg.sources() {
        let label = if is_appendix {
            format!("{name}({})", tr("appendix", lang))
        } else {
            name
        };
        let text = read_text_universal(&src)?;
        for k in prep_values::referenced(&text) {
            let entry = refs.entry(k).or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(list) = entry {
                list.push(Value::String(label.clone()));
            }
        }
    }

    let val_names: HashSet<&str> = vals.iter().map(|(k, _)| k.as_str()).collect();
    let mut missing: Vec<String> = refs
        .keys()
        .filter(|k| !val_names.contains(k.as_str()))
        .cloned()
        .collect();
    missing.sort();

    let mut unused: Vec<String> = vals
        .iter()
        .filter(|(k, _)| !refs.contains_key(k))
        .map(|(k, _)| k.clone())
        .collect();
    unused.sort();

    let orphans = orphan_results(&cfg, values_dir)?;
    let placeholder = val_loader::placeholder_files(values_dir);
    let files = val_loader::files(values_dir).len();
    let warnings: Vec<String> = warn_msgs
        .iter()
        .map(|m| render_values_warning(m, lang))
        .collect();

    let values = vals
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                prep_values::render(v, "", &val_cfg),
                v.source.clone(),
                v.note.clone(),
            )
        })
        .collect();

    Ok(ValuesReport {
        values_dir: values_dir_str.to_string(),
        values,
        warnings,
        referenced: refs,
        missing,
        unused,
        orphans,
        placeholder,
        files,
    })
}

fn run_values(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let r = values_report(config_arg, cwd, lang)?;

    let mut vals_obj = Map::with_capacity(r.values.len());
    for (k, text, source, note) in &r.values {
        let mut entry = Map::new();
        entry.insert("text".into(), Value::String(text.clone()));
        entry.insert("source".into(), Value::String(source.clone()));
        entry.insert("note".into(), Value::String(note.clone()));
        vals_obj.insert(k.clone(), Value::Object(entry));
    }

    let exit_code = if r.missing.is_empty() { 0 } else { 1 };

    let mut top = Map::new();
    top.insert("values_dir".into(), Value::String(r.values_dir));
    top.insert("values".into(), Value::Object(vals_obj));
    top.insert("referenced".into(), Value::Object(r.referenced));
    top.insert(
        "missing".into(),
        Value::Array(r.missing.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "unused".into(),
        Value::Array(r.unused.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "orphans".into(),
        Value::Array(r.orphans.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "placeholder".into(),
        Value::Array(r.placeholder.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "warnings".into(),
        Value::Array(r.warnings.into_iter().map(Value::String).collect()),
    );

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, exit_code))
}

/// `octavo check values` / `octavo values` without `--json`: port of `cli.py::cmd_values`'s
/// text branch (and `cmd_check` for `values`). Every line is `print`ed in Python, so each one
/// ends with a newline; the `'\n' + …` lines start with one blank line.
fn run_values_text(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
    unused_flag: bool,
) -> Result<(String, u8), &'static str> {
    let r = values_report(config_arg, cwd, lang)?;
    let sep = if lang == "ja" { "、" } else { ", " };
    let mut out = String::new();

    for w in &r.warnings {
        let _ = writeln!(out, "{w}");
    }
    if !r.placeholder.is_empty() {
        let slots = slot_map(&[
            ("files", Value::String(r.placeholder.join(sep))),
            ("n", Value::from(r.placeholder.len())),
        ]);
        let _ = writeln!(
            out,
            "{} {}",
            tr("[placeholder]", lang),
            tr_slots(
                "{files} {n|is|are} still the starter values octavo wrote.",
                lang,
                &slots
            )
        );
        let _ = writeln!(
            out,
            "  {}\n",
            tr(
                "Building now would put fake numbers in the text -> octavo analysis run",
                lang
            )
        );
    }
    let slots = slot_map(&[
        ("n", Value::from(r.values.len())),
        ("path", Value::String(r.values_dir.clone())),
        ("files", Value::from(r.files)),
    ]);
    let _ = writeln!(
        out,
        "{}\n",
        tr_slots(
            "{n} {n|value|values} in {path} ({files} {files|file|files})",
            lang,
            &slots
        )
    );

    let mut sorted = r.values.clone();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, text, source, note) in &sorted {
        let labels = referenced_labels(&r.referenced, k);
        let where_ = if labels.is_empty() {
            "—".to_string()
        } else {
            labels.join(sep)
        };
        let note = if note.is_empty() {
            String::new()
        } else {
            format!("  « {note} »")
        };
        let _ = writeln!(
            out,
            "  {k:<24} {text:>14}   {source} -> {where_}{note}"
        );
    }

    if !r.missing.is_empty() {
        let _ = writeln!(
            out,
            "\n{}",
            tr("in the text but with no value (left as they are):", lang)
        );
        for k in &r.missing {
            let labels = referenced_labels(&r.referenced, k).join(sep);
            let _ = writeln!(out, "  {{{{{k}}}}}  {labels}");
        }
        let _ = writeln!(
            out,
            "  -> {}",
            tr(
                "run the analysis with octavo analysis run, and check the spelling of the names",
                lang
            )
        );
    }

    if unused_flag && !r.unused.is_empty() {
        let _ = writeln!(out, "\n{}", tr("values nothing uses:", lang));
        for k in &r.unused {
            let _ = writeln!(out, "  {k}");
        }
    }

    // `_say_orphans`
    if !r.orphans.is_empty() {
        let _ = writeln!(out, "\n{}", tr("value files with no matching .qmd:", lang));
        for name in &r.orphans {
            let _ = writeln!(out, "  {name}");
        }
        let _ = writeln!(
            out,
            "  -> {}",
            tr(
                "if you deleted or renamed the .qmd, delete this too (stale numbers keep reaching the text). If you wrote it by hand, leave it",
                lang
            )
        );
    }

    if r.missing.is_empty() {
        let _ = writeln!(out, "\n{}", tr("every {{…}} in the text resolves", lang));
    }

    let code = if r.missing.is_empty() { 0 } else { 1 };
    Ok((out, code))
}

pub(crate) fn slot_map(items: &[(&str, Value)]) -> Map<String, Value> {
    items
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

// ---------------------------------------------------------------- `octavo analysis --json`

pub(crate) const STAMP_NAME: &str = ".analysis-stamp.json";

static CHUNK_LANG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*`{3,}\s*\{\s*([A-Za-z]+)").unwrap());
static ENGINE_FM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---[ \t]*\n(.*?)\n---").unwrap());
static ENGINE_JUPYTER_RE: LazyLock<Regex> =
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

fn py_to_float(v: Option<&Value>) -> Option<f64> {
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

/// Port of `octavo/analysis.py::engine`.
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

/// Port of `octavo/analysis.py::engines`.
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

/// Port of `octavo/analysis.py::quarto_version`.
fn quarto_version() -> Option<String> {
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

fn run_analysis(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let units = analysis_units(&cfg)?;
    let stamp = read_stamp(&cfg);

    let mut rows = Vec::with_capacity(units.len());
    let mut stale_count = 0usize;
    for u in &units {
        let exists = u.src.is_file();
        let stale = if exists {
            is_stale(&cfg, u, &stamp)
        } else {
            true
        };
        if stale {
            stale_count += 1;
        }
        let k = analysis_key(&cfg, &u.src);
        let rec = stamp.get(&k).and_then(Value::as_object);
        let rendered_at = rec
            .and_then(|m| m.get("rendered_at"))
            .cloned()
            .unwrap_or(Value::Null);
        let unmatched: Vec<Value> = u
            .unmatched
            .iter()
            .map(|(dep, why)| {
                let mut m = Map::new();
                m.insert("dep".into(), Value::String(dep.clone()));
                m.insert("why".into(), Value::String((*why).to_string()));
                Value::Object(m)
            })
            .collect();

        let mut row = Map::new();
        row.insert("key".into(), Value::String(k));
        row.insert("src".into(), Value::String(path_str(&u.src)));
        row.insert("exists".into(), Value::Bool(exists));
        row.insert("stale".into(), Value::Bool(stale));
        row.insert("manual".into(), Value::Bool(u.manual));
        row.insert("deps".into(), Value::Number((u.deps.len() as u64).into()));
        row.insert("unmatched".into(), Value::Array(unmatched));
        row.insert(
            "engine".into(),
            if exists {
                Value::String(qmd_engine(&u.src).to_string())
            } else {
                Value::Null
            },
        );
        row.insert("rendered_at".into(), rendered_at);
        rows.push(Value::Object(row));
    }

    let mut top = Map::new();
    top.insert(
        "quarto".into(),
        quarto_version().map_or(Value::Null, Value::String),
    );
    top.insert("units".into(), Value::Array(rows));
    top.insert("stale".into(), Value::Number((stale_count as u64).into()));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}

// ---------------------------------------------------------------- `octavo checkbib --json`

fn calculate_ratio(matches: usize, length: usize) -> f64 {
    if length > 0 {
        (2.0 * matches as f64) / (length as f64)
    } else {
        1.0
    }
}

/// Exact port of CPython's `difflib.get_close_matches(word, possibilities, n=1, cutoff=0.75)`.
pub(crate) fn difflib_close_match(word: &str, possibilities: &[&str], cutoff: f64) -> Option<String> {
    let b: Vec<char> = word.chars().collect();
    let lb = b.len();

    let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
    let mut fullbcount: HashMap<char, usize> = HashMap::new();
    for (i, &ch) in b.iter().enumerate() {
        b2j.entry(ch).or_default().push(i);
        *fullbcount.entry(ch).or_insert(0) += 1;
    }
    if lb >= 200 {
        let ntest = lb / 100 + 1;
        b2j.retain(|_, idxs| idxs.len() <= ntest);
    }

    let mut best: Option<(f64, &str)> = None;
    let empty: [usize; 0] = [];

    for &cand in possibilities {
        let a: Vec<char> = cand.chars().collect();
        let la = a.len();
        if calculate_ratio(la.min(lb), la + lb) < cutoff {
            continue;
        }
        // quick_ratio
        let mut avail: HashMap<char, usize> = HashMap::new();
        let mut qmatches = 0usize;
        for &ch in &a {
            let numb = match avail.get(&ch) {
                Some(&n) => n,
                None => fullbcount.get(&ch).copied().unwrap_or(0),
            };
            avail.insert(ch, numb.saturating_sub(1));
            if numb > 0 {
                qmatches += 1;
            }
        }
        if calculate_ratio(qmatches, la + lb) < cutoff {
            continue;
        }

        // get_matching_blocks (matching CPython's SequenceMatcher with isjunk=None)
        let mut queue: Vec<(usize, usize, usize, usize)> = vec![(0, la, 0, lb)];
        let mut blocks: Vec<(usize, usize, usize)> = Vec::new();
        while let Some((alo, ahi, blo, bhi)) = queue.pop() {
            let mut besti = alo;
            let mut bestj = blo;
            let mut bestsize = 0usize;
            let mut j2len: HashMap<usize, usize> = HashMap::new();
            for (i, ch) in a.iter().enumerate().take(ahi).skip(alo) {
                let mut newj2len: HashMap<usize, usize> = HashMap::new();
                let indices = b2j.get(ch).map_or(&empty[..], Vec::as_slice);
                for &j in indices {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let prev = if j > 0 {
                        j2len.get(&(j - 1)).copied().unwrap_or(0)
                    } else {
                        0
                    };
                    let k = prev + 1;
                    newj2len.insert(j, k);
                    if k > bestsize {
                        besti = i + 1 - k;
                        bestj = j + 1 - k;
                        bestsize = k;
                    }
                }
                j2len = newj2len;
            }
            while besti > alo && bestj > blo && a[besti - 1] == b[bestj - 1] {
                besti -= 1;
                bestj -= 1;
                bestsize += 1;
            }
            while besti + bestsize < ahi
                && bestj + bestsize < bhi
                && a[besti + bestsize] == b[bestj + bestsize]
            {
                bestsize += 1;
            }
            if bestsize > 0 {
                blocks.push((besti, bestj, bestsize));
                if alo < besti && blo < bestj {
                    queue.push((alo, besti, blo, bestj));
                }
                if besti + bestsize < ahi && bestj + bestsize < bhi {
                    queue.push((besti + bestsize, ahi, bestj + bestsize, bhi));
                }
            }
        }
        let matches: usize = blocks.iter().map(|&(_, _, k)| k).sum();
        let score = calculate_ratio(matches, la + lb);
        if score >= cutoff {
            let replace = match best {
                None => true,
                Some((bs, bx)) => score > bs || (score == bs && cand > bx),
            };
            if replace {
                best = Some((score, cand));
            }
        }
    }

    best.map(|(_, s)| s.to_string())
}

static DOI_URL_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\Ahttps?://(?:dx\.)?doi\.org/").unwrap());

/// Port of `octavo/handoff.py::unchecked`.
fn handoff_unchecked(
    cfg: &Config,
    entries: &bib::Entries,
    cited: &BTreeSet<String>,
) -> Result<Vec<(String, String, String)>, &'static str> {
    let inbox = cfg.root.join("literature").join("priorwork");
    if !inbox.is_dir() {
        return Ok(Vec::new());
    }
    let mut card_files: Vec<PathBuf> = fs::read_dir(&inbox)
        .map_err(|_| "cannot read priorwork inbox")?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".cards.json"))
        })
        .collect();
    card_files.sort();
    if card_files.is_empty() {
        return Ok(Vec::new());
    }

    let mut by_doi: HashMap<String, String> = HashMap::new();
    for (k, v) in entries {
        let Some(e) = v.as_object() else {
            continue;
        };
        let raw_doi = e.get("doi").and_then(Value::as_str).unwrap_or("");
        let lower = py_strip(raw_doi).to_lowercase();
        let doi = DOI_URL_PREFIX_RE.replace(&lower, "").into_owned();
        if !doi.is_empty() && !by_doi.contains_key(&doi) {
            by_doi.insert(doi, k.clone());
        }
    }

    let mut cards_by_key: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for p in card_files {
        let Ok(bytes) = fs::read(&p) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if m.get("format").and_then(Value::as_str) != Some("priorwork-cards") {
            continue;
        }
        let fname = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let survey = match m.get("survey").and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => fname.split('.').next().unwrap_or("").to_string(),
        };
        let Some(papers) = m.get("papers").and_then(Value::as_array) else {
            continue;
        };
        for c_val in papers {
            let Some(c) = c_val.as_object() else {
                continue;
            };
            let Some(ckey) = c.get("key").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                continue;
            };
            let evidence = match c.get("evidence").and_then(Value::as_str) {
                Some(s) if !s.is_empty() => s.to_string(),
                _ => "unchecked".to_string(),
            };
            let doi = py_strip(c.get("doi").and_then(Value::as_str).unwrap_or("")).to_lowercase();
            let mut keys: Vec<String> = vec![ckey.to_string()];
            if !doi.is_empty()
                && let Some(mapped) = by_doi.get(&doi)
                && mapped != ckey
            {
                keys.push(mapped.clone());
            }
            for k in keys {
                cards_by_key
                    .entry(k)
                    .or_default()
                    .push((evidence.clone(), survey.clone()));
            }
        }
    }

    let rank = |ev: &str| match ev {
        "unchecked" => 0usize,
        "abstract" => 1usize,
        "fulltext" => 2usize,
        _ => 0usize,
    };

    let mut out = Vec::new();
    for k in cited {
        let Some(cs) = cards_by_key.get(k) else {
            continue;
        };
        if cs.is_empty() || cs.iter().any(|(ev, _)| ev == "fulltext") {
            continue;
        }
        // Python `max` returns the first element with the highest key.
        let mut best_idx = 0usize;
        let mut best_rank = rank(&cs[0].0);
        for (i, (ev, _)) in cs.iter().enumerate().skip(1) {
            let r = rank(ev);
            if r > best_rank {
                best_rank = r;
                best_idx = i;
            }
        }
        out.push((k.clone(), cs[best_idx].0.clone(), cs[best_idx].1.clone()));
    }
    Ok(out)
}

/// The report `octavo checkbib --json` prints (as a value), its exit code, and whether
/// `zotero_collection` is set (the text report mentions Zotero then).
pub(crate) fn checkbib_top(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(Map<String, Value>, u8, bool), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let bib_file_str = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .ok_or("missing bib_file")?;
    let bib_path = Path::new(bib_file_str);

    // TOML cannot represent tuple keys `(key, issue)`, so whatever a table there holds accepts nothing
    let accepted_map: HashMap<(String, String), String> = match cfg.values.get("bib_accepted") {
        None | Some(Value::Null) => HashMap::new(),
        Some(Value::Object(_)) => HashMap::new(),
        _ => return Err("non-empty bib_accepted"),
    };

    let entries = bib::parse(bib_path);

    let cfg_lang = cfg
        .values
        .get("lang")
        .and_then(Value::as_str)
        .unwrap_or("ja");
    let cfg_envs = cfg.values.get("theorem_envs").and_then(Value::as_object);
    let envs = crossref::theorem_envs(cfg_envs, cfg_lang).ok_or("invalid theorem_envs")?;
    let kind_strings = crossref::kinds_of(Some(&envs));
    let kind_refs: Vec<&str> = kind_strings.iter().map(String::as_str).collect();

    let mut per_doc: Map<String, Value> = Map::new();
    let mut cited: BTreeSet<String> = BTreeSet::new();
    for (_, src, _) in cfg.sources() {
        let text = read_text_universal(&src)?;
        let keys = md::cited_keys(&text, Some(&kind_refs));
        per_doc.insert(
            cfg.rel(&src),
            Value::Array(keys.iter().cloned().map(Value::String).collect()),
        );
        cited.extend(keys);
    }

    let mut entries_out: Map<String, Value> = Map::new();
    for (k, v) in &entries {
        let Some(e) = v.as_object() else {
            continue;
        };
        let mut row = Map::new();
        row.insert("key".into(), Value::String(k.clone()));
        row.insert(
            "type".into(),
            Value::String(
                e.get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ),
        );
        row.insert(
            "authors".into(),
            Value::String(bib::narrative_authors(e, "en")),
        );
        row.insert("year".into(), Value::String(bib::year(e)));
        row.insert(
            "title".into(),
            Value::String(
                e.get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ),
        );
        entries_out.insert(k.clone(), Value::Object(row));
    }

    let missing: Vec<String> = cited
        .iter()
        .filter(|k| !entries.contains_key(*k))
        .cloned()
        .collect();
    let priorwork: Vec<String> = missing
        .iter()
        .filter(|k| k.starts_with("PRIORWORK:"))
        .cloned()
        .collect();
    let unchecked = handoff_unchecked(&cfg, &entries, &cited)?;

    let entry_keys: Vec<&str> = entries.keys().map(String::as_str).collect();
    let mut suggestions: Map<String, Value> = Map::new();
    for k in &missing {
        if let Some(near) = difflib_close_match(k, &entry_keys, 0.75) {
            suggestions.insert(k.clone(), Value::String(near));
        }
    }

    let duplicates: Vec<Value> = bib::duplicates(&entries)
        .into_iter()
        .map(|(a, b)| Value::Array(vec![Value::String(a), Value::String(b)]))
        .collect();

    let (bad, accepted) = bib::problems(&entries, &cited, &accepted_map, lang);
    let problems_out: Vec<Value> = bad
        .into_iter()
        .map(|(k, w, d)| {
            let mut m = Map::new();
            m.insert("key".into(), Value::String(k));
            m.insert("issue".into(), Value::String(tr(w, lang).to_string()));
            m.insert("detail".into(), Value::String(d));
            m.insert("accepted".into(), Value::Bool(false));
            m.insert("reason".into(), Value::String(String::new()));
            Value::Object(m)
        })
        .collect();
    let accepted_out: Vec<Value> = accepted
        .into_iter()
        .map(|(k, w, d)| {
            let reason = bib::accepted_reason(&accepted_map, &k, w)
                .unwrap_or("")
                .to_string();
            let mut m = Map::new();
            m.insert("key".into(), Value::String(k));
            m.insert("issue".into(), Value::String(tr(w, lang).to_string()));
            m.insert("detail".into(), Value::String(d));
            m.insert("accepted".into(), Value::Bool(true));
            m.insert("reason".into(), Value::String(reason));
            Value::Object(m)
        })
        .collect();

    let mut unused: Vec<String> = entries
        .keys()
        .filter(|k| !cited.contains(*k))
        .cloned()
        .collect();
    unused.sort();

    let exit_code = if missing.is_empty() { 0 } else { 1 };

    let mut top = Map::new();
    top.insert("bib_file".into(), Value::String(bib_file_str.to_string()));
    top.insert(
        "entry_count".into(),
        Value::Number((entries.len() as u64).into()),
    );
    top.insert("entries".into(), Value::Object(entries_out));
    top.insert(
        "cited".into(),
        Value::Array(cited.into_iter().map(Value::String).collect()),
    );
    top.insert("cited_by_doc".into(), Value::Object(per_doc));
    top.insert(
        "missing".into(),
        Value::Array(missing.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "priorwork".into(),
        Value::Array(priorwork.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "unchecked".into(),
        Value::Array(
            unchecked
                .into_iter()
                .map(|(k, ev, sv)| {
                    Value::Array(vec![
                        Value::String(k),
                        Value::String(ev),
                        Value::String(sv),
                    ])
                })
                .collect(),
        ),
    );
    top.insert("suggestions".into(), Value::Object(suggestions));
    top.insert("duplicates".into(), Value::Array(duplicates));
    top.insert("problems".into(), Value::Array(problems_out));
    top.insert("accepted".into(), Value::Array(accepted_out));
    top.insert(
        "unused".into(),
        Value::Array(unused.into_iter().map(Value::String).collect()),
    );

    let zotero_set = cfg
        .values
        .get("zotero_collection")
        .is_some_and(py_truthy);
    Ok((top, exit_code, zotero_set))
}

fn run_checkbib(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let (top, code, _) = checkbib_top(config_arg, cwd, lang)?;
    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, code))
}

/// `octavo checkbib` / `octavo check cites` without `--json`: port of `check.py::run` (`--list`
/// and `--unused` as `cmd_checkbib` passes them). Reads the same report as the `--json` output.
pub(crate) fn run_checkbib_text(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
    show_list: bool,
    show_unused: bool,
) -> Result<(String, u8), &'static str> {
    let (top, _, zotero_set) = checkbib_top(config_arg, cwd, lang)?;
    let top_v = Value::Object(top.clone());
    let mut out = String::new();

    let bib_file = json_str(&top_v, "bib_file");
    let entry_count = top.get("entry_count").and_then(Value::as_u64).unwrap_or(0);
    if entry_count == 0 {
        let _ = writeln!(
            out,
            "{}",
            tr_slots(
                "the bibliography is unreadable or empty: {path}",
                lang,
                &slot_map(&[("path", Value::String(bib_file))])
            )
        );
        return Ok((out, 1));
    }

    let name = Path::new(&bib_file)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "{name}: {}",
        tr_slots(
            "{n} {n|entry|entries}",
            lang,
            &slot_map(&[("n", Value::from(entry_count))])
        )
    );
    let cited = json_strs(&top_v, "cited");
    if let Some(per_doc) = top.get("cited_by_doc").and_then(Value::as_object) {
        for (fname, keys) in per_doc {
            let n = keys.as_array().map_or(0, Vec::len);
            let _ = writeln!(
                out,
                "  {fname}: {}",
                tr_slots("{n} {n|citation|citations}", lang, &slot_map(&[("n", Value::from(n))]))
            );
        }
    }
    let _ = writeln!(
        out,
        "{}",
        tr_slots(
            "total (without duplicates): {n}",
            lang,
            &slot_map(&[("n", Value::from(cited.len()))])
        )
    );

    let missing = json_strs(&top_v, "missing");
    let priorwork = json_strs(&top_v, "priorwork");
    let suggestions = top.get("suggestions").and_then(Value::as_object);
    let entries = top.get("entries").and_then(Value::as_object);
    let problems = json_rows(&top_v, "problems");
    let accepted = json_rows(&top_v, "accepted");
    let unused = json_strs(&top_v, "unused");
    let duplicates = top
        .get("duplicates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let unchecked = top
        .get("unchecked")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !unchecked.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[note]", lang),
            tr_slots(
                "{n} cited {n|paper was|papers were} checked by Priorwork only against the abstract or not at all — read {n|it|them} before leaning on {n|it|them}:",
                lang,
                &slot_map(&[("n", Value::from(unchecked.len()))])
            )
        );
        for row in &unchecked {
            let cols: Vec<&str> = row
                .as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("")).collect())
                .unwrap_or_default();
            let (k, ev, survey) = (
                cols.first().copied().unwrap_or(""),
                cols.get(1).copied().unwrap_or(""),
                cols.get(2).copied().unwrap_or(""),
            );
            let _ = writeln!(out, "   {k:<28} {ev}  ({survey})");
        }
    }

    if !priorwork.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[Priorwork]", lang),
            tr_slots(
                "{n} {n|paper is|papers are} not in the .bib yet: add {n|it|them} to Zotero, octavo bib pull, then octavo priorwork resolve",
                lang,
                &slot_map(&[("n", Value::from(priorwork.len()))])
            )
        );
        for k in &priorwork {
            let _ = writeln!(out, "   {}", k.strip_prefix("PRIORWORK:").unwrap_or(k));
        }
    }

    let plain: Vec<&String> = missing.iter().filter(|k| !priorwork.contains(k)).collect();
    if !plain.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[fatal]", lang),
            tr_slots(
                "{n} {n|key is|keys are} not in the .bib — {n|it typesets|they typeset} as ??",
                lang,
                &slot_map(&[("n", Value::from(plain.len()))])
            )
        );
        for k in &plain {
            let near = suggestions
                .and_then(|m| m.get(k.as_str()))
                .and_then(Value::as_str)
                .unwrap_or("");
            if near.is_empty() {
                let _ = writeln!(out, "   {k}");
            } else {
                let _ = writeln!(
                    out,
                    "   {k}   {}",
                    tr_slots("did you mean: {key}", lang, &slot_map(&[("key", Value::String(near.to_string()))]))
                );
            }
        }
        if zotero_set {
            let _ = writeln!(
                out,
                "   {}",
                tr(
                    "octavo bib tidy looks for them in Zotero and adds them to the main collection",
                    lang
                )
            );
        }
    }

    if !duplicates.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[careful]", lang),
            tr_slots(
                "{n} {n|pair looks|pairs look} like the same reference twice",
                lang,
                &slot_map(&[("n", Value::from(duplicates.len()))])
            )
        );
        for pair in &duplicates {
            let cols: Vec<&str> = pair
                .as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("")).collect())
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "   {}  /  {}",
                cols.first().copied().unwrap_or(""),
                cols.get(1).copied().unwrap_or("")
            );
        }
    }

    if !problems.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[bib flaws]", lang),
            tr_slots(
                "{n} — fix {n|it|them} in Zotero and export again",
                lang,
                &slot_map(&[("n", Value::from(problems.len()))])
            )
        );
        for p in &problems {
            let _ = writeln!(
                out,
                "   {:<28} {}  {}",
                json_str(p, "key"),
                json_str(p, "issue"),
                json_str(p, "detail")
            );
        }
    }
    if !accepted.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[accepted]", lang),
            tr_slots(
                "{n} — listed in bib_accepted as not worth fixing",
                lang,
                &slot_map(&[("n", Value::from(accepted.len()))])
            )
        );
        for p in &accepted {
            let _ = writeln!(
                out,
                "   {:<28} {}  … {}",
                json_str(p, "key"),
                json_str(p, "issue"),
                json_str(p, "reason")
            );
        }
    }

    let row_of = |k: &str| entries.and_then(|m| m.get(k)).and_then(Value::as_object);
    let row_str = |row: &Map<String, Value>, field: &str| {
        row.get(field).and_then(Value::as_str).unwrap_or("").to_string()
    };

    if show_unused {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[unused]", lang),
            tr_slots(
                "{n} {n|is|are} in the .bib but never cited ({n|it does|they do} not reach the output)",
                lang,
                &slot_map(&[("n", Value::from(unused.len()))])
            )
        );
        for k in unused.iter().take(60) {
            let (authors, year) = row_of(k).map_or((String::new(), String::new()), |r| {
                (row_str(r, "authors"), row_str(r, "year"))
            });
            let _ = writeln!(out, "   {k:<28} {authors} {year}");
        }
        if unused.len() > 60 {
            let _ = writeln!(
                out,
                "   {}",
                tr_slots(
                    "… and {n} more",
                    lang,
                    &slot_map(&[("n", Value::from(unused.len() - 60))])
                )
            );
        }
    }

    if show_list {
        let _ = writeln!(out, "\n{}", tr("References cited:", lang));
        for k in &cited {
            match row_of(k) {
                Some(r) => {
                    let title: String = row_str(r, "title").chars().take(44).collect();
                    let _ = writeln!(
                        out,
                        "   {k:<28} {:<26} {}  {title}",
                        row_str(r, "authors"),
                        row_str(r, "year")
                    );
                }
                None => {
                    let _ = writeln!(out, "   {k:<28} ?");
                }
            }
        }
    }

    let problem_count = missing.len() + problems.len();
    let _ = writeln!(
        out,
        "\n{}",
        if problem_count == 0 {
            tr("nothing wrong", lang).to_string()
        } else {
            tr_slots(
                "{n} to deal with",
                lang,
                &slot_map(&[("n", Value::from(problem_count))])
            )
        }
    );
    let code = if missing.is_empty() { 0 } else { 1 };
    Ok((out, code))
}

fn json_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn json_strs(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn json_rows(v: &Value, key: &str) -> Vec<Value> {
    v.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
}

// ---------------------------------------------------------------- `octavo migrate --json`

static SYNTAX_FENCE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\s*(```|~~~)").unwrap());
static SYNTAX_COMMENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
pub(crate) static SYNTAX_SESSION_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.session(?:\s[^}]*)?)\}\s*\z").unwrap()
});
pub(crate) static SYNTAX_SLIDE_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.slide(?:\s[^}]*)?)\}\s*\z").unwrap()
});
pub(crate) static SYNTAX_DIV_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(:{3,})\s*(?:\{([^}]*)\}|([A-Za-z][\w.-]*))\s*\z").unwrap()
});
pub(crate) static SYNTAX_DIV_CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A:{3,}\s*\z").unwrap());
static SYNTAX_NO_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\.no-title(?:\s|$)").unwrap());
static SYNTAX_SESSION_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)#([\w.:-]+)").unwrap());
static SYNTAX_SESSION_DROP_CLASS: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?:^|\s)\.session(?=\s|$)").unwrap());
static SYNTAX_SESSION_DROP_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)#[\w.:-]+").unwrap());
static SYNTAX_SESSION_DROP_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:^|\s)(?:title|subtitle|date|author|institute)=(?:"[^"]*"|\S+)"#).unwrap()
});
static SYNTAX_SLIDE_DROP_CLASS: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?:^|\s)\.(?:slide|no-title)(?=\s|$)").unwrap());
static SYNTAX_SLIDE_DROP_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:^|\s)title=(?:"[^"]*"|\S+)"#).unwrap());
static SYNTAX_HANDOUT_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?<![\w-])(\.?)(handout-only|only-handout|no-handout|not-handout)(?![\w-])")
        .unwrap()
});
pub(crate) static SYNTAX_SPAN_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\]\{)([^}]*)(\})").unwrap());
static SECTION_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^<!-- octavo:section ([\w-]+) -->\s*$").unwrap());
static MULTI_NL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());

fn attr_value(attr: &str, key: &str) -> Option<String> {
    let pat = format!(
        r#"(?:^|\s){}=(?:"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+))"#,
        regex::escape(key)
    );
    let re = Regex::new(&pat).ok()?;
    let caps = re.captures(attr)?;
    let raw = caps
        .get(1)
        .or_else(|| caps.get(2))
        .or_else(|| caps.get(3))?
        .as_str();
    Some(raw.replace("\\\"", "\""))
}

pub(crate) fn syntax_session_line(attr: &str) -> Option<String> {
    let rest1 = SYNTAX_SESSION_DROP_CLASS.replace_all(attr, " ");
    let rest2 = SYNTAX_SESSION_DROP_ID.replace_all(&rest1, " ");
    let rest3 = SYNTAX_SESSION_DROP_KV.replace_all(&rest2, " ");
    if !py_strip(&rest3).is_empty() {
        return None;
    }
    let title = attr_value(attr, "title").unwrap_or_default();
    if title.contains('}') || title.contains('{') {
        return None;
    }
    let mut attrs: Vec<String> = Vec::new();
    if let Some(m) = SYNTAX_SESSION_ID.captures(attr) {
        attrs.push(format!("#{}", &m[1]));
    }
    for k in ["subtitle", "date", "author", "institute"] {
        if let Some(v) = attr_value(attr, k) {
            if v.contains('"') {
                return None;
            }
            attrs.push(format!("{k}=\"{v}\""));
        }
    }
    if attrs.is_empty() {
        Some(format!("\\session{{{title}}}"))
    } else {
        Some(format!("\\session{{{title}}} {{{}}}", attrs.join(" ")))
    }
}

pub(crate) fn syntax_newslide(attr: &str) -> Option<String> {
    let rest1 = SYNTAX_SLIDE_DROP_CLASS.replace_all(attr, " ");
    let rest2 = SYNTAX_SLIDE_DROP_TITLE.replace_all(&rest1, " ");
    if !py_strip(&rest2).is_empty() {
        return None;
    }
    if SYNTAX_NO_TITLE.is_match(attr) {
        return Some("\\newslide{}".to_string());
    }
    let Some(title) = attr_value(attr, "title") else {
        return Some("\\newslide".to_string());
    };
    let trimmed = py_strip(&title);
    if trimmed.is_empty() {
        return Some("\\newslide".to_string());
    }
    if title.contains('{') || title.contains('}') {
        return None;
    }
    Some(format!("\\newslide{{{trimmed}}}"))
}

pub(crate) fn syntax_empty_until_close(lines: &[&str], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < lines.len() && py_strip(lines[j]).is_empty() {
        j += 1;
    }
    if j < lines.len() && SYNTAX_DIV_CLOSE.is_match(lines[j]) {
        Some(j)
    } else {
        None
    }
}

pub(crate) fn syntax_hidden_lines(text: &str) -> HashSet<usize> {
    let mut out = HashSet::new();
    let mut fence: Option<&str> = None;
    for (i, line) in text.split('\n').enumerate() {
        if let Some(caps) = SYNTAX_FENCE_LINE.captures(line) {
            let mark = caps.get(1).unwrap().as_str();
            fence = if fence == Some(mark) {
                None
            } else {
                fence.or(Some(mark))
            };
            out.insert(i);
        } else if fence.is_some() {
            out.insert(i);
        }
    }
    for m in SYNTAX_COMMENT_RE.find_iter(text) {
        let a = text[..m.start()].bytes().filter(|&b| b == b'\n').count();
        let extra = m.as_str().bytes().filter(|&b| b == b'\n').count();
        for ln in a..=a + extra {
            out.insert(ln);
        }
    }
    out
}

pub(crate) fn fix_handout_classes(s: &str) -> String {
    SYNTAX_HANDOUT_RE
        .replace_all(s, |caps: &fancy_regex::Captures<'_>| {
            let dot = caps.get(1).unwrap().as_str();
            let repl = match caps.get(2).unwrap().as_str() {
                "handout-only" | "only-handout" => "no-slides",
                "no-handout" | "not-handout" => "slides-only",
                other => other,
            };
            format!("{dot}{repl}")
        })
        .into_owned()
}

fn points_at_agents(text: &str) -> bool {
    let first = text
        .split('\n')
        .map(py_strip)
        .find(|ln| !ln.is_empty())
        .unwrap_or("");
    first == "@AGENTS.md"
}

pub(crate) fn check_old_config(root: &Path) -> bool {
    root.join("octavo.config.py").is_file() && !root.join("octavo.toml").exists()
}

pub(crate) fn check_migrate_instructions(root: &Path) -> Result<bool, &'static str> {
    if root.join("AGENTS.md").is_file() {
        return Ok(false);
    }
    let claude = root.join("CLAUDE.md");
    if !claude.is_file() {
        return Ok(false);
    }
    let text = read_text_universal(&claude)?;
    Ok(!points_at_agents(&text))
}

fn relocate_plan_names(cfg: &Config) -> Result<Vec<String>, &'static str> {
    let mut names = Vec::new();
    let docs_dir = cfg.root.join("docs");
    for doc in &cfg.documents {
        if doc.derived || !doc.src.is_file() {
            continue;
        }
        if doc.src.strip_prefix(&cfg.root).is_err() {
            continue;
        }
        if docs_dir.join(&doc.name).exists() {
            continue;
        }
        // Python's `relocate.plan` reads the file as UTF-8.
        let _ = read_text_universal(&doc.src)?;
        names.push(doc.name.clone());
    }
    Ok(names)
}

pub(crate) fn instruction_file(root: &Path) -> Result<Option<PathBuf>, &'static str> {
    let agents = root.join("AGENTS.md");
    if agents.is_file() {
        return Ok(Some(agents));
    }
    let claude = root.join("CLAUDE.md");
    if claude.is_file() {
        let text = read_text_universal(&claude)?;
        if !points_at_agents(&text) {
            return Ok(Some(claude));
        }
    }
    Ok(None)
}

fn section_fingerprint(text: &str, root_name: &str) -> String {
    let norm = if text.contains('\r') {
        text.replace("\r\n", "\n")
    } else {
        text.to_string()
    };
    let mut trimmed = norm.trim_end_matches(is_py_ws).to_string();
    if !root_name.is_empty() {
        trimmed = trimmed
            .replace(&format!("\"{root_name}\""), "\"@@NAME@@\"")
            .replace(&format!("「{root_name}」"), "「@@NAME@@」");
    }
    hex_sha256(trimmed.as_bytes())
}

fn load_claude_section_template(name: &str, root: &Path) -> Result<Option<String>, &'static str> {
    let rel = format!("claude/en/{name}.md");
    Ok(templates::read_template(&rel, Some(root)).ok())
}

pub(crate) struct RulesStatus {
    pub(crate) file_name: String,
    /// The file as it is, and with its sections replaced
    pub(crate) old: String,
    pub(crate) new: String,
    pub(crate) changed: Vec<String>,
    edited: Vec<String>,
}

/// Port of `octavo/scaffold.py::rules_update` + `rules_edited`.
/// Returns `Some(RulesStatus)` when an instruction file exists.
pub(crate) fn rules_update_and_edited(root: &Path) -> Result<Option<RulesStatus>, &'static str> {
    let Some(p) = instruction_file(root)? else {
        return Ok(None);
    };
    let file_name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let old = read_text_universal(&p)?;
    let marks: Vec<(usize, String, String)> = SECTION_LINE_RE
        .captures_iter(&old)
        .map(|c| {
            let m = c.get(0).unwrap();
            (
                m.start(),
                m.as_str().trim_end_matches(is_py_ws).to_string(),
                c[1].to_string(),
            )
        })
        .collect();
    if marks.is_empty() {
        return Ok(Some(RulesStatus {
            file_name,
            new: old.clone(),
            old,
            changed: Vec::new(),
            edited: Vec::new(),
        }));
    }

    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut changed: Vec<String> = Vec::new();
    let mut new = String::with_capacity(old.len());

    for (i, (start, marker_line, name)) in marks.iter().enumerate() {
        let end = marks.get(i + 1).map_or(old.len(), |&(s, _, _)| s);
        let part = &old[*start..end];
        if i == 0 {
            new.push_str(&old[..*start]);
        }
        new.push_str(part); // unless it is replaced below
        let Some(raw_tpl) = load_claude_section_template(name, root)? else {
            continue;
        };
        let rendered = MULTI_NL_RE
            .replace_all(&raw_tpl.replace("@@NAME@@", &root_name), "\n\n")
            .into_owned();
        if !rendered.starts_with(marker_line.as_str()) {
            continue;
        }
        let tail = if i + 1 < marks.len() { "\n\n" } else { "\n" };
        let frag = format!("{}{tail}", rendered.trim_end_matches('\n'));
        if frag.trim_end_matches(is_py_ws) != part.trim_end_matches(is_py_ws) {
            changed.push(name.clone());
            new.truncate(new.len() - part.len());
            new.push_str(&frag);
        }
    }

    let mut edited: Vec<String> = Vec::new();
    for (i, (start, _, name)) in marks.iter().enumerate() {
        if !changed.contains(name) {
            continue;
        }
        let end = marks.get(i + 1).map_or(old.len(), |&(s, _, _)| s);
        let part = &old[*start..end];
        let mark = section_fingerprint(part, &root_name);
        if !cli_json_known::is_known_rule_section(name, &mark) {
            edited.push(name.clone());
        }
    }

    Ok(Some(RulesStatus {
        file_name,
        old,
        new,
        changed,
        edited,
    }))
}

pub(crate) fn helper_fingerprint(data: &[u8]) -> String {
    let mut norm = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i] == b'\r' && i + 1 < data.len() && data[i + 1] == b'\n' {
            norm.push(b'\n');
            i += 2;
        } else {
            norm.push(data[i]);
            i += 1;
        }
    }
    hex_sha256(&norm)
}

pub(crate) fn load_helper_template_bytes(rel: &str, root: &Path) -> Result<Vec<u8>, &'static str> {
    templates::read_template_bytes(rel, Some(root)).ok_or("missing helper template")
}

/// (name, language, template) (`helpers.HELPERS`)
pub(crate) const HELPERS: &[(&str, &str, &str)] = &[
    ("octavo.R", "r", "analysis/common/analysis/octavo.R"),
    (
        "octavo_helper.py",
        "python",
        "analysis/python/analysis/octavo_helper.py",
    ),
];

/// Port of `octavo/helpers.py::status`.
pub(crate) fn helpers_status(cfg: &Config) -> Result<Vec<(&'static str, PathBuf, &'static str)>, &'static str> {
    let used = analysis_engines(cfg)?;
    let mut out = Vec::with_capacity(HELPERS.len());
    for &(name, hlang, template) in HELPERS {
        let path = cfg.root.join("analysis").join(name);
        let new_bytes = load_helper_template_bytes(template, &cfg.root)?;
        if !path.is_file() {
            let state = if used.contains(hlang) {
                "missing"
            } else {
                "unused"
            };
            out.push((name, path, state));
            continue;
        }
        let mine_bytes = fs::read(&path).map_err(|_| "cannot read analysis helper")?;
        let mine = helper_fingerprint(&mine_bytes);
        let current = helper_fingerprint(&new_bytes);
        let state = if mine == current {
            "current"
        } else if cli_json_known::is_known_helper(name, &mine) {
            "old"
        } else {
            "edited"
        };
        out.push((name, path, state));
    }
    Ok(out)
}

fn run_migrate(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let root = cfg.root.as_path();
    let mut updates: Vec<Value> = Vec::new();
    let mut notes: Vec<Value> = Vec::new();

    let mut add = |key: &str, args: &[&str], label: String, detail: String| {
        let mut m = Map::new();
        m.insert("key".into(), Value::String(key.to_string()));
        m.insert(
            "args".into(),
            Value::Array(args.iter().map(|s| Value::String((*s).to_string())).collect()),
        );
        m.insert("label".into(), Value::String(label));
        m.insert("detail".into(), Value::String(detail));
        updates.push(Value::Object(m));
    };

    if check_old_config(root) {
        add(
            "config",
            &["--toml"],
            tr("Turn octavo.config.py into octavo.toml", lang).to_string(),
            String::new(),
        );
    }
    if check_migrate_instructions(root)? {
        add(
            "instructions",
            &[],
            tr("Move the rules from CLAUDE.md to AGENTS.md", lang).to_string(),
            String::new(),
        );
    }
    let moves = relocate_plan_names(&cfg)?;
    if !moves.is_empty() {
        add(
            "docs",
            &["--docs"],
            tr("Move the manuscripts into docs/", lang).to_string(),
            moves.join(", "),
        );
    }
    let syntax_files: Vec<String> = crate::migrate::plan_all(&cfg, lang)?
        .iter()
        .flat_map(|(_, plans)| plans)
        .filter(|p| !p.changes.is_empty())
        .map(|p| cfg.rel(&p.path))
        .collect();
    if !syntax_files.is_empty() {
        add(
            "syntax",
            &["--syntax"],
            tr("Rewrite the older notation in the manuscripts", lang).to_string(),
            syntax_files.join(", "),
        );
    }
    if let Some(RulesStatus {
        file_name,
        changed,
        edited,
        ..
    }) = rules_update_and_edited(root)?
        && !changed.is_empty()
    {
        if changed.iter().any(|n| !edited.contains(n)) {
            let mut slots = Map::new();
            slots.insert("file".into(), Value::String(file_name.clone()));
            add(
                "rules",
                &["--rules"],
                tr_slots(
                    "Replace Octavo's sections of {file} with the current ones",
                    lang,
                    &slots,
                ),
                changed.join(", "),
            );
        }
        if !edited.is_empty() {
            let mut slots = Map::new();
            slots.insert("file".into(), Value::String(file_name));
            slots.insert("names".into(), Value::String(edited.join(", ")));
            slots.insert("n".into(), Value::Number((edited.len() as u64).into()));
            notes.push(Value::String(tr_slots(
                "{file}: the {names} {n|section has|sections have} your own edits, so {n|it is|they are} not counted; octavo migrate --rules --dry-run shows what replacing {n|it|them} would change",
                lang,
                &slots,
            )));
        }
    }
    let helper_states = helpers_status(&cfg)?;
    let old_helpers: Vec<&str> = helper_states
        .iter()
        .filter(|&&(_, _, st)| st == "old" || st == "missing")
        .map(|&(name, _, _)| name)
        .collect();
    if !old_helpers.is_empty() {
        add(
            "helper",
            &["--helper"],
            tr("Update the analysis helper", lang).to_string(),
            old_helpers.join(", "),
        );
    }
    for (_, path, st) in helper_states {
        if st == "edited" {
            let mut slots = Map::new();
            slots.insert("file".into(), Value::String(cfg.rel(&path)));
            notes.push(Value::String(tr_slots(
                "{file}: an edited copy of the analysis helper, so it is left as it is",
                lang,
                &slots,
            )));
        }
    }

    let mut top = Map::new();
    top.insert("updates".into(), Value::Array(updates));
    top.insert("notes".into(), Value::Array(notes));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parse_args_accepts_only_read_only_json_queries() {
        assert_eq!(
            parse_args(&v(&["documents", "--json"])),
            Some(Command::Documents { config: None })
        );
        assert_eq!(
            parse_args(&v(&["documents", "--config", "sub/octavo.toml", "--json"])),
            Some(Command::Documents {
                config: Some(PathBuf::from("sub/octavo.toml"))
            })
        );
        assert_eq!(
            parse_args(&v(&["documents", "-c", "sub", "--json"])),
            Some(Command::Documents {
                config: Some(PathBuf::from("sub"))
            })
        );
        assert_eq!(parse_args(&v(&["documents"])), None);
        assert_eq!(parse_args(&v(&["documents", "--json", "--help"])), None);

        assert_eq!(
            parse_args(&v(&["config", "--json"])),
            Some(Command::Config {
                config: None,
                doc: None
            })
        );
        assert_eq!(
            parse_args(&v(&["config", "show", "--doc", "paper", "--json"])),
            Some(Command::Config {
                config: None,
                doc: Some("paper".into())
            })
        );
        assert_eq!(
            parse_args(&v(&["config", "--doc=talk", "-cdir", "--json"])),
            Some(Command::Config {
                config: Some(PathBuf::from("dir")),
                doc: Some("talk".into())
            })
        );
        assert_eq!(parse_args(&v(&["config", "set", "lang", "en", "--json"])), None);
        assert_eq!(parse_args(&v(&["config", "unset", "lang", "--json"])), None);
        assert_eq!(parse_args(&v(&["config", "--doc", "paper"])), None);

        assert_eq!(
            parse_args(&v(&["values", "--json"])),
            Some(Command::Values { config: None })
        );
        assert_eq!(
            parse_args(&v(&["values", "--unused", "--json", "--config=proj"])),
            Some(Command::Values {
                config: Some(PathBuf::from("proj"))
            })
        );
        assert_eq!(parse_args(&v(&["values", "--diff", "--json"])), None);
        assert_eq!(
            parse_args(&v(&["values"])),
            Some(Command::ValuesText {
                config: None,
                unused: false
            })
        );
        assert_eq!(
            parse_args(&v(&["values", "--unused", "-c", "proj"])),
            Some(Command::ValuesText {
                config: Some(PathBuf::from("proj")),
                unused: true
            })
        );
        assert_eq!(parse_args(&v(&["values", "--diff"])), None);
        assert_eq!(
            parse_args(&v(&["check", "values"])),
            Some(Command::ValuesText {
                config: None,
                unused: false
            })
        );
        assert_eq!(
            parse_args(&v(&["check", "values", "--unused", "--config=p"])),
            Some(Command::ValuesText {
                config: Some(PathBuf::from("p")),
                unused: true
            })
        );
        assert_eq!(parse_args(&v(&["check", "values", "--json"])), None);
        assert_eq!(parse_args(&v(&["check", "values", "--diff"])), None);
        assert_eq!(
            parse_args(&v(&["check", "cites"])),
            Some(Command::CheckbibText {
                config: None,
                list: false,
                unused: false
            })
        );
        assert_eq!(
            parse_args(&v(&["check", "cites", "--list", "-c", "p"])),
            Some(Command::CheckbibText {
                config: Some(PathBuf::from("p")),
                list: true,
                unused: false
            })
        );
        assert_eq!(parse_args(&v(&["check", "cites", "--json"])), None);
        assert_eq!(
            parse_args(&v(&["check", "lint"])),
            Some(Command::LintText { config: None })
        );
        assert_eq!(parse_args(&v(&["check", "lint", "--json"])), None);
        assert_eq!(
            parse_args(&v(&["check"])),
            Some(Command::Check {
                config: None,
                strict: false,
                verbose: false,
                anonymous: false,
                json: false,
            })
        );
        assert_eq!(
            parse_args(&v(&["check", "--strict", "--verbose", "--anonymous", "--json"])),
            Some(Command::Check {
                config: None,
                strict: true,
                verbose: true,
                anonymous: true,
                json: true,
            })
        );
        assert_eq!(parse_args(&v(&["check", "--unknown"])), None);

        assert_eq!(
            parse_args(&v(&["analysis", "--json"])),
            Some(Command::Analysis { config: None })
        );
        assert_eq!(
            parse_args(&v(&["analysis", "status", "-c", "sub", "--json"])),
            Some(Command::Analysis {
                config: Some(PathBuf::from("sub"))
            })
        );
        assert_eq!(parse_args(&v(&["analysis", "run", "--json"])), None);
        assert_eq!(parse_args(&v(&["analysis", "prose", "a.qmd", "--json"])), None);
        assert_eq!(parse_args(&v(&["analysis", "missing", "--json"])), None);
        assert_eq!(parse_args(&v(&["analysis", "install", "--json"])), None);
        assert_eq!(parse_args(&v(&["analysis", "status"])), None);

        assert_eq!(
            parse_args(&v(&["checkbib", "--json"])),
            Some(Command::Checkbib { config: None })
        );
        assert_eq!(
            parse_args(&v(&["checkbib", "--list", "--unused", "--config=p", "--json"])),
            Some(Command::Checkbib {
                config: Some(PathBuf::from("p"))
            })
        );
        assert_eq!(
            parse_args(&v(&["checkbib"])),
            Some(Command::CheckbibText {
                config: None,
                list: false,
                unused: false
            })
        );

        assert_eq!(
            parse_args(&v(&["migrate", "--json"])),
            Some(Command::Migrate { config: None })
        );
        assert_eq!(
            parse_args(&v(&["migrate", "-c", "p", "--json"])),
            Some(Command::Migrate {
                config: Some(PathBuf::from("p"))
            })
        );
        assert_eq!(parse_args(&v(&["migrate", "--docs", "--json"])), None);
        assert_eq!(parse_args(&v(&["migrate"])), None);
    }

    #[test]
    fn py_json_dumps_matches_python_formatting() {
        let mut m = Map::new();
        m.insert("int".into(), json!(1523));
        m.insert("float_whole".into(), json!(1523.0));
        m.insert("float_frac".into(), json!(0.1));
        m.insert("float_small".into(), json!(1e-5));
        m.insert("float_big".into(), json!(1e16));
        m.insert("ja".into(), json!("日本語\n\"\\\x01"));
        m.insert("list".into(), json!([true, false, null]));
        assert_eq!(
            py_json_dumps(&Value::Object(m)),
            "{\"int\": 1523, \"float_whole\": 1523.0, \"float_frac\": 0.1, \"float_small\": 1e-05, \"float_big\": 1e+16, \"ja\": \"日本語\\n\\\"\\\\\\u0001\", \"list\": [true, false, null]}"
        );
    }

    #[test]
    fn py_stem_matches_pathlib() {
        assert_eq!(py_stem(Path::new("a.qmd")), "a");
        assert_eq!(py_stem(Path::new("a.b.qmd")), "a.b");
        assert_eq!(py_stem(Path::new(".hidden")), ".hidden");
        assert_eq!(py_stem(Path::new(".hidden.qmd")), ".hidden");
        assert_eq!(py_stem(Path::new("foo.")), "foo.");
        assert_eq!(py_stem(Path::new("..a")), ".");
        assert_eq!(py_stem(Path::new("...")), "...");
    }

    #[test]
    fn end_to_end_documents_config_values_and_japanese_i18n() {
        let dir = std::env::temp_dir().join(format!("octavo-cli-json-e2e-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("docs/paper")).unwrap();
        fs::create_dir_all(dir.join("docs/course")).unwrap();
        fs::create_dir_all(dir.join("assets/values")).unwrap();
        fs::create_dir_all(dir.join("analysis")).unwrap();

        fs::write(
            dir.join("octavo.toml"),
            r#"
lang = "ja"
[[analysis]]
src = "analysis/*.qmd"
[documents.docs]
src = "docs/*/"
"#,
        )
        .unwrap();
        fs::write(dir.join("docs/paper/main.typ"), "").unwrap();
        fs::write(
            dir.join("docs/paper/paper.md"),
            "---\noutputs: [pdf]\n---\n\nN={{n_obs}}, p={{p_val}}, missing={{ghost}}\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/paper/appendix.md"),
            "Appendix has {{p_val}} and {{ghost}}.\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/course/course.md"),
            "---\noutputs: [pdf, slides]\nsessions: true\n---\n\n::: {.session #s1 title=\"Intro\"}\n:::\n\nBody 1\n\n::: {.session title=\"Two\"}\n:::\n\nBody 2\n\n# References\n",
        )
        .unwrap();
        fs::write(dir.join("analysis/main.qmd"), "# analysis\n").unwrap();
        fs::write(
            dir.join("assets/values/main.json"),
            r#"{"_placeholder": true, "n_obs": 1523, "p_val": {"value": 0.042, "fmt": ".3f", "note": "main"}, "unused_k": 1}"#,
        )
        .unwrap();
        fs::write(
            dir.join("assets/values/orphan.json"),
            r#"{"n_obs": 9999}"#,
        )
        .unwrap();
        fs::write(dir.join("assets/values/bad_list.json"), "[1, 2]").unwrap();

        // documents --json
        let (doc_out, doc_rc) =
            run_with(&Command::Documents { config: None }, Some(&dir), "en").unwrap();
        assert_eq!(doc_rc, 0);
        let doc_json: Value = serde_json::from_str(&doc_out).unwrap();
        let docs = doc_json["documents"].as_array().unwrap();
        assert_eq!(docs.len(), 2);
        let course = docs.iter().find(|d| d["name"] == "course").unwrap();
        assert_eq!(course["handouts"], json!(true));
        assert_eq!(course["parts"][0]["name"], json!("course-s1"));
        assert_eq!(course["parts"][0]["start_line"], json!(6));
        assert_eq!(course["parts"][0]["end_line"], json!(10));
        assert_eq!(course["parts"][1]["name"], json!("course-02"));
        assert_eq!(course["parts"][1]["title"], json!("Two"));
        assert_eq!(course["parts"][1]["start_line"], json!(11));
        assert_eq!(course["parts"][1]["end_line"], json!(15));

        // config --json in Japanese
        let (cfg_ja, cfg_rc) = run_with(
            &Command::Config {
                config: None,
                doc: None,
            },
            Some(&dir),
            "ja",
        )
        .unwrap();
        assert_eq!(cfg_rc, 0);
        let cfg_json: Value = serde_json::from_str(&cfg_ja).unwrap();
        assert_eq!(cfg_json["settings"][0]["section_label"], json!("原稿全般"));
        assert_eq!(cfg_json["settings"][0]["label"], json!("文書の言語"));

        // values --json in Japanese (missing key => rc 1, appendix label translated, warnings translated)
        let (val_ja, val_rc) =
            run_with(&Command::Values { config: None }, Some(&dir), "ja").unwrap();
        assert_eq!(val_rc, 1);
        let val_json: Value = serde_json::from_str(&val_ja).unwrap();
        assert_eq!(val_json["missing"], json!(["ghost"]));
        assert_eq!(val_json["unused"], json!(["unused_k"]));
        assert_eq!(val_json["orphans"], json!(["bad_list.json", "orphan.json"]));
        assert_eq!(val_json["placeholder"], json!(["main.json"]));
        assert_eq!(val_json["values"]["n_obs"]["text"], json!("9,999"));
        assert_eq!(val_json["values"]["p_val"]["text"], json!("0.042"));
        assert_eq!(val_json["referenced"]["p_val"], json!(["paper", "paper(付録)"]));
        assert_eq!(
            val_json["warnings"],
            json!([
                "[値][警告] bad_list.json の中身が辞書でない（無視する）",
                "[値][警告] n_obs が main.json と orphan.json の両方にある（orphan.json を採る）"
            ])
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn end_to_end_analysis_checkbib_migrate_en_and_ja() {
        let dir =
            std::env::temp_dir().join(format!("octavo-cli-json2-e2e-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("papers/p1")).unwrap();
        fs::create_dir_all(dir.join("lectures")).unwrap();
        fs::create_dir_all(dir.join("analysis")).unwrap();
        fs::create_dir_all(dir.join("assets/values")).unwrap();
        fs::create_dir_all(dir.join("data/derived")).unwrap();
        fs::create_dir_all(dir.join("literature/priorwork")).unwrap();

        fs::write(
            dir.join("octavo.toml"),
            r#"
lang = "ja"
bib_file = "literature.bib"

[inputs]
prep = "../missing-prep"

[documents.papers]
src = "papers/*/paper.md"
profile = "paper"
targets = ["typst"]

[documents.lectures]
src = "lectures/*.md"
profile = "handout"
targets = ["typst", "typst-slides"]
split_slides = true

[[analysis]]
src = "analysis/*.qmd"
deps = ["data/derived/*", "data/gone/*", "other:x.csv", "prep:z.csv"]

[[analysis]]
src = "analysis/missing.qmd"
manual = true
"#,
        )
        .unwrap();

        let qmd_r = "---\ntitle: R\noctavo:\n  manual: true\n---\n```{r}\nx <- 1\n```\n";
        fs::write(dir.join("analysis/a_r.qmd"), qmd_r).unwrap();
        fs::write(
            dir.join("analysis/b_py.qmd"),
            "---\nengine: jupyter\n---\n```{r}\n1\n```\n",
        )
        .unwrap();

        // Stamp a_r.qmd with old mtime but matching content digest -> fresh!
        let u = AnalysisUnit {
            src: config::py_resolve(&dir.join("analysis/a_r.qmd")).unwrap(),
            deps: vec![config::py_resolve(&dir.join("../missing-prep/z.csv")).unwrap()],
            manual: true,
            unmatched: Vec::new(),
        };
        let stamp = json!({
            "analysis/a_r.qmd": {
                "newest": 1.0,
                "hash": unit_digest(&u),
                "rendered_at": 1700000000.5
            }
        });
        fs::write(
            dir.join("assets/values/.analysis-stamp.json"),
            serde_json::to_string(&stamp).unwrap(),
        )
        .unwrap();

        fs::write(
            dir.join("papers/p1/paper.md"),
            "See @smith2020, @smith202, @PRIORWORK:10.1/x, @noyear, @nolangid, @dup1, @dup2, @cardabs.\n",
        )
        .unwrap();
        fs::write(
            dir.join("lectures/lec.md"),
            "::: {.session #s1 title=\"One\"}\n:::\n\n::: {.handout-only}\nHi\n:::\n",
        )
        .unwrap();
        fs::write(
            dir.join("literature.bib"),
            r#"
@article{smith2020, author = {Smith, Alice}, title = {Good}, date = {2020}, journaltitle = {J}, pages = {1--5}}
@article{noyear, author = {Lee, Bob}, title = {No Year}, journaltitle = {J}, pages = {1--5}}
@article{nolangid, author = {山田 太郎}, title = {研究}, date = {2020}, journaltitle = {誌}, pages = {1--5}}
@article{dup1, author = {Jones, Pat}, title = {Same Title!}, date = {2019}, journaltitle = {J}, pages = {1--5}}
@article{dup2, author = {Jones, Pat}, title = {Same Title?}, date = {2019}, journaltitle = {J}, pages = {1--5}}
@article{cardabs, author = {Kim, Min}, title = {Card}, date = {2021}, journaltitle = {J}, pages = {1--5}, doi = {https://doi.org/10.5555/abs1}}
@misc{unused1, author = {Zero, Z}, title = {Unused}, date = {2018}}
"#,
        )
        .unwrap();
        fs::write(
            dir.join("literature/priorwork/s1.cards.json"),
            r#"{"format":"priorwork-cards","survey":"s1","papers":[{"key":"PRIORWORK:10.5555/abs1","doi":"10.5555/abs1","evidence":"abstract"}]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("CLAUDE.md"),
            "<!-- octavo:section common -->\nCustom edited common.\n",
        )
        .unwrap();
        fs::write(dir.join("analysis/octavo.R"), "# user edited\n").unwrap();

        // analysis --json
        let (ana_out, ana_rc) =
            run_with(&Command::Analysis { config: None }, Some(&dir), "en").unwrap();
        assert_eq!(ana_rc, 0);
        let ana: Value = serde_json::from_str(&ana_out).unwrap();
        assert_eq!(ana["stale"], json!(2));
        let units = ana["units"].as_array().unwrap();
        assert_eq!(units.len(), 3);
        assert_eq!(units[0]["key"], json!("analysis/a_r.qmd"));
        assert_eq!(units[0]["stale"], json!(false));
        assert_eq!(units[0]["manual"], json!(true));
        assert_eq!(units[0]["engine"], json!("r"));
        assert_eq!(units[0]["rendered_at"], json!(1700000000.5));
        assert_eq!(units[1]["key"], json!("analysis/b_py.qmd"));
        assert_eq!(units[1]["stale"], json!(true));
        assert_eq!(units[1]["engine"], json!("r+python"));
        assert_eq!(units[2]["key"], json!("analysis/missing.qmd"));
        assert_eq!(units[2]["exists"], json!(false));
        assert_eq!(units[2]["engine"], Value::Null);

        // checkbib --json in English and Japanese
        let (bib_en, bib_rc) =
            run_with(&Command::Checkbib { config: None }, Some(&dir), "en").unwrap();
        assert_eq!(bib_rc, 1);
        let bj_en: Value = serde_json::from_str(&bib_en).unwrap();
        assert_eq!(bj_en["suggestions"]["smith202"], json!("smith2020"));
        assert_eq!(bj_en["priorwork"], json!(["PRIORWORK:10.1/x"]));
        assert_eq!(bj_en["unchecked"], json!([["cardabs", "abstract", "s1"]]));
        assert_eq!(bj_en["duplicates"], json!([["dup1", "dup2"]]));
        assert_eq!(bj_en["unused"], json!(["unused1"]));

        let (bib_ja, _) =
            run_with(&Command::Checkbib { config: None }, Some(&dir), "ja").unwrap();
        let bj_ja: Value = serde_json::from_str(&bib_ja).unwrap();
        let issues_ja: Vec<&str> = bj_ja["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["issue"].as_str().unwrap())
            .collect();
        assert!(issues_ja.contains(&"年がない（[n.d.] と出る）"));
        assert!(issues_ja.contains(&"日本語の名前に読点がない（名が姓として読まれる）"));
        assert!(issues_ja.contains(&"日本語を含むのに langid がない"));

        // migrate --json in English and Japanese
        let (mig_en, mig_rc) =
            run_with(&Command::Migrate { config: None }, Some(&dir), "en").unwrap();
        assert_eq!(mig_rc, 0);
        let mj_en: Value = serde_json::from_str(&mig_en).unwrap();
        let keys: Vec<&str> = mj_en["updates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, vec!["instructions", "docs", "syntax", "helper"]);
        assert_eq!(
            mj_en["notes"],
            json!([
                "CLAUDE.md: the common section has your own edits, so it is not counted; octavo migrate --rules --dry-run shows what replacing it would change",
                "analysis/octavo.R: an edited copy of the analysis helper, so it is left as it is"
            ])
        );

        let (mig_ja, _) =
            run_with(&Command::Migrate { config: None }, Some(&dir), "ja").unwrap();
        let mj_ja: Value = serde_json::from_str(&mig_ja).unwrap();
        assert_eq!(
            mj_ja["notes"],
            json!([
                "CLAUDE.md: common の節には手が入っているので数えない（差し替えると何が変わるかは octavo migrate --rules --dry-run で見られる）",
                "analysis/octavo.R: 分析のヘルパーに手を入れてあるので、そのままにする"
            ])
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
