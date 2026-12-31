//! The lines of a build's report, in the display language.

use super::*;

pub(super) fn fancy_sub(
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

pub(super) fn count_val(v: &Value) -> Option<i64> {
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

pub(super) fn format_text_in(english: &str, kw: &Map<String, Value>, lang: &str) -> String {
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
pub(super) fn render_msg_value_in(m: &Value, lang: &str) -> String {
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
pub(super) fn render_msg_value(m: &Value) -> String {
    render_msg_value_in(m, crate::i18n::language())
}

pub(super) fn render_msg(m: &Msg) -> String {
    render_msg_value(&serde_json::to_value(m).unwrap_or(Value::Null))
}

pub(super) fn render_msg_array(arr: &Value) -> Vec<String> {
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

pub(super) fn py_display_val(v: &Value) -> String {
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
