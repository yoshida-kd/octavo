//! Messages in English or Japanese, chosen as the Python CLI does (`octavo/i18n.py`):
//! OCTAVO_LANG first, then LC_ALL / LC_MESSAGES / LANG; Japanese when the value starts with `ja`.
//!
//! Every message is English source text; `JA` gives its Japanese. Slots are `{name}`.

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

/// English source -> Japanese. Keep each English text identical to the one passed to `t`.
const JA: &[(&str, &str)] = &[
    (
        "`octavo {command}` is not in this octavo yet, and the Python octavo that has it was not found.",
        "`octavo {command}` はこの octavo にまだなく、それを持つ Python 版の octavo が見つからない。",
    ),
    (
        "Install it with: {install}   (or set OCTAVO_PYTHON_CLI to its command)",
        "入れるには: {install}   （または OCTAVO_PYTHON_CLI にそのコマンドを書く）",
    ),
    ("could not run {command}: {error}", "{command} を実行できなかった: {error}"),
    // octavo tool-get（toolget.rs）。拡張機能の出力パネルに出る
    ("Extracting {tool} {version}...", "{tool} {version} を展開している…"),
    ("Fetching {tool} {version}...", "{tool} {version} を取ってくる…"),
    ("Installed {tool} to {path}", "{tool} を {path} に入れた"),
    ("Installing {spec}...", "{spec} を入れる…"),
    ("{tool} is already installed: {path}", "{tool} はもう入っている: {path}"),
];

/// The message in the display language, with `{name}` slots filled.
pub fn t(english: &str, slots: &[(&str, &str)]) -> String {
    let text = if language() == "ja" {
        JA.iter()
            .find(|(en, _)| *en == english)
            .map(|(_, ja)| *ja)
            .or_else(|| crate::cli_json::ja_of(english))
            .unwrap_or(english)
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
    fn the_language_follows_the_python_rules() {
        assert_eq!(language_from(env(&[])), "en");
        assert_eq!(language_from(env(&[("LANG", "ja_JP.UTF-8")])), "ja");
        assert_eq!(language_from(env(&[("LANG", "ja_JP.UTF-8"), ("LC_ALL", "C")])), "en");
        assert_eq!(language_from(env(&[("LANG", "en_US.UTF-8"), ("OCTAVO_LANG", "ja")])), "ja");
        assert_eq!(language_from(env(&[("LANG", "ja_JP.UTF-8"), ("OCTAVO_LANG", "en")])), "en");
        assert_eq!(language_from(env(&[("OCTAVO_LANG", ""), ("LANG", "ja")])), "ja");
    }

    #[test]
    fn every_translated_message_is_used() {
        let sources =
            [include_str!("main.rs"), include_str!("handoff.rs"), include_str!("toolget.rs")].concat();
        for (en, _) in JA {
            assert!(sources.contains(&format!("{en:?}")), "unused: {en}");
        }
    }

    #[test]
    fn every_japanese_message_keeps_the_slots_of_its_english() {
        let slots = |s: &str| {
            let mut v: Vec<String> = s
                .split('{')
                .skip(1)
                .filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string()))
                .collect();
            v.sort();
            v
        };
        for (en, ja) in JA {
            assert_eq!(slots(en), slots(ja), "{en}");
        }
    }
}
