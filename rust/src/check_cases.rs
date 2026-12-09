//! Recorded runs of `octavo check` (whole-project audit plus `check values`, `check cites`, and
//! `check lint`; `OCTAVO_CHECK_CASES`, written by `tools/rust-compare/record_cli.py` with
//! `RECORD_GROUPS=check`), replayed in-process against `crate::cli_json` in English. Each case is
//! `{"args", "stdout", "stderr", "returncode"}` plus `project/`. Without `OCTAVO_CHECK_CASES`,
//! prints "not checked" and passes.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::cli_json::{parse_args, run_with};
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

/// The first line where the two texts differ, shown for both sides.
fn first_diff_line(expected: &str, got: &str) -> String {
    let exp_lines: Vec<&str> = expected.split('\n').collect();
    let got_lines: Vec<&str> = got.split('\n').collect();
    let n = exp_lines.len().max(got_lines.len());
    for i in 0..n {
        let e = exp_lines.get(i).copied();
        let g = got_lines.get(i).copied();
        if e != g {
            return format!(
                "line {}:\n  python: {:?}\n  rust:   {:?}",
                i + 1,
                e.unwrap_or("<EOF>"),
                g.unwrap_or("<EOF>")
            );
        }
    }
    "unknown difference".to_string()
}

#[test]
fn check_values_cases() {
    let Ok(dir) = std::env::var("OCTAVO_CHECK_CASES") else {
        eprintln!("check cases: no OCTAVO_CHECK_CASES, not checked");
        return;
    };
    if dir.is_empty() {
        eprintln!("check cases: empty OCTAVO_CHECK_CASES, not checked");
        return;
    }

    let mut entries: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read OCTAVO_CHECK_CASES={dir}: {e}"))
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .collect();
    entries.sort_by_key(|e| e.file_name());

    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut equal = 0usize;
    let mut refused = 0usize;
    let mut refusal_reasons: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let mut diffs: Vec<String> = Vec::new();
    let mut checked_ids: Vec<String> = Vec::new();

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
        let whole_check = args.first().is_some_and(|a| a == "check")
            && args.get(1).is_none_or(|a| a.starts_with('-'));
        if !whole_check && args != ["check", "values"] && args != ["check", "cites"] && args != ["check", "lint"] {
            continue;
        }
        checked_ids.push(case_id.clone());

        let expected_stdout = rec["stdout"]
            .as_str()
            .unwrap_or_else(|| panic!("{case_id}: missing stdout"));
        let expected_stderr = rec["stderr"]
            .as_str()
            .unwrap_or_else(|| panic!("{case_id}: missing stderr"));
        let expected_rc = rec["returncode"]
            .as_u64()
            .unwrap_or_else(|| panic!("{case_id}: missing returncode"))
            as u8;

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
            "octavo-check-case-{}-{case_id}-{n}",
            std::process::id()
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
                // Rust writes nothing to stderr here; the cases where Python writes to stderr
                // are config warnings and errors, which `config::load` refuses.
                let got_stdout = got_raw.replace(&resolved_root, "<root>");
                let got_stderr = "";
                if got_rc != expected_rc {
                    diffs.push(format!(
                        "{case_id}: returncode differs (python={expected_rc}, rust={got_rc})"
                    ));
                } else if got_stdout != expected_stdout {
                    diffs.push(format!(
                        "{case_id}: stdout differs: {}",
                        first_diff_line(expected_stdout, &got_stdout)
                    ));
                } else if got_stderr != expected_stderr {
                    diffs.push(format!(
                        "{case_id}: stderr differs: {}",
                        first_diff_line(expected_stderr, got_stderr)
                    ));
                } else {
                    equal += 1;
                }
            }
        }
    }

    let total = checked_ids.len();
    eprintln!(
        "check cases: {equal} equal, {refused} refused, {} differing (of {total})",
        diffs.len()
    );
    for (reason, ids) in &refusal_reasons {
        let sample = ids.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        eprintln!("  refused ({:3}): {reason} [e.g. {sample}]", ids.len());
    }

    assert!(
        diffs.is_empty(),
        "{} of {total} check cases differ:\n{}",
        diffs.len(),
        diffs
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
