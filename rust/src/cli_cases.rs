//! Recorded runs of `octavo documents|config|values --json` (`OCTAVO_CLI_CASES`, written by
//! `tools/rust-compare/record_cli.py`), replayed in-process against `crate::cli_json`.
//! Without `OCTAVO_CLI_CASES`, prints "not checked" and passes.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value};

use crate::cli_json::{Command, parse_args, py_json_dumps, run_with};
use crate::config::py_resolve;

fn copy_project_preserve_times(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_project_preserve_times(&from, &to)?;
        } else if ty.is_file() {
            fs::copy(&from, &to)?;
            let meta = fs::metadata(&from)?;
            let mut times = fs::FileTimes::new();
            if let Ok(a) = meta.accessed() {
                times = times.set_accessed(a);
            }
            if let Ok(m) = meta.modified() {
                times = times.set_modified(m);
            }
            if let Ok(f) = fs::File::options().write(true).open(&to) {
                let _ = f.set_times(times);
            }
        }
    }
    Ok(())
}

/// For `values --json`, Python's `valmod.referenced()` returns a `set` whose iteration order
/// depends on the process's random `PYTHONHASHSEED`, so the key order inside `"referenced"` varies
/// across Python runs. Verify exact byte-for-byte JSON formatting first, then sort only the keys
/// of `"referenced"` on both sides so every other key order, list order, float, and escape is
/// still compared byte-for-byte.
fn normalize_values_referenced(raw: &str) -> Result<String, String> {
    let body = raw
        .strip_suffix('\n')
        .ok_or_else(|| "missing trailing newline".to_string())?;
    let mut parsed: Value =
        serde_json::from_str(body).map_err(|e| format!("invalid JSON: {e}"))?;
    let reserialized = format!("{}\n", py_json_dumps(&parsed));
    if reserialized != raw {
        return Err("JSON serialization mismatch before normalizing `referenced`".into());
    }
    if let Value::Object(ref mut top) = parsed
        && let Some(Value::Object(ref_map)) = top.get("referenced")
    {
        let mut keys: Vec<String> = ref_map.keys().cloned().collect();
        keys.sort();
        let mut sorted = Map::with_capacity(keys.len());
        for k in keys {
            sorted.insert(k.clone(), ref_map[&k].clone());
        }
        top.insert("referenced".into(), Value::Object(sorted));
    }
    Ok(format!("{}\n", py_json_dumps(&parsed)))
}

fn first_diff_line(expected: &str, got: &str) -> String {
    let exp_lines: Vec<&str> = expected.split('\n').collect();
    let got_lines: Vec<&str> = got.split('\n').collect();
    let n = exp_lines.len().max(got_lines.len());
    for i in 0..n {
        let e = exp_lines.get(i).copied().unwrap_or("<EOF>");
        let g = got_lines.get(i).copied().unwrap_or("<EOF>");
        if e != g {
            // Also point to the first differing character offset for long single-line JSON.
            let col = e
                .chars()
                .zip(g.chars())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| e.chars().count().min(g.chars().count()));
            let snippet = |s: &str| {
                let start = col.saturating_sub(40);
                let slice: String = s.chars().skip(start).take(120).collect();
                if start > 0 { format!("...{slice}") } else { slice }
            };
            return format!(
                "line {} col {}:\n  python: {}\n  rust:   {}",
                i + 1,
                col + 1,
                snippet(e),
                snippet(g)
            );
        }
    }
    "unknown difference".to_string()
}

fn run_recorded_cases(env_var: &str, label: &str) {
    let Ok(dir) = std::env::var(env_var) else {
        eprintln!("{label}: no {env_var}, not checked");
        return;
    };
    if dir.is_empty() {
        eprintln!("{label}: empty {env_var}, not checked");
        return;
    }

    let mut entries: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read {env_var}={dir}: {e}"))
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .collect();
    entries.sort_by_key(|e| e.file_name());

    static SEQ: AtomicU64 = AtomicU64::new(0);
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

        let args: Vec<String> = rec["args"]
            .as_array()
            .unwrap_or_else(|| panic!("{case_id}: missing args"))
            .iter()
            .map(|v| v.as_str().expect("arg string").to_string())
            .collect();
        let expected_stdout = rec["stdout"]
            .as_str()
            .unwrap_or_else(|| panic!("{case_id}: missing stdout"));
        let expected_rc = rec["returncode"]
            .as_u64()
            .unwrap_or_else(|| panic!("{case_id}: missing returncode")) as u8;

        let Some(cmd) = parse_args(&args) else {
            refused += 1;
            refusal_reasons
                .entry("args not handled natively")
                .or_default()
                .push(case_id);
            continue;
        };

        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_base = std::env::temp_dir().join(format!(
            "octavo-cli-case-{}-{}-{n}",
            std::process::id(),
            case_id
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let tmp_proj = tmp_base.join("project");
        copy_project_preserve_times(&case_dir.join("project"), &tmp_proj)
            .unwrap_or_else(|e| panic!("{case_id}: copy project failed: {e}"));

        let resolved_root = py_resolve(&tmp_proj)
            .unwrap_or_else(|_| panic!("{case_id}: cannot resolve {}", tmp_proj.display()))
            .to_string_lossy()
            .into_owned();

        let res = run_with(&cmd, Some(&tmp_proj), "en");
        let _ = fs::remove_dir_all(&tmp_base);

        match res {
            Err(reason) => {
                refused += 1;
                refusal_reasons.entry(reason).or_default().push(case_id);
            }
            Ok((got_raw, got_rc)) => {
                let got_stdout = got_raw.replace(&resolved_root, "<root>");
                if got_rc != expected_rc {
                    diffs.push(format!(
                        "{case_id} ({args:?}): returncode differs (python={expected_rc}, rust={got_rc})"
                    ));
                    continue;
                }
                let exact = if got_stdout == expected_stdout {
                    Ok(())
                } else if matches!(cmd, Command::Values { .. }) {
                    match (
                        normalize_values_referenced(expected_stdout),
                        normalize_values_referenced(&got_stdout),
                    ) {
                        (Ok(ne), Ok(ng)) if ne == ng => Ok(()),
                        (Ok(ne), Ok(ng)) => Err(first_diff_line(&ne, &ng)),
                        _ => Err(first_diff_line(expected_stdout, &got_stdout)),
                    }
                } else {
                    Err(first_diff_line(expected_stdout, &got_stdout))
                };

                match exact {
                    Ok(()) => equal += 1,
                    Err(detail) => {
                        diffs.push(format!("{case_id} ({args:?}): {detail}"));
                    }
                }
            }
        }
    }

    let total = equal + refused + diffs.len();
    eprintln!(
        "{label}: {equal} equal, {refused} refused, {} diff (of {total})",
        diffs.len()
    );
    for (reason, ids) in &refusal_reasons {
        let sample = ids
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!("  refused ({:3}): {reason} [e.g. {sample}]", ids.len());
    }

    assert!(
        diffs.is_empty(),
        "{} of {total} {label} differed:\n{}",
        diffs.len(),
        diffs
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}

#[test]
fn recorded_cli_cases() {
    run_recorded_cases("OCTAVO_CLI_CASES", "cli cases");
}

#[test]
fn recorded_cli2_cases() {
    run_recorded_cases("OCTAVO_CLI2_CASES", "cli2 cases");
}
