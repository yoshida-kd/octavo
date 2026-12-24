//! The forms Japanese works take in the reference list (`octavo/jaforms.py`): the bundled
//! `citations/japanese-forms.json` (or the project's or the user's own), with the forms of
//! `japanese_citation_forms` laid over them.

use std::path::Path;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value};

use crate::build::templates;
use crate::cli_json::tr_pairs;
use crate::confedit::py_repr;
use crate::i18n;

const FILE: &str = "citations/japanese-forms.json";

/// A form's parts, and the slots each may hold.
const FIELDS: [(&str, &[&str]); 12] = [
    ("head", &["author", "year"]),
    ("article_title", &["title"]),
    ("book_title", &["title"]),
    ("container", &["container"]),
    ("editor", &["editor"]),
    ("volume", &["volume"]),
    ("issue", &["issue"]),
    ("issue_alone", &["issue"]),
    ("pages", &["pages"]),
    ("pages_sep", &[]),
    ("chapter_pages", &["pages"]),
    ("stop", &[]),
];

static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(\w+)\}").unwrap());

pub(crate) type Form = IndexMap<String, String>;
type Forms = IndexMap<String, Form>;

fn say(english: &str, slots: &[(&str, &str)]) -> String {
    tr_pairs(english, i18n::language(), slots)
}

fn one(name: &str, raw: &Map<String, Value>, out: &mut Forms, seen: &mut Vec<String>) -> Result<Form, String> {
    if let Some(done) = out.get(name) {
        return Ok(done.clone());
    }
    if seen.iter().any(|s| s == name) {
        return Err(say("japanese_citation_forms: {name} is its own base", &[("name", name)]));
    }
    let Some(spec) = raw.get(name).and_then(Value::as_object) else {
        return Err(say("japanese_citation_forms: {name} must be a dictionary", &[("name", name)]));
    };
    let mut full = match spec.get("base") {
        None | Some(Value::Null) => Form::new(),
        Some(base) => {
            let Some(base) = base.as_str().filter(|b| raw.contains_key(*b)) else {
                let base = base.as_str().map_or_else(|| py_repr(base), str::to_string);
                let text = "japanese_citation_forms: the base of {name} ({base}) is not a form";
                return Err(say(text, &[("name", name), ("base", &base)]));
            };
            seen.push(name.to_string());
            let form = one(base, raw, out, seen)?;
            seen.pop();
            form
        }
    };
    for (k, v) in spec.iter().filter(|(k, _)| *k != "base") {
        let Some((_, slots)) = FIELDS.iter().find(|(f, _)| f == k) else {
            let parts = FIELDS.map(|(f, _)| f).join(", ");
            let text = "japanese_citation_forms: {name} has an unknown part {part} (the parts: {parts})";
            return Err(say(text, &[("name", name), ("part", k), ("parts", &parts)]));
        };
        let Some(v) = v.as_str() else {
            return Err(say("japanese_citation_forms: {name}.{part} must be a string", &[("name", name), ("part", k)]));
        };
        if let Some(bad) = SLOT.captures_iter(v).map(|c| c[1].to_string()).find(|x| !slots.contains(&x.as_str())) {
            let can: Vec<String> = slots.iter().map(|x| format!("{{{x}}}")).collect();
            let can = if can.is_empty() { "-".to_string() } else { can.join(", ") };
            let text = "japanese_citation_forms: {name}.{part} cannot use {slot} (it can use: {slots})";
            return Err(say(text, &[("name", name), ("part", k), ("slot", &format!("{{{bad}}}")), ("slots", &can)]));
        }
        full.insert(k.clone(), v.to_string());
    }
    let missing: Vec<&str> = FIELDS.iter().map(|(f, _)| *f).filter(|f| !full.contains_key(*f)).collect();
    if !missing.is_empty() {
        let text = "japanese_citation_forms: {name} lacks {parts} (give a base, or write them)";
        return Err(say(text, &[("name", name), ("parts", &missing.join(", "))]));
    }
    out.insert(name.to_string(), full.clone());
    Ok(full)
}

