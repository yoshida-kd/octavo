//! Values loader, ported from `octavo/values.py` (`files`, `load`, `_value`, `placeholder_files`).
//!
//! Report lines follow `rust/src/prepare/` (`Msg` with optional tag, English i18n source text, and
//! slot values); Python puts them through `tag()` and `t()`.
//!
//! Known difference from Python: for unreadable or malformed JSON files, the `{why}` slot in
//! `cannot read {file}: {why}` carries `serde_json::Error`'s (or `std::io::Error`'s) message
//! because Python's `json.loads` / `OSError` error text cannot be matched verbatim.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value as JsonValue, json};

pub use crate::prepare::Msg;
pub use crate::prepare::values::Value;

const VALUES_WARNING_TAG: &str = "values][warning";

fn file_name_string(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn py_truthy(v: &JsonValue) -> bool {
    match v {
        JsonValue::Null => false,
        JsonValue::Bool(b) => *b,
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                i != 0
            } else if let Some(u) = n.as_u64() {
                u != 0
            } else if let Some(f) = n.as_f64() {
                f != 0.0
            } else {
                true
            }
        }
        JsonValue::String(s) => !s.is_empty(),
        JsonValue::Array(a) => !a.is_empty(),
        JsonValue::Object(m) => !m.is_empty(),
    }
}

/// Port of Python's `str(v or '')` for optional metadata fields (`fmt`, `note`).
fn py_opt_str(v: Option<&JsonValue>) -> String {
    let Some(v) = v else {
        return String::new();
    };
    if !py_truthy(v) {
        return String::new();
    }
    match v {
        JsonValue::String(s) => s.clone(),
        JsonValue::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                crate::prepare::values::py_float_str(f)
            } else {
                n.to_string()
            }
        }
        JsonValue::Null => String::new(),
        JsonValue::Array(_) | JsonValue::Object(_) => v.to_string(),
    }
}

/// `*.json` in `values_dir`, sorted, skipping entries whose name starts with `.` (dot files such
/// as `.values-prev.json`). Matches `octavo/values.py::files`.
pub fn files(values_dir: &Path) -> Vec<PathBuf> {
    if !values_dir.is_dir() {
        return Vec::new();
    }
    let Ok(read_dir) = fs::read_dir(values_dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let name = file_name_string(p);
            !name.starts_with('.') && name.ends_with(".json")
        })
        .collect();
    out.sort();
    out
}

/// Port of `octavo/values.py::_value`.
pub fn _value(name: &str, v: JsonValue, source: &str) -> Value {
    match v {
        JsonValue::Object(mut map) if map.contains_key("value") => {
            let fmt = py_opt_str(map.get("fmt"));
            let note = py_opt_str(map.get("note"));
            let val = map.swap_remove("value").unwrap_or(JsonValue::Null);
            Value {
                name: name.to_string(),
                value: val,
                fmt,
                note,
                source: source.to_string(),
            }
        }
        other => Value {
            name: name.to_string(),
            value: other,
            fmt: String::new(),
            note: String::new(),
            source: source.to_string(),
        },
    }
}

/// Load all value files from `values_dir`, returning `(name -> Value, report)`. Never errors out:
/// unreadable files, non-dictionary files, and duplicate keys across files produce warnings in
/// `report` (and the later file wins on name collisions). Matches `octavo/values.py::load`.
pub fn load(values_dir: &Path) -> (BTreeMap<String, Value>, Vec<Msg>) {
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    let mut report: Vec<Msg> = Vec::new();

    for p in files(values_dir) {
        let name_str = file_name_string(&p);
        let text = match fs::read_to_string(&p) {
            Ok(s) => s,
            Err(e) => {
                // Known difference: std::io::Error formatting differs from Python's OSError /
                // UnicodeDecodeError text.
                report.push(Msg::new(
                    Some(VALUES_WARNING_TAG),
                    "cannot read {file}: {why}",
                    [("file", json!(name_str)), ("why", json!(e.to_string()))],
                ));
                continue;
            }
        };
        let raw: JsonValue = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                // Known difference: Python's json.loads error text cannot be matched, so we report
                // serde_json's error message here.
                report.push(Msg::new(
                    Some(VALUES_WARNING_TAG),
                    "cannot read {file}: {why}",
                    [("file", json!(name_str)), ("why", json!(e.to_string()))],
                ));
                continue;
            }
        };
        let JsonValue::Object(map) = raw else {
            report.push(Msg::new(
                Some(VALUES_WARNING_TAG),
                "{file} is not a dictionary (ignored)",
                [("file", json!(name_str))],
            ));
            continue;
        };
        for (k, v) in map {
            if k.starts_with('_') {
                continue;
            }
            if let Some(prev) = out.get(&k)
                && prev.source != name_str
            {
                report.push(Msg::new(
                    Some(VALUES_WARNING_TAG),
                    "{name} is in both {first} and {second} ({second} wins)",
                    [
                        ("name", json!(k)),
                        ("first", json!(prev.source)),
                        ("second", json!(name_str)),
                    ],
                ));
            }
            out.insert(k.clone(), _value(&k, v, &name_str));
        }
    }

    (out, report)
}

