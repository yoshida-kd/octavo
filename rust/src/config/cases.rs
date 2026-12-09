//! Recorded runs of `tools/rust-compare/record_config.py::dump()`, replayed against the Rust
//! port. Without `OCTAVO_CONFIG_CASES`, prints "not checked" and passes.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::dump;

fn has_error_or_warning(expected: &Value) -> bool {
    if expected.get("error").is_some_and(|v| !v.is_null()) {
        return true;
    }
    if expected
        .get("warnings")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
    {
        return true;
    }
    if let Some(docs) = expected.get("documents").and_then(Value::as_array) {
        for d in docs {
            if let Some(fd) = d.get("for_document") {
                if fd.get("error").is_some_and(|v| !v.is_null()) {
                    return true;
                }
                if fd
                    .get("warnings")
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.is_empty())
                {
                    return true;
                }
            }
        }
    }
    false
}

fn uses_unported_feature(project: &Path, config_name: &str, expected: &Value) -> bool {
    if !config_name.ends_with(".toml") {
        return true;
    }
    if project
        .join("templates/citations/japanese-forms.json")
        .is_file()
    {
        return true;
    }
    let Some(values) = expected.get("values").and_then(Value::as_object) else {
        return false;
    };
    match values.get("japanese_citation_forms") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) if m.is_empty() => {}
        _ => return true,
    }
    false
}

fn first_diff(expected: &Value, got: &Value, path: &str) -> Option<String> {
    if expected == got {
        return None;
    }
    match (expected, got) {
        (Value::Object(em), Value::Object(gm)) => {
            for (k, ev) in em {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                match gm.get(k) {
                    None => return Some(format!("{p}: missing in rust (python={ev})")),
                    Some(gv) => {
                        if let Some(d) = first_diff(ev, gv, &p) {
                            return Some(d);
                        }
                    }
                }
            }
            for (k, gv) in gm {
                if !em.contains_key(k) {
                    let p = if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    };
                    return Some(format!("{p}: extra in rust (rust={gv})"));
                }
            }
            None
        }
        (Value::Array(ea), Value::Array(ga)) => {
            let n = ea.len().min(ga.len());
            for i in 0..n {
                let p = format!("{path}[{i}]");
                if let Some(d) = first_diff(&ea[i], &ga[i], &p) {
                    return Some(d);
                }
            }
            if ea.len() != ga.len() {
                return Some(format!(
                    "{path}: length differs (python={}, rust={})",
                    ea.len(),
                    ga.len()
                ));
            }
            None
        }
        _ => {
            let p = if path.is_empty() { "<root>" } else { path };
            Some(format!("{p}:\n  python: {expected}\n  rust:   {got}"))
        }
    }
}

#[test]
fn recorded_config_cases() {
    let Ok(dir) = std::env::var("OCTAVO_CONFIG_CASES") else {
        eprintln!("config cases: no OCTAVO_CONFIG_CASES, not checked");
        return;
    };
    if dir.is_empty() {
        eprintln!("config cases: empty OCTAVO_CONFIG_CASES, not checked");
        return;
    }

    let mut entries: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read OCTAVO_CONFIG_CASES={dir}: {e}"))
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .collect();
    entries.sort_by_key(|e| e.file_name());

    let mut equal = 0usize;
    let mut refused = 0usize;
    let mut wrong: Vec<String> = Vec::new();
    let refused_val = json!({"refused": true});

    for entry in entries {
        let case_dir = entry.path();
        let exp_path = case_dir.join("expected.json");
        if !exp_path.is_file() {
            continue;
        }
        let case_id = entry.file_name().to_string_lossy().into_owned();
        let raw = fs::read_to_string(&exp_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", exp_path.display()));
        let rec: Value = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("parse {}: {e}", exp_path.display()));
        let config_name = rec["config"]
            .as_str()
            .unwrap_or_else(|| panic!("{case_id}: missing config name"));
        let expected = &rec["expected"];
        let project = case_dir.join("project");
        let cfg_path = project.join(config_name);

        let got = dump(Some(&cfg_path));
        let is_refused = got == refused_val;
        let must_refuse = has_error_or_warning(expected);
        let unported = !must_refuse && uses_unported_feature(&project, config_name, expected);

        if must_refuse || unported {
            if is_refused {
                refused += 1;
            } else {
                let why = if must_refuse {
                    "error/warning in expected"
                } else {
                    "unported feature in expected"
                };
                wrong.push(format!("{case_id}: expected refusal ({why}), got dump"));
            }
        } else if got == *expected {
            equal += 1;
        } else if is_refused {
            wrong.push(format!(
                "{case_id} ({config_name}): unexpectedly refused clean config"
            ));
        } else {
            let diff = first_diff(expected, &got, "").unwrap_or_else(|| "unknown diff".into());
            wrong.push(format!("{case_id} ({config_name}): {diff}"));
        }
    }

    let total = equal + refused + wrong.len();
    eprintln!("config cases: {equal} equal, {refused} refused (of {total})");
    assert!(
        wrong.is_empty(),
        "{} of {total} cases failed:\n{}",
        wrong.len(),
        wrong
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
