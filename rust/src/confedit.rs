//! `octavo config` for people, and `octavo config [--doc NAME] set|unset`: one setting changed in
//! octavo.toml, or at the top of a manuscript. Ported from `octavo/confedit.py` and
//! `octavo/cli.py::cmd_config` (the listing as `--json` is `cli_json.rs`).
//!
//! The settings file is written by hand, so only the setting's own line is touched, and the result is
//! read as settings before anything is written.

use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::build::poster;
use crate::clargs::{self, Spec};
use crate::cli_json::{self, KNOBS, Knob, read_text_universal, tr, tr_pairs};
use crate::config::{self, Config, Document};
use crate::i18n;
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_str, py_strip};
use crate::prepare::values::py_float_str;
use crate::scaffold::py_repr_str;

const SPEC: Spec = Spec { flags: &[("json", ' ')], values: &[("config", 'c'), ("doc", ' ')], many: false };

/// Why an edit did not happen: a message for the reader, or something only Python can settle.
enum Stop {
    Say(String),
    Python(String),
}

impl From<&str> for Stop {
    fn from(why: &str) -> Self {
        Stop::Python(why.to_string())
    }
}

/// `repr()` of a setting's value.
pub(crate) fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) if n.is_f64() => py_float_str(n.as_f64().unwrap_or(0.0)),
        Value::Number(n) => n.to_string(),
        Value::String(s) => py_repr_str(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter().map(|(k, x)| format!("{}: {}", py_repr_str(k), py_repr(x))).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// The document of this name; for a name there is none of, the message `Config.document` stops with.
pub(crate) fn document(cfg: &Config, name: &str, lang: &str) -> Result<Document, String> {
    cfg.document(name).map_err(|_| {
        let names = cfg.documents.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ");
        let none = tr("(none)", lang);
        let shown = if names.is_empty() { none } else { &names };
        let mut out = format!(
            "{}\n  {}",
            tr_pairs("no document called {name}", lang, &[("name", name)]),
            tr_pairs("documents: {names}", lang, &[("names", shown)])
        );
        if names.is_empty() {
            out += "\n  ";
            out += tr("to add a manuscript: octavo new paper|slides|lecture <name>", lang);
        }
        out
    })
}

fn knob(key: &str, lang: &str) -> Result<&'static Knob, Stop> {
    let now = match key {
        "targets" => "outputs",
        _ => config::current_name(key),
    };
    KNOBS.iter().find(|k| k.key == now).ok_or_else(|| {
        Stop::Say(tr_pairs("{key} cannot be changed from here — edit octavo.toml", lang, &[("key", key)]))
    })
}

/// What `ast.literal_eval` makes of `[…]`, as far as lists of names go.
#[derive(Debug, PartialEq)]
enum Literal {
    List(Vec<String>),
    /// Not Python (names without quotation marks, a bracket never closed)
    No,
    /// Numbers, nested lists, escapes …
    Unsure,
}

fn literal_list(s: &str) -> Literal {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut bare = false;
    let mut i = 1;
    loop {
        while i < chars.len() && is_py_ws(chars[i]) {
            i += 1;
        }
        let Some(&c) = chars.get(i) else { return Literal::No };
        if c == ']' {
            // `[,]` never gets here: an empty item is caught below
            let rest = chars[i + 1..].iter().any(|c| !is_py_ws(*c));
            return match (rest, bare) {
                (true, _) => Literal::Unsure,
                (_, true) => Literal::No,
                _ => Literal::List(out),
            };
        }
        if c == '"' || c == '\'' {
            let mut item = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    Some('\\' | '\n') => return Literal::Unsure,
                    Some(&x) if x == c => break,
                    Some(&x) => item.push(x),
                    None => return Literal::No,
                }
                i += 1;
            }
            i += 1;
            out.push(item);
        } else {
            let start = i;
            while i < chars.len() && !matches!(chars[i], ',' | ']') {
                if matches!(chars[i], '"' | '\'' | '[' | '(' | '{' | '\\' | '#' | '\n') {
                    return Literal::Unsure;
                }
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let word = word.trim_end();
            if word.is_empty()
                || matches!(word, "None" | "True" | "False")
                || word.starts_with(|c: char| !(c.is_alphabetic() || c == '_'))
            {
                return Literal::Unsure;
            }
            bare = true;
        }
        while i < chars.len() && is_py_ws(chars[i]) {
            i += 1;
        }
        match chars.get(i) {
            Some(',') => i += 1,
            Some(']') => {}
            Some(_) => return Literal::Unsure,
            None => return Literal::No,
        }
    }
}

