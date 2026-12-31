//! The Japanese of a message, and the slots in it.

use super::*;

/// Every message: English source -> Japanese (`Messages` of the suite holds it: none missing, none unused, the same slots).
pub(super) static JA_MESSAGES: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../messages_ja.json")).expect("messages_ja.json"));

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

pub(super) static PLURAL_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\|([^{}|]*)\|([^{}|]*)\}(?!\})").unwrap());
pub(super) static SLOT_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\}(?!\})").unwrap());

pub(super) fn slot_value_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub(super) fn slot_count(v: &Value) -> Option<i64> {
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
