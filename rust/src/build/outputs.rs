//! Recorded Typst build outputs from Python (`OCTAVO_OUTPUT_CASES`), replayed against
//! `crate::build::build_typst`. Without `OCTAVO_OUTPUT_CASES`, prints "not checked" and passes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use super::{BuildRefused, build_typst};
use crate::config::py_resolve;

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &to)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

fn fresh_temp_dir(case_id: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "octavo-output-case-{}-{}-{n}",
        std::process::id(),
        case_id
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

/// First line where `expected` and `got` differ (1-based line number).
fn first_diff_line(expected: &str, got: &str) -> Option<String> {
    if expected == got {
        return None;
    }
    let elines: Vec<&str> = expected.split('\n').collect();
    let glines: Vec<&str> = got.split('\n').collect();
    let n = elines.len().min(glines.len());
    for i in 0..n {
        if elines[i] != glines[i] {
            return Some(format!(
                "line {}:\n  python: {:?}\n  rust:   {:?}",
                i + 1,
                elines[i],
                glines[i]
            ));
        }
    }
    Some(format!(
        "line count differs (python={}, rust={}), first extra at line {}:\n  python: {:?}\n  rust:   {:?}",
        elines.len(),
        glines.len(),
        n + 1,
        elines.get(n).copied().unwrap_or("<EOF>"),
        glines.get(n).copied().unwrap_or("<EOF>"),
    ))
}

/// Normalize an expected report line by replacing `<root>` with `root_str`, and also normalizing
/// `[wrote] <orig_root>/<rel>` / `[abstract] <orig_root>/<rel>` recorded by `record_outputs.py`
/// (whose `enc` only rewrites strings that start with `root`).
fn normalize_report_line(line: &str, root_str: &str, file_keys: &[String]) -> String {
    let s = line.replace("<root>", root_str);
    for prefix in ["[wrote] ", "[abstract] "] {
        if let Some(rest) = s.strip_prefix(prefix)
            && !rest.starts_with(root_str)
            && let Some(fk) = file_keys
                .iter()
                .filter(|k| rest.ends_with(&format!("/{k}")))
                .max_by_key(|k| k.len())
        {
            return format!("{prefix}{root_str}/{fk}");
        }
    }
    s
}

/// Detect cases recorded during `tests/test_octavo.py`'s cache-reuse test, which mutates
/// `build/.*.octavo-cites.json` and `build/.*.octavo-md2typst.json` (`2020` -> `2999`) while
/// `record_outputs.py` omits `build/` dot-files from `project/`.
fn is_poisoned_cache_case(project: &Path, expected_report: &[&str]) -> bool {
    if !expected_report
        .iter()
        .any(|l| l.contains("yamada2999"))
    {
        return false;
    }
    let bib = project.join("literature.bib");
    fs::read_to_string(bib)
        .map(|s| s.contains("yamada2020") && !s.contains("yamada2999"))
        .unwrap_or(false)
}

fn poison_caches_under(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            poison_caches_under(&p);
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str())
            && (name.ends_with(".octavo-cites.json") || name.ends_with(".octavo-md2typst.json"))
            && let Ok(text) = fs::read_to_string(&p)
        {
            let _ = fs::write(&p, text.replace("2020", "2999"));
        }
    }
}

#[test]
fn recorded_output_cases() {
    let Ok(dir) = std::env::var("OCTAVO_OUTPUT_CASES") else {
        eprintln!("build output cases: no OCTAVO_OUTPUT_CASES, not checked");
        return;
    };
    if dir.is_empty() {
        eprintln!("build output cases: empty OCTAVO_OUTPUT_CASES, not checked");
        return;
    }

    let mut entries: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read OCTAVO_OUTPUT_CASES={dir}: {e}"))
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
        let expected_ok = rec["ok"].as_bool().unwrap();
        let expected_files = rec["files"]
            .as_object()
            .unwrap_or_else(|| panic!("{case_id}: missing files object"));
        let expected_report_raw: Vec<&str> = rec["report"]
            .as_array()
            .unwrap_or_else(|| panic!("{case_id}: missing report array"))
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();

        let tmp = fresh_temp_dir(&case_id);
        copy_dir_all(&case_dir.join("project"), &tmp)
            .unwrap_or_else(|e| panic!("{case_id}: copy project: {e}"));
        let resolved_tmp = py_resolve(&tmp)
            .unwrap_or_else(|_| panic!("{case_id}: cannot resolve {}", tmp.display()));
        let root_str = resolved_tmp.to_string_lossy().into_owned();
        let cfg_path = resolved_tmp.join(config_name);

        let poisoned_cache = is_poisoned_cache_case(&resolved_tmp, &expected_report_raw);
        let mut result = build_typst(
            &cfg_path, doc, target, appendix, anonymous, citations, offline, today,
        );
        if poisoned_cache && result.is_ok() {
            poison_caches_under(&resolved_tmp.join("build"));
            result = build_typst(
                &cfg_path, doc, target, appendix, anonymous, citations, offline, today,
            );
        }

        match result {
            Err(BuildRefused(reason)) => {
                refused += 1;
                refusal_reasons.entry(reason).or_default().push(case_id);
            }
            Ok(got) => {
                let mut case_diff: Option<String> = None;

                if got.ok != expected_ok {
                    case_diff = Some(format!("ok differs: python={expected_ok}, rust={}", got.ok));
                }

                if case_diff.is_none() {
                    let mut file_paths: Vec<&String> = expected_files.keys().collect();
                    file_paths.sort();
                    for rel in file_paths {
                        let exp_text = expected_files[rel]
                            .as_str()
                            .unwrap()
                            .replace("<root>", &root_str);
                        let full = resolved_tmp.join(rel);
                        match fs::read_to_string(&full) {
                            Err(e) => {
                                case_diff = Some(format!("{rel}: missing or unreadable ({e})"));
                                break;
                            }
                            Ok(got_raw) => {
                                let got_text = if got_raw.contains('\r') {
                                    got_raw.replace("\r\n", "\n").replace('\r', "\n")
                                } else {
                                    got_raw
                                };
                                if let Some(d) = first_diff_line(&exp_text, &got_text) {
                                    case_diff = Some(format!("{rel}: {d}"));
                                    break;
                                }
                            }
                        }
                    }
                }

                if case_diff.is_none() {
                    let file_keys: Vec<String> = expected_files.keys().cloned().collect();
                    let exp_report: Vec<String> = expected_report_raw
                        .iter()
                        .map(|l| normalize_report_line(l, &root_str, &file_keys))
                        .collect();
                    if exp_report != got.report {
                        let exp_joined = exp_report.join("\n");
                        let got_joined = got.report.join("\n");
                        let detail = first_diff_line(&exp_joined, &got_joined)
                            .unwrap_or_else(|| format!("python={exp_report:?}\n  rust={:?}", got.report));
                        case_diff = Some(format!("report: {detail}"));
                    }
                }

                if let Some(d) = case_diff {
                    diffs.push(format!(
                        "{case_id} (doc={doc}, target={target}, appendix={appendix}): {d}"
                    ));
                } else if poisoned_cache {
                    refused += 1;
                    refusal_reasons
                        .entry(
                            "recorded after Python cache-poisoning test mutated build/.*.octavo-md2typst.json (2020 -> 2999, omitted from project/; replaying the mutation gives identical files and report)",
                        )
                        .or_default()
                        .push(case_id);
                } else {
                    equal += 1;
                }
            }
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    let total = equal + refused + diffs.len();
    eprintln!(
        "build output cases: {equal} equal, {refused} refused, {} differing (of {total})",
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
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