/// Result of `load_ordered_strict`: values in Python `dict` insertion order plus deterministic
/// warnings.
pub struct LoadedValues {
    pub values: Vec<(String, Value)>,
    pub warnings: Vec<Msg>,
}

/// Strict ordered loader for `octavo values --json`: preserves Python `dict` insertion order and
/// returns `Err(())` whenever a file cannot be read or parsed (so the caller can hand off to Python,
/// whose `OSError` / `JSONDecodeError` message text appears in `warnings`).
pub fn load_ordered_strict(values_dir: &Path) -> Result<LoadedValues, ()> {
    let mut out: Vec<(String, Value)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut report: Vec<Msg> = Vec::new();

    for p in files(values_dir) {
        let name_str = file_name_string(&p);
        let text = fs::read_to_string(&p).map_err(|_| ())?;
        let raw: JsonValue = serde_json::from_str(&text).map_err(|_| ())?;
        let JsonValue::Object(map) = raw else {
            report.push(Msg::new(
                Some(VALUES_WARNING_TAG),
                "{file} is not a dictionary (ignored)",
                [("file", json!(name_str))],
            ));
            continue;
        };
        for (k, v) in map {
            if k.starts_with('_') {
                continue;
            }
            let val = _value(&k, v, &name_str);
            if let Some(&idx) = index.get(&k) {
                if out[idx].1.source != name_str {
                    report.push(Msg::new(
                        Some(VALUES_WARNING_TAG),
                        "{name} is in both {first} and {second} ({second} wins)",
                        [
                            ("name", json!(k)),
                            ("first", json!(out[idx].1.source)),
                            ("second", json!(name_str)),
                        ],
                    ));
                }
                out[idx].1 = val;
            } else {
                let idx = out.len();
                index.insert(k.clone(), idx);
                out.push((k, val));
            }
        }
    }

    Ok(LoadedValues {
        values: out,
        warnings: report,
    })
}

/// Lenient ordered loader for `values.py::snapshot`: skips unreadable, malformed, or non-dict
/// files without failing, while preserving Python `dict` insertion order.
pub fn load_ordered(values_dir: &Path) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();

    for p in files(values_dir) {
        let name_str = file_name_string(&p);
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(JsonValue::Object(map)) = serde_json::from_str::<JsonValue>(&text) else {
            continue;
        };
        for (k, v) in map {
            if k.starts_with('_') {
                continue;
            }
            let val = _value(&k, v, &name_str);
            if let Some(&idx) = index.get(&k) {
                out[idx].1 = val;
            } else {
                let idx = out.len();
                index.insert(k.clone(), idx);
                out.push((k, val));
            }
        }
    }

    out
}

