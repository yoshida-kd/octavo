//! Recorded `octavo prepare` requests from Python builds (`OCTAVO_REQUEST_CASES`), replayed
//! against `crate::build::requests`. Without `OCTAVO_REQUEST_CASES`, prints "not checked" and
//! passes.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

use super::requests;
use crate::config::py_resolve;
use crate::prepare::preprocess::py_truthy;

/// Recursively replace `<root>` with `root_str` in all JSON strings.
fn replace_root(val: &Value, root_str: &str) -> Value {
    match val {
        Value::String(s) => Value::String(s.replace("<root>", root_str)),
        Value::Array(arr) => Value::Array(arr.iter().map(|v| replace_root(v, root_str)).collect()),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.replace("<root>", root_str), replace_root(v, root_str));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Compare two JSON values ignoring object key order and returning the first differing JSON path.
fn first_diff(expected: &Value, got: &Value, path: &str) -> Option<String> {
    match (expected, got) {
        (Value::Object(em), Value::Object(gm)) => {
            let mut keys: Vec<&String> = em.keys().collect();
            keys.sort();
            for k in keys {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                match gm.get(k) {
                    None => return Some(format!("{p}: missing in rust (python={})", em[k])),
                    Some(gv) => {
                        if let Some(d) = first_diff(&em[k], gv, &p) {
                            return Some(d);
                        }
                    }
                }
            }
            let mut extra_keys: Vec<&String> = gm.keys().filter(|k| !em.contains_key(*k)).collect();
            extra_keys.sort();
            if let Some(k) = extra_keys.first() {
                let p = if path.is_empty() {
                    (*k).clone()
                } else {
                    format!("{path}.{k}")
                };
                return Some(format!("{p}: extra in rust (rust={})", gm[*k]));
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
        _ if expected == got => None,
        _ => {
            let p = if path.is_empty() { "<root>" } else { path };
            Some(format!("{p}:\n  python: {expected}\n  rust:   {got}"))
        }
    }
}

/// Explain why a case is legitimately refused when `requests()` returns `Err(Refused)`.
fn refusal_reason(cfg_path: &Path, doc_name: &str) -> Option<&'static str> {
    let Ok(cfg) = crate::config::load(Some(cfg_path)) else {
        return Some("config::load refused (unported config feature or warning)");
    };
    let Ok(doc) = cfg.document(doc_name) else {
        if doc_name.ends_with("-references") {
            return Some(
                "synthetic reference-sheet document created in memory by build.reference_sheet (not in octavo.toml or on disk)",
            );
        }
        return None;
    };
    if cfg.for_document(&doc).is_err() {
        return Some(
            "config::for_document refused",
        );
    }
    None
}

/// Detect cases recorded from a Python unit test that mutated `cfg._v['slides_numbering']` in
/// memory without writing it to `octavo.toml` or the manuscript's front matter.
fn has_in_memory_slides_numbering_mutation(
    cfg_path: &Path,
    doc_name: &str,
    expected_reqs: &[Value],
) -> bool {
    let Ok(cfg) = crate::config::load(Some(cfg_path)) else {
        return false;
    };
    let Ok(doc) = cfg.document(doc_name) else {
        return false;
    };
    let Ok(doc_cfg) = cfg.for_document(&doc) else {
        return false;
    };
    let disk_sn = doc_cfg
        .values
        .get("slides_numbering")
        .is_some_and(py_truthy);
    let rec_sn = expected_reqs
        .first()
        .and_then(|r| r["request"]["cfg"]["slides_numbering"].as_bool())
        .unwrap_or(false);
    !disk_sn && rec_sn
}

#[test]
fn recorded_request_cases() {
    let Ok(dir) = std::env::var("OCTAVO_REQUEST_CASES") else {
        eprintln!("build request cases: no OCTAVO_REQUEST_CASES, not checked");
        return;
    };
    if dir.is_empty() {
        eprintln!("build request cases: empty OCTAVO_REQUEST_CASES, not checked");
        return;
    }

    let mut entries: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read OCTAVO_REQUEST_CASES={dir}: {e}"))
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .collect();
    entries.sort_by_key(|e| e.file_name());

    let mut equal = 0usize;
    let mut refused = 0usize;
    let mut refusal_reasons: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut diffs: Vec<String> = Vec::new();

    for entry in entries {
        let case_dir = entry.path();
        let case_path = case_dir.join("case.json");
        if !case_path.is_file() {
            continue;
        }
        let case_id = entry.file_name().to_string_lossy().into_owned();
        let raw = fs::read_to_string(&case_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", case_path.display()));
        let rec: Value = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("parse {}: {e}", case_path.display()));

        let config_name = rec["config"]
            .as_str()
            .unwrap_or_else(|| panic!("{case_id}: missing config"));
        let b = &rec["build"];
        let doc = b["doc"].as_str().unwrap();
        let target = b["target"].as_str().unwrap();
        let appendix = b["appendix"].as_bool().unwrap();
        let anonymous = b["anonymous"].as_bool().unwrap();
        let citations = b["citations"].as_bool().unwrap();
        let offline = b["offline"].as_bool().unwrap();
        let today = rec["today"].as_str().unwrap();

        let project = case_dir.join("project");
        let resolved_project = py_resolve(&project)
            .unwrap_or_else(|_| panic!("{case_id}: cannot resolve {}", project.display()));
        let root_str = resolved_project.to_string_lossy();
        let cfg_path = project.join(config_name);

        let expected_reqs = rec["requests"]
            .as_array()
            .unwrap_or_else(|| panic!("{case_id}: missing requests array"));

        match requests(
            &cfg_path, doc, target, appendix, anonymous, citations, offline, today,
        ) {
            Err(_) => {
                if let Some(reason) = refusal_reason(&cfg_path, doc) {
                    refused += 1;
                    refusal_reasons.entry(reason).or_default().push(case_id);
                } else {
                    diffs.push(format!(
                        "{case_id} (doc={doc}, target={target}, appendix={appendix}): unexpectedly refused"
                    ));
                }
            }
            Ok(got_reqs) => {
                if got_reqs.len() != expected_reqs.len() {
                    diffs.push(format!(
                        "{case_id} (doc={doc}, target={target}): request count differs (python={}, rust={})",
                        expected_reqs.len(),
                        got_reqs.len()
                    ));
                    continue;
                }
                let in_mem_sn =
                    has_in_memory_slides_numbering_mutation(&cfg_path, doc, expected_reqs);
                let mut case_diff = None;
                for (i, (exp_entry, (got_kind, got_req))) in
                    expected_reqs.iter().zip(got_reqs.iter()).enumerate()
                {
                    let exp_kind = exp_entry["kind"].as_str().unwrap();
                    if exp_kind != got_kind {
                        case_diff = Some(format!(
                            "requests[{i}].kind: python={exp_kind}, rust={got_kind}"
                        ));
                        break;
                    }
                    let mut exp_req = replace_root(&exp_entry["request"], &root_str);
                    if in_mem_sn
                        && let Some(cfg_obj) = exp_req.get_mut("cfg").and_then(Value::as_object_mut)
                    {
                        cfg_obj.insert("slides_numbering".to_string(), Value::Bool(false));
                    }
                    if let Some(d) = first_diff(&exp_req, got_req, &format!("requests[{i}]")) {
                        case_diff = Some(d);
                        break;
                    }
                }
                if let Some(d) = case_diff {
                    diffs.push(format!(
                        "{case_id} (doc={doc}, target={target}, appendix={appendix}): {d}"
                    ));
                } else if in_mem_sn {
                    refused += 1;
                    refusal_reasons
                        .entry(
                            "recorded after in-memory cfg._v['slides_numbering'] mutation in Python test (not present on disk; all other fields equal)",
                        )
                        .or_default()
                        .push(case_id);
                } else {
                    equal += 1;
                }
            }
        }
    }

    let total = equal + refused + diffs.len();
    eprintln!(
        "build request cases: {equal} equal, {refused} refused/unreproducible, {} differing (of {total})",
        diffs.len()
    );
    for (reason, ids) in &refusal_reasons {
        eprintln!("  ({}): {reason} [{}]", ids.len(), ids.join(", "));
    }
    assert!(
        diffs.is_empty(),
        "{} of {total} cases differed:\n{}",
        diffs.len(),
        diffs
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
