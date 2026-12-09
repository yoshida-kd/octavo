//! Recorded runs of `octavo init` and `octavo new` (`OCTAVO_SCAFFOLD_CASES`, written by
//! `tools/rust-compare/record_scaffold.py`), replayed in-process against `crate::scaffold`.
//! Without `OCTAVO_SCAFFOLD_CASES`, prints "not checked" and passes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::config::py_resolve;
use crate::scaffold::{RunOpts, parse_args, run_with};

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_tree(&from, &to)?;
        } else if ty.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn collect_tree(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_dir() {
            collect_tree(base, &path, out)?;
        } else if ty.is_file() {
            let rel = path
                .strip_prefix(base)
                .expect("strip_prefix")
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.insert(rel, fs::read(&path)?);
        }
    }
    Ok(())
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if !clean.len().is_multiple_of(4) {
        return Err(format!("invalid base64 length {}", clean.len()));
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let a = val(chunk[0]).ok_or_else(|| "invalid base64 char".to_string())?;
        let b = val(chunk[1]).ok_or_else(|| "invalid base64 char".to_string())?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2]).ok_or_else(|| "invalid base64 char".to_string())?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3]).ok_or_else(|| "invalid base64 char".to_string())?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

fn first_diff_line(expected: &str, got: &str) -> String {
    let exp_lines: Vec<&str> = expected.split('\n').collect();
    let got_lines: Vec<&str> = got.split('\n').collect();
    let n = exp_lines.len().max(got_lines.len());
    for i in 0..n {
        let e = exp_lines.get(i).copied().unwrap_or("<EOF>");
        let g = got_lines.get(i).copied().unwrap_or("<EOF>");
        if e != g {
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

fn compare_trees(
    expected_files: &serde_json::Map<String, Value>,
    actual_files: &BTreeMap<String, Vec<u8>>,
    resolved_root: &str,
) -> Option<String> {
    let exp_keys: BTreeSet<&str> = expected_files.keys().map(String::as_str).collect();
    let got_keys: BTreeSet<&str> = actual_files.keys().map(String::as_str).collect();
    if exp_keys != got_keys {
        let missing: Vec<&str> = exp_keys.difference(&got_keys).copied().collect();
        let extra: Vec<&str> = got_keys.difference(&exp_keys).copied().collect();
        return Some(format!(
            "file set differs:\n  missing: {missing:?}\n  extra:   {extra:?}"
        ));
    }
    for (rel, exp_val) in expected_files {
        let got_bytes = &actual_files[rel];
        if let Some(exp_text) = exp_val.as_str() {
            match std::str::from_utf8(got_bytes) {
                Ok(s) => {
                    let norm = s.replace(resolved_root, "<root>");
                    if norm != exp_text {
                        return Some(format!("file {rel}: {}", first_diff_line(exp_text, &norm)));
                    }
                }
                Err(_) => {
                    return Some(format!(
                        "file {rel}: expected UTF-8 text, got non-UTF-8 ({} bytes)",
                        got_bytes.len()
                    ));
                }
            }
        } else if let Some(b64) = exp_val.get("base64").and_then(Value::as_str) {
            let exp_bytes = match decode_base64(b64) {
                Ok(b) => b,
                Err(e) => return Some(format!("file {rel}: invalid expected base64: {e}")),
            };
            if got_bytes.as_slice() != exp_bytes.as_slice() {
                let first = exp_bytes
                    .iter()
                    .zip(got_bytes.iter())
                    .position(|(a, b)| a != b)
                    .unwrap_or_else(|| exp_bytes.len().min(got_bytes.len()));
                return Some(format!(
                    "file {rel}: binary mismatch at byte {first} (python {} bytes, rust {} bytes)",
                    exp_bytes.len(),
                    got_bytes.len()
                ));
            }
        } else {
            return Some(format!("file {rel}: unexpected case.json entry format"));
        }
    }
    None
}

#[test]
fn recorded_scaffold_cases() {
    let env_var = "OCTAVO_SCAFFOLD_CASES";
    let Ok(dir) = std::env::var(env_var) else {
        eprintln!("scaffold cases: no {env_var}, not checked");
        return;
    };
    if dir.is_empty() {
        eprintln!("scaffold cases: empty {env_var}, not checked");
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
        let cwd_rel = rec["cwd"]
            .as_str()
            .unwrap_or_else(|| panic!("{case_id}: missing cwd"));
        let expected_stdout = rec["stdout"]
            .as_str()
            .unwrap_or_else(|| panic!("{case_id}: missing stdout"));
        let expected_stderr = rec["stderr"]
            .as_str()
            .unwrap_or_else(|| panic!("{case_id}: missing stderr"));
        let expected_rc = rec["returncode"]
            .as_u64()
            .unwrap_or_else(|| panic!("{case_id}: missing returncode")) as u8;
        let today = rec["today"].as_str();
        let expected_files = rec["files"]
            .as_object()
            .unwrap_or_else(|| panic!("{case_id}: missing files"));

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
            "octavo-scaffold-case-{}-{}-{n}",
            std::process::id(),
            case_id
        ));
        let _ = fs::remove_dir_all(&tmp_base);
        let work = tmp_base.join("work");
        let empty_home = tmp_base.join("home");
        let empty_user_templates = empty_home.join(".config").join("octavo").join("templates");
        fs::create_dir_all(&empty_home).unwrap();
        copy_tree(&case_dir.join("before"), &work)
            .unwrap_or_else(|e| panic!("{case_id}: copy before failed: {e}"));

        let resolved_root = py_resolve(&work)
            .unwrap_or_else(|_| panic!("{case_id}: cannot resolve {}", work.display()))
            .to_string_lossy()
            .into_owned();
        let work_cwd = if cwd_rel == "." || cwd_rel.is_empty() {
            work.clone()
        } else {
            work.join(cwd_rel)
        };

        let opts = RunOpts {
            cwd: Some(&work_cwd),
            user_templates_dir: Some(&empty_user_templates),
            use_disk_bundled: false,
            today,
            lang: "en",
        };
        let res = run_with(&cmd, opts);

        let outcome = match res {
            Err(reason) => {
                refused += 1;
                refusal_reasons.entry(reason).or_default().push(case_id);
                Ok(())
            }
            Ok(out) => {
                let got_stdout = out.stdout.replace(&resolved_root, "<root>");
                let got_stderr = out.stderr.replace(&resolved_root, "<root>");
                if out.code != expected_rc {
                    Err(format!(
                        "{case_id} ({args:?}): returncode differs (python={expected_rc}, rust={})",
                        out.code
                    ))
                } else if got_stdout != expected_stdout {
                    Err(format!(
                        "{case_id} ({args:?}): stdout differs: {}",
                        first_diff_line(expected_stdout, &got_stdout)
                    ))
                } else if got_stderr != expected_stderr {
                    Err(format!(
                        "{case_id} ({args:?}): stderr differs: {}",
                        first_diff_line(expected_stderr, &got_stderr)
                    ))
                } else {
                    let mut actual_files = BTreeMap::new();
                    collect_tree(&work, &work, &mut actual_files)
                        .unwrap_or_else(|e| panic!("{case_id}: collect tree failed: {e}"));
                    if let Some(detail) =
                        compare_trees(expected_files, &actual_files, &resolved_root)
                    {
                        Err(format!("{case_id} ({args:?}): {detail}"))
                    } else {
                        equal += 1;
                        Ok(())
                    }
                }
            }
        };

        let _ = fs::remove_dir_all(&tmp_base);
        if let Err(msg) = outcome {
            diffs.push(msg);
        }
    }

    let total = equal + refused + diffs.len();
    eprintln!(
        "scaffold cases: {equal} equal, {refused} refused, {} diff (of {total})",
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
        "{} of {total} scaffold cases differed:\n{}",
        diffs.len(),
        diffs
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