/// What was typed, as a value of the setting's kind (`confedit.parse_value`).
fn parse_value(k: &Knob, raw: &str, lang: &str) -> Result<Value, Stop> {
    let say = |text: &str| Err(Stop::Say(tr_pairs(text, lang, &[("key", k.key)])));
    let list = |items: Vec<String>| Value::Array(items.into_iter().map(Value::String).collect());
    let clean = |items: Vec<String>| -> Vec<String> {
        items.iter().map(|x| py_strip(x)).filter(|x| !x.is_empty()).map(str::to_string).collect()
    };
    let split = |s: &str, at: &[char]| clean(s.split(at).map(str::to_string).collect());
    let s = py_strip(raw);
    if k.kind == "collections" {
        let mut got = if s.starts_with('[') {
            match literal_list(s) {
                Literal::List(items) => clean(items),
                Literal::No => return say("{key} takes a name or a list of names"),
                Literal::Unsure => return Err("a list with more than names in it".into()),
            }
        } else {
            split(s, &[';'])
        };
        return match got.len() {
            0 => say("{key} cannot be empty"),
            1 => Ok(Value::String(got.remove(0))),
            _ => Ok(list(got)),
        };
    }
    if matches!(k.kind, "packs" | "list") {
        let got = if s.starts_with('[') {
            match literal_list(s) {
                Literal::List(items) => clean(items),
                Literal::No => {
                    let chars: Vec<char> = s.chars().collect();
                    let inner: String = chars[1..chars.len().saturating_sub(1).max(1)].iter().collect();
                    inner
                        .split(',')
                        .filter(|x| !py_strip(x).is_empty())
                        .map(|x| py_strip(x).trim_matches(['"', '\'']).to_string())
                        .collect()
                }
                Literal::Unsure => return Err("a list with more than names in it".into()),
            }
        } else {
            split(s, &[';', ','])
        };
        if k.kind == "packs" && (got.is_empty() || (got.len() == 1 && got[0].to_lowercase() == "none")) {
            return Ok(Value::Null);
        }
        return Ok(list(got));
    }
    let low = s.to_lowercase();
    if matches!(low.as_str(), "none" | "null" | "") {
        if matches!(k.kind, "color" | "int") || (k.kind == "choice" && k.choices.contains(&None)) {
            return Ok(Value::Null);
        }
        return say("{key} cannot be empty");
    }
    match k.kind {
        "bool" => match low.as_str() {
            "true" | "yes" | "on" | "1" => Ok(Value::Bool(true)),
            "false" | "no" | "off" | "0" => Ok(Value::Bool(false)),
            _ => say("{key} takes true or false"),
        },
        "int" => {
            let digits = s.replace(',', "");
            let digits = py_strip(&digits);
            if digits.contains('_') || digits.chars().any(|c| c.is_numeric() && !c.is_ascii()) || digits.len() > 18 {
                return Err("a number written in an unusual way".into());
            }
            let least = if k.key == "first_section" { 0 } else { 1 };
            match digits.parse::<i64>() {
                Ok(n) if n >= least => Ok(json!(n)),
                _ => say("{key} takes a whole number"),
            }
        }
        "multi" => {
            let mut got: Vec<String> = Vec::new();
            for x in split(s, &[',']) {
                // the internal names (typst, docx) are taken too
                let x = config::output_of(&x).map_or(x.clone(), str::to_string);
                if !got.contains(&x) {
                    got.push(x);
                }
            }
            let names = config::output_names();
            if got.is_empty() || got.iter().any(|x| !names.contains(&x.as_str())) {
                return Err(Stop::Say(tr_pairs(
                    "{key} takes one or more of {allowed}",
                    lang,
                    &[("key", k.key), ("allowed", &names.join(" / "))],
                )));
            }
            Ok(list(got))
        }
        "choice" if !k.choices.is_empty() && !k.choices.contains(&Some(s)) => {
            let shown: Vec<&str> = k.choices.iter().map(|c| c.unwrap_or("None")).collect();
            Err(Stop::Say(tr_pairs(
                "{key} takes one of {allowed}",
                lang,
                &[("key", k.key), ("allowed", &shown.join(" / "))],
            )))
        }
        _ => Ok(Value::String(s.to_string())),
    }
}

