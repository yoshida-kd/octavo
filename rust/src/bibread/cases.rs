//! Replays the recorded pandoc readings (`OCTAVO_BIBREAD_CASES`: a folder of `{bib, lang, refs |
//! error}` files) and compares them with `read`.

use std::collections::BTreeMap;

use serde_json::Value;

fn first_diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                match y.get(k) {
                    None => return Some(format!("{path}/{k}: ours has it, pandoc does not: {v}")),
                    Some(w) => {
                        if let Some(d) = first_diff(v, w, &format!("{path}/{k}")) {
                            return Some(d);
                        }
                    }
                }
            }
            y.keys()
                .find(|k| !x.contains_key(*k))
                .map(|k| format!("{path}/{k}: only in pandoc: {}", y[k]))
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, (v, w)) in x.iter().zip(y).enumerate() {
                if let Some(d) = first_diff(v, w, &format!("{path}/{i}")) {
                    return Some(d);
                }
            }
            (x.len() != y.len())
                .then(|| format!("{path}: length {} vs pandoc {}", x.len(), y.len()))
        }
        _ => (a != b).then(|| format!("{path}: ours {a} vs pandoc {b}")),
    }
}

#[test]
fn recorded_readings() {
    let Ok(dir) = std::env::var("OCTAVO_BIBREAD_CASES") else {
        println!("not checked: OCTAVO_BIBREAD_CASES is not set");
        return;
    };
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let (mut equal, mut differ) = (0usize, 0usize);
    let mut refused: BTreeMap<String, usize> = BTreeMap::new();
    let mut diffs: Vec<String> = Vec::new();
    for f in &files {
        let case: Value = serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        let bib = case["bib"].as_str().unwrap();
        let lang = case["lang"].as_str();
        match super::read(bib, lang) {
            Err(r) => *refused.entry(r.0).or_default() += 1,
            Ok(ours) => {
                let Some(refs) = case.get("refs") else {
                    differ += 1;
                    diffs.push(format!("{}: pandoc failed, we read it", f.display()));
                    continue;
                };
                let ours = Value::Array(ours);
                match first_diff(&ours, refs, "") {
                    None => equal += 1,
                    Some(d) => {
                        differ += 1;
                        if let Ok(out) = std::env::var("OCTAVO_BIBREAD_DIFFS") {
                            use std::io::Write;
                            let mut o = std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(out)
                                .unwrap();
                            writeln!(
                                o,
                                "{}",
                                serde_json::json!({"file": f.display().to_string(), "ours": ours})
                            )
                            .unwrap();
                        }
                        diffs.push(format!("{} [{}]: {d}", f.display(), lang.unwrap_or("none")));
                    }
                }
            }
        }
    }
    println!(
        "bibread cases: {} equal, {} refused, {} differing",
        equal,
        refused.values().sum::<usize>(),
        differ
    );
    for (why, n) in &refused {
        println!("  refused {n:5}  {why}");
    }
    for d in diffs.iter().take(40) {
        println!("  DIFF {d}");
    }
    assert!(
        differ == 0,
        "{differ} readings differ from pandoc; first: {}",
        diffs[0]
    );
}
