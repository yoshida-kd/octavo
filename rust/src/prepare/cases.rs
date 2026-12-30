//! Recorded calls of the Python version's text functions, replayed here: `cases/<module>.<function>.jsonl`, one call a
//! line, made from the tests that held them (`tools/rust-compare/record_prepare.py`). `OCTAVO_PREPARE_CASES=<dir>` replays
//! other records instead (whole manuscripts, which are not kept here, and the build's `build.*` / `deck.*`).

use fancy_regex::Regex as FancyRegex;
use serde_json::Value;
use std::io::BufRead;
use std::sync::LazyLock;

use super::preprocess::py_str;

/// Every recorded call of `key` (`<module>.<function>`), with what `run` gives for it compared
/// with what Python gave. `run` gets the record (`args`, `calls`) and returns the result as JSON.
pub fn check(key: &str, mut run: impl FnMut(&Value) -> Value) {
    let other = std::env::var_os("OCTAVO_PREPARE_CASES").map(std::path::PathBuf::from);
    let own = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/prepare/cases");
    let path = other.as_ref().unwrap_or(&own).join(format!("{key}.jsonl"));
    let Ok(file) = std::fs::File::open(&path) else {
        assert!(other.is_some() || key.starts_with("build.") || key.starts_with("deck."), "no records at {}", path.display());
        eprintln!("{key}: no records at {}", path.display());
        return;
    };
    let mut n = 0;
    let mut wrong = Vec::new();
    for line in std::io::BufReader::new(file).lines() {
        let rec: Value = serde_json::from_str(&line.expect("a line")).expect("JSON");
        n += 1;
        let got = run(&rec);
        if got != rec["result"] {
            wrong.push(format!(
                "case {n}\n  args: {}\n  python: {}\n  rust:   {}",
                short(&rec["args"].to_string()),
                short(&rec["result"].to_string()),
                short(&got.to_string())
            ));
        }
    }
    assert!(wrong.is_empty(), "{key}: {} of {n} differ\n{}", wrong.len(), wrong.iter().take(3).cloned().collect::<Vec<_>>().join("\n"));
}

/// What a callback passed to the Python function answered for `args` (from the record).
pub fn answer(rec: &Value, param: &str, args: &Value) -> Value {
    rec["calls"][param]
        .as_array()
        .and_then(|calls| calls.iter().find(|c| &c[0] == args))
        .map(|c| c[1].clone())
        .unwrap_or_else(|| panic!("no recorded answer of {param} for {args}"))
}

pub fn s<'a>(rec: &'a Value, arg: &str) -> &'a str {
    rec["args"][arg].as_str().unwrap_or_else(|| panic!("argument {arg} is not a string"))
}

fn short(s: &str) -> String {
    if s.chars().count() > 600 {
        let head: String = s.chars().take(600).collect();
        format!("{head}…")
    } else {
        s.to_string()
    }
}

static SLOT: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\}(?!\})").unwrap());
static PLURAL: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\|([^{}|]*)\|([^{}|]*)\}(?!\})").unwrap());

fn fancy_sub(
    re: &FancyRegex,
    text: &str,
    mut f: impl FnMut(&fancy_regex::Captures<'_>) -> String,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in re.captures_iter(text) {
        let caps = caps.expect("regex match");
        let m = caps.get(0).unwrap();
        out.push_str(&text[last..m.start()]);
        out.push_str(&f(&caps));
        last = m.end();
    }
    out.push_str(&text[last..]);
    out
}

fn count_val(v: &Value) -> Option<i64> {
    if let Some(i) = v.as_i64() {
        return Some(i);
    }
    if let Some(b) = v.as_bool() {
        return Some(i64::from(b));
    }
    py_str(v).replace(',', "").parse::<i64>().ok()
}

/// Format a report entry in English following `octavo/i18n.py:t()`.
pub fn render_report_line(m: &Value) -> String {
    let head = match m
        .get("tag")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(tag) => format!("[{tag}] "),
        None => String::new(),
    };
    let text = m["text"].as_str().unwrap_or("");
    let slots = m.get("slots").and_then(Value::as_object);
    let Some(kw) = slots.filter(|s| !s.is_empty()) else {
        return format!("{head}{text}");
    };
    let out = fancy_sub(&PLURAL, text, |c| {
        let name = &c[1];
        let Some(val) = kw.get(name) else {
            return c[0].to_string();
        };
        let form = if count_val(val) == Some(1) {
            &c[2]
        } else {
            &c[3]
        };
        form.replace('#', &py_str(val))
    });
    let out = fancy_sub(&SLOT, &out, |c| {
        let name = &c[1];
        match kw.get(name) {
            Some(val) => py_str(val),
            None => c[0].to_string(),
        }
    });
    format!("{head}{out}")
}