/// The first thing `Config._validate` would stop at among the settings that can be written from here.
fn problem(v: &Map<String, Value>, lang: &str) -> Option<String> {
    static FONTSIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\d+(?:\.\d+)?pt\z").unwrap());
    static ACCENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A#[0-9A-Fa-f]{6}\z").unwrap());
    let get = |k: &str| v.get(k).unwrap_or(&Value::Null);
    let text = |k: &str| get(k).as_str();
    let bad = |k: &str, allowed: &str| {
        Some(tr_pairs(
            "{key} must be {allowed} (got {got})",
            lang,
            &[("key", k), ("allowed", tr(allowed, lang)), ("got", &py_repr(get(k)))],
        ))
    };
    if !matches!(text("lang"), Some("ja" | "en")) {
        return bad("lang", "'ja' or 'en'");
    }
    if !get("crossref_numbering").is_null() && !matches!(text("crossref_numbering"), Some("section" | "document")) {
        return bad("crossref_numbering", "'section'/'document'");
    }
    if !get("ai_url").is_null() && !text("ai_url").is_some_and(|s| s.starts_with("http://") || s.starts_with("https://")) {
        return bad("ai_url", "an http:// or https:// address, or \"none\"");
    }
    if !matches!(text("slides_aspect"), Some("16-9" | "4-3")) {
        return bad("slides_aspect", "'16-9' or '4-3'");
    }
    if !get("first_section").as_i64().is_some_and(|n| n >= 0) {
        return bad("first_section", "a whole number, 0 or more");
    }
    if !text("japanese_citation_form").is_some_and(|s| cli_json::JA_FORM_CHOICES.contains(&s)) {
        return bad("japanese_citation_form", &format!("'{}'", cli_json::JA_FORM_CHOICES.join("'/'")));
    }
    if !get("slide_level").is_null() && !get("slide_level").as_i64().is_some_and(|n| (1..=6).contains(&n)) {
        return bad("slide_level", "a whole number from 1 to 6, or \"none\"");
    }
    if !matches!(text("slide_deeper_headings"), Some("subheading" | "slide")) {
        return bad("slide_deeper_headings", "'subheading'/'slide'");
    }
    for k in ["slides_select", "poster_select"] {
        if !matches!(text(k), Some("all" | "marked")) {
            return bad(k, "'all'/'marked'");
        }
    }
    if !matches!(text("poster_orientation"), Some("portrait" | "landscape")) {
        return bad("poster_orientation", "'portrait'/'landscape'");
    }
    if poster::paper_mm(&py_str(get("poster_size")), text("poster_orientation").unwrap_or("")).is_none() {
        return bad("poster_size", "'a0'/'a1'/'a2'/'b0'/'b1' or a size like '1189x841mm'");
    }
    let Some((_, rows)) = poster::grid_shape(get("poster_grid")) else {
        return bad("poster_grid", "columns x rows, like '2x3'");
    };
    if poster::row_ratios(v.get("poster_rows"), rows).is_none() {
        return bad("poster_rows", "one positive number per row of poster_grid, like [1, 2, 1]");
    }
    if !get("pagebreak").is_null() && !matches!(text("pagebreak"), Some("session" | "section")) {
        return bad("pagebreak", "'session'/'section'/None");
    }
    if !FONTSIZE.is_match(&py_str(get("fontsize"))) {
        return bad("fontsize", "a size in points like '11pt'");
    }
    if !get("slides_accent").is_null() && !text("slides_accent").is_some_and(|s| ACCENT.is_match(s)) {
        return bad("slides_accent", "a hex colour like \"#0e2f92\", or \"none\"");
    }
    None
}

// ---------------------------------------------------------------- octavo.toml