/// Return file names of JSON files in `values_dir` that still carry a truthy `_placeholder` key.
/// Matches `octavo/values.py::placeholder_files`.
pub fn placeholder_files(values_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for p in files(values_dir) {
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(JsonValue::Object(map)) = serde_json::from_str::<JsonValue>(&text) else {
            continue;
        };
        if map.get("_placeholder").is_some_and(py_truthy) {
            out.push(file_name_string(&p));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::cases::render_report_line;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "octavo-values-test-{}-{}-{n}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn render(msg: &Msg) -> String {
        render_report_line(&serde_json::to_value(msg).unwrap())
    }

    #[test]
    fn duplicate_name_across_two_files_later_wins_with_warning() {
        let dir = tmp_dir("dup");
        fs::write(dir.join("a.json"), r#"{"x": 1, "only_a": 10}"#).unwrap();
        fs::write(dir.join("b.json"), r#"{"x": 2, "only_b": 20}"#).unwrap();

        let (vals, report) = load(&dir);
        assert_eq!(vals.len(), 3);
        assert_eq!(vals["x"].value, json!(2));
        assert_eq!(vals["x"].source, "b.json");
        assert_eq!(vals["only_a"].source, "a.json");
        assert_eq!(vals["only_b"].source, "b.json");

        assert_eq!(report.len(), 1);
        assert_eq!(
            report[0],
            Msg::new(
                Some("values][warning"),
                "{name} is in both {first} and {second} ({second} wins)",
                [
                    ("name", json!("x")),
                    ("first", json!("a.json")),
                    ("second", json!("b.json")),
                ],
            )
        );
        assert_eq!(
            render(&report[0]),
            "[values][warning] x is in both a.json and b.json (b.json wins)"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_dict_and_unreadable_json_files_warn_and_are_ignored() {
        let dir = tmp_dir("non-dict");
        fs::write(dir.join("01_list.json"), r#"[1, 2, 3]"#).unwrap();
        fs::write(dir.join("02_broken.json"), r#"{"bad": "#).unwrap();
        fs::write(dir.join("03_ok.json"), r#"{"n": 42}"#).unwrap();

        let (vals, report) = load(&dir);
        assert_eq!(vals.len(), 1);
        assert_eq!(vals["n"].value, json!(42));

        assert_eq!(report.len(), 2);
        assert_eq!(
            report[0],
            Msg::new(
                Some("values][warning"),
                "{file} is not a dictionary (ignored)",
                [("file", json!("01_list.json"))],
            )
        );
        assert_eq!(
            render(&report[0]),
            "[values][warning] 01_list.json is not a dictionary (ignored)"
        );

        assert_eq!(report[1].tag.as_deref(), Some("values][warning"));
        assert_eq!(report[1].text, "cannot read {file}: {why}");
        assert_eq!(report[1].slots["file"], json!("02_broken.json"));
        assert!(
            report[1].slots["why"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn underscore_keys_are_skipped() {
        let dir = tmp_dir("underscore");
        fs::write(
            dir.join("analysis.json"),
            r#"{"_generated": "2026-01-01", "_placeholder": true, "_session": {"r": "4.4"}, "n_obs": 1523}"#,
        )
        .unwrap();

        let (vals, report) = load(&dir);
        assert!(report.is_empty());
        assert_eq!(vals.keys().collect::<Vec<_>>(), vec!["n_obs"]);
        assert_eq!(vals["n_obs"].value, json!(1523));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rich_value_form_with_fmt_and_note() {
        let dir = tmp_dir("rich");
        fs::write(
            dir.join("model.json"),
            r#"{
                "coef": {"value": 0.342, "fmt": ".3f", "note": "model 2"},
                "null_meta": {"value": 7, "fmt": null, "note": ""},
                "plain_dict": {"a": 1, "b": 2}
            }"#,
        )
        .unwrap();

        let (vals, report) = load(&dir);
        assert!(report.is_empty());

        assert_eq!(
            vals["coef"],
            Value {
                name: "coef".to_string(),
                value: json!(0.342),
                fmt: ".3f".to_string(),
                note: "model 2".to_string(),
                source: "model.json".to_string(),
            }
        );
        assert_eq!(
            vals["null_meta"],
            Value {
                name: "null_meta".to_string(),
                value: json!(7),
                fmt: String::new(),
                note: String::new(),
                source: "model.json".to_string(),
            }
        );
        // A dict without a "value" key is stored as-is as a plain Value.
        assert_eq!(
            vals["plain_dict"],
            Value {
                name: "plain_dict".to_string(),
                value: json!({"a": 1, "b": 2}),
                fmt: String::new(),
                note: String::new(),
                source: "model.json".to_string(),
            }
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dot_files_and_non_json_are_skipped() {
        let dir = tmp_dir("dotfiles");
        fs::write(dir.join(".values-prev.json"), r#"{"old": 99}"#).unwrap();
        fs::write(dir.join(".hidden.json"), r#"{"_placeholder": true}"#).unwrap();
        fs::write(dir.join("notes.txt"), r#"{"ignored": 1}"#).unwrap();
        fs::write(dir.join("real.json"), r#"{"ok": 1}"#).unwrap();

        let found = files(&dir);
        assert_eq!(found, vec![dir.join("real.json")]);

        let (vals, report) = load(&dir);
        assert!(report.is_empty());
        assert_eq!(vals.keys().collect::<Vec<_>>(), vec!["ok"]);
        assert!(placeholder_files(&dir).is_empty());

        // Missing directory returns empty without error.
        assert!(files(&dir.join("does-not-exist")).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn placeholder_detection() {
        let dir = tmp_dir("placeholder");
        fs::write(
            dir.join("a_starter.json"),
            r#"{"_placeholder": true, "n_obs": 1523}"#,
        )
        .unwrap();
        fs::write(
            dir.join("b_false.json"),
            r#"{"_placeholder": false, "n_obs": 100}"#,
        )
        .unwrap();
        fs::write(dir.join("c_real.json"), r#"{"n_obs": 200}"#).unwrap();
        fs::write(dir.join("d_broken.json"), r#"not json"#).unwrap();
        fs::write(dir.join("e_list.json"), r#"[1, 2]"#).unwrap();
        fs::write(dir.join("f_str.json"), r#"{"_placeholder": "starter"}"#).unwrap();

        assert_eq!(
            placeholder_files(&dir),
            vec!["a_starter.json", "f_str.json"]
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