fn resolve(raw: &Map<String, Value>) -> Result<Forms, String> {
    let mut out = Forms::new();
    for name in raw.keys() {
        one(name, raw, &mut out, &mut Vec::new())?;
    }
    // in the order they were written, whatever stood on what
    out.sort_by_key(|k, _| raw.keys().position(|r| r == k));
    Ok(out)
}

/// `jaforms.forms`, from the text of the forms file and `japanese_citation_forms`.
pub(crate) fn from_text(text: &str, extra: &Value) -> Result<Forms, String> {
    let raw: Value = serde_json::from_str(text).map_err(|e| format!("{FILE}: {e}"))?;
    let shipped = resolve(raw.as_object().unwrap_or(&Map::new()))?;
    let more = match extra {
        Value::Object(m) if !m.is_empty() => m,
        Value::Object(_) | Value::Null | Value::Bool(false) => return Ok(shipped),
        Value::Array(a) if a.is_empty() => return Ok(shipped),
        _ => return Err(say("japanese_citation_forms must be a dictionary of forms", &[])),
    };
    let as_value = |f: &Form| -> Map<String, Value> { f.iter().map(|(k, v)| (k.clone(), Value::from(v.clone()))).collect() };
    let mut raw: Map<String, Value> = shipped.iter().map(|(k, f)| (k.clone(), Value::Object(as_value(f)))).collect();
    for (name, spec) in more {
        let mut spec = spec.clone();
        if let (Some(own), Some(form)) = (spec.as_object(), shipped.get(name))
            && !own.contains_key("base")
        {
            // only some parts of a bundled form are changed
            let mut whole = as_value(form);
            whole.extend(own.clone());
            spec = Value::Object(whole);
        }
        raw.insert(name.clone(), spec);
    }
    resolve(&raw)
}

/// The forms a project can use.
pub(crate) fn forms(root: &Path, extra: &Value) -> Result<Forms, String> {
    let text = templates::read_template(FILE, Some(root)).map_err(|_| format!("{FILE}?"))?;
    from_text(&text, extra)
}

/// Their names. The bundled file is not read when nothing adds to it: this is asked at every load.
pub(crate) fn names(root: &Path, extra: &Value) -> Result<Vec<String>, String> {
    let nothing = match extra {
        Value::Null => true,
        Value::Object(m) => m.is_empty(),
        _ => false,
    };
    if nothing && !templates::is_overridden(FILE, root) {
        return Ok(["standard", "fullwidth", "period"].map(String::from).to_vec());
    }
    Ok(forms(root, extra)?.into_keys().collect())
}

/// `jaforms.fill`: nothing where a slot has no value.
fn fill(form: &Form, part: &str, slots: &[(&str, &str)]) -> String {
    let mut out = form[part].clone();
    for (k, v) in slots {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    if SLOT.is_match(&out) { String::new() } else { out }
}

/// One article in this form, for the settings (`jaforms.sample`).
pub(crate) fn sample(form: &Form) -> String {
    [
        fill(form, "head", &[("author", "山田太郎・田中花子"), ("year", "2020")]),
        fill(form, "article_title", &[("title", "題")]),
        fill(form, "container", &[("container", "誌名")]),
        fill(form, "volume", &[("volume", "12")]),
        fill(form, "issue", &[("issue", "3")]),
        form["pages_sep"].clone(),
        fill(form, "pages", &[("pages", "1\u{2013}20")]),
        form["stop"].clone(),
    ]
    .concat()
}

/// What the filter is told (`jaforms.meta_args`).
pub(crate) fn meta_args(form: &Form) -> Vec<String> {
    FIELDS
        .iter()
        .flat_map(|(k, _)| ["-M".to_string(), format!("octavo-ja-{}={}", k.replace('_', "-"), form[*k])])
        .collect()
}
