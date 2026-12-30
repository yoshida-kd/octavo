//! Messages in English or Japanese, chosen by
//! OCTAVO_LANG first, then LC_ALL / LC_MESSAGES / LANG; Japanese when the value starts with `ja`.
//!
//! Every message is English source text; `messages_ja.json` gives its Japanese. Slots are `{name}`.

/// The display language from the environment, given as a lookup (the tests pass their own).
pub fn language_from(get: impl Fn(&str) -> Option<String>) -> &'static str {
    let ja = |v: &str| if v.to_lowercase().starts_with("ja") { "ja" } else { "en" };
    if let Some(v) = get("OCTAVO_LANG").filter(|v| !v.is_empty()) {
        return ja(&v);
    }
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(v) = get(var).filter(|v| !v.is_empty()) {
            return ja(&v);
        }
    }
    "en"
}

pub fn language() -> &'static str {
    language_from(|k| std::env::var(k).ok())
}

/// The message in the display language, with `{name}` slots filled.
pub fn t(english: &str, slots: &[(&str, &str)]) -> String {
    let text = if language() == "ja" {
        crate::cli_json::ja_of(english).unwrap_or(english)
    } else {
        english
    };
    let mut out = text.to_string();
    for (name, value) in slots {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> =
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn the_language_is_the_environments() {
        assert_eq!(language_from(env(&[])), "en");
        assert_eq!(language_from(env(&[("LANG", "ja_JP.UTF-8")])), "ja");
        assert_eq!(language_from(env(&[("LANG", "ja_JP.UTF-8"), ("LC_ALL", "C")])), "en");
        assert_eq!(language_from(env(&[("LANG", "en_US.UTF-8"), ("OCTAVO_LANG", "ja")])), "ja");
        assert_eq!(language_from(env(&[("LANG", "ja_JP.UTF-8"), ("OCTAVO_LANG", "en")])), "en");
        assert_eq!(language_from(env(&[("OCTAVO_LANG", ""), ("LANG", "ja")])), "ja");
    }
}