/// A value on one line of TOML; `None` is the string "none" (`tomlio.value`).
fn toml_value(v: &Value) -> String {
    match v {
        Value::Null => "\"none\"".into(),
        Value::Array(a) => format!("[{}]", a.iter().map(toml_value).collect::<Vec<_>>().join(", ")),
        other => cli_json::py_json_dumps(other),
    }
}

fn multi_line(key: &str, lang: &str) -> Stop {
    Stop::Say(tr_pairs("{key} spans several lines in octavo.toml — edit it by hand", lang, &[("key", key)]))
}

/// `key = value` rewritten on its line, added before the first table, or (`None`) taken out
/// (`confedit._toml_edit`).
fn toml_edit(text: &str, key: &str, value: Option<&Value>, lang: &str) -> Result<String, Stop> {
    static TABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s*\[").unwrap());
    static SETTING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\A[A-Za-z0-9_"-][^=]*="#).unwrap());
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let first_table = lines.iter().position(|l| TABLE.is_match(l)).unwrap_or(lines.len());
    let find = |lines: &[String], k: &str| {
        lines[..first_table].iter().position(|l| {
            let rest = l.strip_prefix(k).or_else(|| l.strip_prefix(&format!("\"{k}\"")));
            rest.is_some_and(|r| r.trim_start_matches(is_py_ws).starts_with('='))
        })
    };
    let mut at = find(&lines, key);
    if at.is_none() {
        for old in config::aliases_of(key) {
            if let Some(i) = find(&lines, old) {
                // a line with the setting's old name gets the current one
                let eq = lines[i].find('=').unwrap_or(0);
                lines[i] = format!("{key} {}", &lines[i][eq..]);
                at = Some(i);
                break;
            }
        }
    }
    let new = |v: &Value| format!("{key} = {}", toml_value(v));
    if let Some(at) = at {
        let line = &lines[at];
        let val = &line[line.find('=').unwrap_or(0) + 1..];
        // the comment begins at the first # before which the value is complete (not one in a string)
        let cuts = val.match_indices('#').map(|(i, _)| Some(i)).chain([None]);
        let mut tail = None;
        for cut in cuts {
            let code = &val[..cut.unwrap_or(val.len())];
            if toml::from_str::<toml::Table>(&format!("x ={code}")).is_ok() {
                tail = Some(cut.map_or(String::new(), |i| format!("  {}", py_strip(&val[i..]))));
                break;
            }
        }
        let tail = tail.ok_or_else(|| multi_line(key, lang))?;
        match value {
            Some(v) => lines[at] = new(v) + &tail,
            None => {
                lines.remove(at);
                drop_double_blank(&mut lines, at);
            }
        }
        return Ok(lines.join("\n"));
    }
    let Some(v) = value else { return Ok(text.to_string()) };
    if first_table == lines.len() {
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines.extend([new(v), String::new()]);
        return Ok(lines.join("\n"));
    }
    // before the first table and the comments that belong to it, after the last plain setting
    let mut p = first_table;
    while p > 0 && lines[p - 1].trim_start_matches(is_py_ws).starts_with('#') {
        p -= 1;
    }
    if p > 1 && lines[p - 1].is_empty() && SETTING.is_match(&lines[p - 2]) {
        lines.insert(p - 1, new(v));
    } else if p > 0 && lines[p - 1].is_empty() {
        lines.splice(p..p, [new(v), String::new()]);
    } else {
        lines.insert(p, new(v));
    }
    Ok(lines.join("\n"))
}

/// `toml_edit` of a value for the other commands; `None`: it goes on over several lines.
pub(crate) fn with_setting(text: &str, key: &str, value: &Value, lang: &str) -> Option<String> {
    toml_edit(text, key, Some(value), lang).ok()
}

/// A line taken out between two empty ones leaves one of them.
fn drop_double_blank(lines: &mut Vec<String>, at: usize) {
    if at > 0 && at < lines.len() && lines[at - 1].is_empty() && lines[at].is_empty() {
        lines.remove(at);
    }
}

/// The setting written to octavo.toml (`raw`: `None` takes it out); the value it has now.
fn set_value(cfg: &Config, path: &Path, key: &str, raw: Option<&str>, lang: &str) -> Result<Value, Stop> {
    let k = knob(key, lang)?;
    if !k.project {
        return Err(Stop::Say(tr_pairs("{key} is set per document — use --doc NAME", lang, &[("key", k.key)])));
    }
    let text = read_text_universal(path)?;
    let (new, value) = match raw {
        None => {
            let default = config::default_value(k.key).cloned().unwrap_or(Value::Null);
            (toml_edit(&text, k.key, None, lang)?, default)
        }
        Some(raw) => {
            let v = parse_value(k, raw, lang)?;
            (toml_edit(&text, k.key, Some(&v), lang)?, v)
        }
    };
    if new == text {
        return Ok(value);
    }
    if config::from_text(path, &new).is_err() {
        let mut v = cfg.values.clone();
        v.insert(k.key.into(), value);
        return Err(problem(&v, lang).map_or(Stop::Python("the settings after the edit".into()), Stop::Say));
    }
    fs::write(path, &new).map_err(|e| Stop::Python(e.to_string()))?;
    Ok(value)
}

// ---------------------------------------------------------------- the top of a manuscript

fn yaml_value(v: &Value) -> String {
    match v {
        Value::Null => "none".into(),
        Value::Bool(b) => b.to_string(),
        Value::Array(a) => format!("[{}]", a.iter().map(py_str).collect::<Vec<_>>().join(", ")),
        Value::Number(n) => n.to_string(),
        other => md::yq(other),
    }
}

/// `key: value` in the front matter: rewritten, added at its end, or (`None`) taken out
/// (`confedit._edit_front_matter`).
fn edit_front_matter(text: &str, key: &str, value: Option<&Value>, lang: &str) -> Result<String, Stop> {
    let line = value.map(|v| format!("{key}: {}", yaml_value(v)));
    let Some(block) = md::front_matter_block(text) else {
        return Ok(line.map_or(text.to_string(), |l| format!("---\n{l}\n---\n\n{text}")));
    };
    let mut lines: Vec<String> = text[block.clone()].split('\n').map(str::to_string).collect();
    let have = |lines: &[String], k: &str| {
        lines
            .iter()
            .position(|l| l.strip_prefix(k).is_some_and(|r| r.trim_start_matches(is_py_ws).starts_with(':')))
    };
    for old in config::aliases_of(key) {
        if let Some(i) = have(&lines, old)
            && have(&lines, key).is_none()
        {
            lines[i] = format!("{key}{}", &lines[i][old.len()..]);
        }
    }
    match (have(&lines, key), line) {
        (None, None) => return Ok(text.to_string()),
        (None, Some(line)) => lines.push(line),
        (Some(at), line) => {
            let next = lines.get(at + 1).map_or("", String::as_str);
            if next.starts_with(is_py_ws) || next.starts_with("- ") {
                return Err(Stop::Say(tr_pairs(
                    "{key} spans several lines in the manuscript — edit it by hand",
                    lang,
                    &[("key", key)],
                )));
            }
            match line {
                Some(line) => lines[at] = line,
                None => {
                    lines.remove(at);
                    drop_double_blank(&mut lines, at);
                }
            }
        }
    }
    Ok(format!("{}{}{}", &text[..block.start], lines.join("\n"), &text[block.end..]))
}

fn set_doc_value(cfg: &Config, doc: &Document, key: &str, raw: Option<&str>, lang: &str) -> Result<Value, Stop> {
    let k = knob(key, lang)?;
    if !k.docs.contains(&doc.profile.as_str()) {
        return Err(Stop::Say(tr_pairs(
            "{key} cannot be set per document for this kind of manuscript",
            lang,
            &[("key", k.key)],
        )));
    }
    let text = read_text_universal(&doc.src)?;
    let value = raw.map(|r| parse_value(k, r, lang)).transpose()?;
    let mut new = edit_front_matter(&text, k.key, value.as_ref(), lang)?;
    if k.key == "outputs" {
        // the older spelling (targets:) gives way to outputs:
        new = edit_front_matter(&new, "targets", None, lang)?;
    }
    let value = value.unwrap_or(Value::Null);
    if new == text {
        return Ok(value);
    }
    let own = config::doc_settings(&doc.src, Some(&new)).map_err(|_| Stop::from("the manuscript's settings"))?;
    let mut v = cfg.values.clone();
    v.extend(own);
    if let Some(why) = problem(&v, lang) {
        return Err(Stop::Say(why));
    }
    fs::write(&doc.src, &new).map_err(|e| Stop::Python(e.to_string()))?;
    Ok(value)
}

// ---------------------------------------------------------------- the command

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let lang = i18n::language();
    let a = clargs::parse(args, &SPEC)?;
    let pos: Vec<&str> = a.positional.iter().map(String::as_str).collect();
    let action = pos.first().copied().unwrap_or("show");
    if !matches!(action, "show" | "set" | "unset") || pos.len() > 3 {
        return Err("arguments the command does not take".into());
    }
    let cfg = cli_json::load_config(a.config(), None)?;
    let doc = match a.value("doc").map(|name| document(&cfg, name, lang)).transpose() {
        Ok(doc) => doc,
        Err(why) => {
            eprintln!("{why}");
            return Ok(ExitCode::from(1));
        }
    };
    if action == "show" {
        return show(&cfg, doc.as_ref(), a.has("json"), lang);
    }
    let path = doc.as_ref().map(|d| d.src.clone()).or(cfg.source.clone()).ok_or("no settings file")?;
    let key = pos.get(1).copied().unwrap_or("");
    let raw = pos.get(2).copied().filter(|_| action == "set");
    if key.is_empty() || (action == "set" && raw.is_none()) {
        eprintln!("{}", tr("usage: octavo config set KEY VALUE / octavo config unset KEY", lang));
        return Ok(ExitCode::from(2));
    }
    let done = match &doc {
        Some(d) => set_doc_value(&cfg, d, key, raw, lang),
        None => set_value(&cfg, &path, key, raw, lang),
    };
    match done {
        Ok(value) if a.has("json") => {
            println!("{}", cli_json::py_json_dumps(&json!({"ok": true, "key": key, "value": value})));
        }
        Ok(value) => println!(
            "{}",
            tr_pairs(
                "{key} = {value}  ({path})",
                lang,
                &[("key", key), ("value", &py_repr(&value)), ("path", &cfg.rel(&path))],
            )
        ),
        Err(Stop::Python(why)) => return Err(why),
        Err(Stop::Say(why)) => {
            if a.has("json") {
                println!("{}", cli_json::py_json_dumps(&json!({"ok": false, "error": why})));
            } else {
                eprintln!("{why}");
            }
            return Ok(ExitCode::from(1));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn show(cfg: &Config, doc: Option<&Document>, json: bool, lang: &str) -> Result<ExitCode, String> {
    if json {
        // `config show WORD --json`: the plain forms are answered by cli_json.rs
        return Err("arguments the listing does not use".into());
    }
    let rows = cli_json::confedit_show(cfg, doc, lang)?;
    let text = |r: &Value, k: &str| r[k].as_str().unwrap_or("").to_string();
    let first = rows.first().map(|r| text(r, "section"));
    let mut section = None;
    for r in &rows {
        let now = Some(text(r, "section"));
        if now != section {
            println!("{}{}", if now != first { "\n" } else { "" }, text(r, "section_label"));
            section = now;
        }
        let mark = if r["explicit"] == true { String::new() } else { format!("  {}", tr("(default)", lang)) };
        println!("  {:<30} {}{mark}", text(r, "key"), py_repr(&r["value"]));
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_as_python_reads_them() {
        let list = |a: &[&str]| Literal::List(a.iter().map(|s| s.to_string()).collect());
        assert_eq!(literal_list("[]"), list(&[]));
        assert_eq!(literal_list("[\"a\", 'b / c',]"), list(&["a", "b / c"]));
        for no in ["[a, b]", "[\"a\"", "[\"a", "[a", "[\"a\", b]", "[general@v1]"] {
            assert_eq!(literal_list(no), Literal::No, "{no}");
        }
        for unsure in ["[1]", "[None]", "[\"a\" \"b\"]", "[\"a\\n\"]", "[\"a\"] + []", "[[a]]", "[,]"] {
            assert_eq!(literal_list(unsure), Literal::Unsure, "{unsure}");
        }
    }
}
