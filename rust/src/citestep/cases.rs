//! Replays the recorded pandoc citation runs (`OCTAVO_CITE_CASES`: a folder of `{doc, args,
//! files, out}` JSON files) and compares `citestep::run` against pandoc's exact stdout.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn first_diff_line(ours: &str, pandoc: &str) -> Option<String> {
    if ours == pandoc {
        return None;
    }
    let a: Vec<&str> = ours.split('\n').collect();
    let b: Vec<&str> = pandoc.split('\n').collect();
    for (idx, (la, lb)) in a.iter().zip(b.iter()).enumerate() {
        if la != lb {
            return Some(format!("line {}:\n    ours:   {la:?}\n    pandoc: {lb:?}", idx + 1));
        }
    }
    Some(format!(
        "line count ours={} vs pandoc={} (first extra at line {}): ours={:?} pandoc={:?}",
        a.len(),
        b.len(),
        a.len().min(b.len()) + 1,
        a.get(a.len().min(b.len())),
        b.get(a.len().min(b.len())),
    ))
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "octavo-citestep-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn recorded_citation_runs() {
    let Ok(dir) = std::env::var("OCTAVO_CITE_CASES") else {
        println!("not checked: OCTAVO_CITE_CASES is not set");
        return;
    };
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no JSON cases found in {dir}");

    let mut equal = 0usize;
    let mut differ = 0usize;
    let mut refused: BTreeMap<String, usize> = BTreeMap::new();
    let mut diffs: Vec<String> = Vec::new();

    for (case_idx, f) in files.iter().enumerate() {
        let case: Value = serde_json::from_str(&fs::read_to_string(f).unwrap()).unwrap();
        let doc = case["doc"].as_str().unwrap();
        let raw_args: Vec<String> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let files_map = case["files"].as_object().unwrap();

        let td = TempDir::new(&format!("case-{case_idx}"));
        let mut path_map: HashMap<String, String> = HashMap::new();
        for (idx, (orig_path, content)) in files_map.iter().enumerate() {
            let fname = Path::new(orig_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file");
            // Keep filename intact (so lua-filter name and .bib/.csl extension are preserved)
            let sub = td.0.join(format!("f{idx}"));
            fs::create_dir_all(&sub).unwrap();
            let dest = sub.join(fname);
            fs::write(&dest, content.as_str().unwrap()).unwrap();
            path_map.insert(orig_path.clone(), dest.to_string_lossy().into_owned());
        }

        let rewritten_args: Vec<String> = raw_args
            .iter()
            .map(|a| path_map.get(a).cloned().unwrap_or_else(|| a.clone()))
            .collect();

        match super::run(doc, &rewritten_args, &td.0) {
            Err(r) => *refused.entry(r.0).or_default() += 1,
            Ok(ours) => {
                let Some(want) = case.get("out").and_then(Value::as_str) else {
                    differ += 1;
                    diffs.push(format!("{}: pandoc failed, we succeeded", f.display()));
                    continue;
                };
                match first_diff_line(&ours, want) {
                    None => equal += 1,
                    Some(d) => {
                        differ += 1;
                        diffs.push(format!("{}: {d}", f.display()));
                    }
                }
            }
        }
    }

    println!(
        "citestep cases: {} equal, {} refused, {} differing (of {})",
        equal,
        refused.values().sum::<usize>(),
        differ,
        files.len()
    );
    for (why, n) in &refused {
        println!("  refused {n:5}  {why}");
    }
    for d in diffs.iter().take(40) {
        println!("  DIFF {d}");
    }
    assert!(
        differ == 0,
        "{differ} citation runs differ from pandoc; first: {}",
        diffs[0]
    );
}

#[test]
fn refuses_unsupported_args_filters_styles_and_metadata() {
    let td = TempDir::new("refusals");
    let csl_author = td.0.join("author.csl");
    fs::write(
        &csl_author,
        r#"<?xml version="1.0" encoding="utf-8"?>
<style xmlns="http://purl.org/net/xbiblio/csl" class="in-text" version="1.0">
  <info><title>Test</title><id>test</id></info>
  <citation><layout><text variable="title"/></layout></citation>
</style>"#,
    )
    .unwrap();
    let csl_note = td.0.join("note.csl");
    fs::write(
        &csl_note,
        r#"<?xml version="1.0" encoding="utf-8"?>
<style xmlns="http://purl.org/net/xbiblio/csl" class="note" version="1.0">
  <info><title>Note</title><id>note</id></info>
  <citation><layout><text variable="title"/></layout></citation>
</style>"#,
    )
    .unwrap();
    let bib = td.0.join("refs.bib");
    fs::write(&bib, "@article{a, author={Smith, J.}, title={T}, year={2020}}\n").unwrap();
    let csl_json = td.0.join("refs.json");
    fs::write(&csl_json, "[]").unwrap();

    let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let csl_a = csl_author.to_string_lossy().into_owned();
    let csl_n = csl_note.to_string_lossy().into_owned();
    let bib_s = bib.to_string_lossy().into_owned();
    let json_s = csl_json.to_string_lossy().into_owned();

    // Unknown CLI flag
    let r = super::run("X [@a]\n", &s(&["-f", "markdown+raw_attribute", "-t", "typst-citations", "--standalone", "--citeproc", "--csl", &csl_a]), &td.0);
    assert!(r.unwrap_err().0.contains("unsupported flag"));

    // Unknown Lua filter
    let r = super::run("X [@a]\n", &s(&["-f", "markdown+raw_attribute", "-t", "typst-citations", "--lua-filter", "other.lua", "--csl", &csl_a]), &td.0);
    assert!(r.unwrap_err().0.contains("unsupported lua filter"));

    // Unsupported output format
    let r = super::run("X [@a]\n", &s(&["-f", "markdown+raw_attribute", "-t", "html", "--citeproc", "--csl", &csl_a]), &td.0);
    assert!(r.unwrap_err().0.contains("unsupported output format"));

    // Unsupported input format
    let r = super::run("X [@a]\n", &s(&["-f", "gfm", "-t", "typst-citations", "--citeproc", "--csl", &csl_a]), &td.0);
    assert!(r.unwrap_err().0.contains("unsupported input format"));

    // Note style
    let r = super::run("X [@a]\n", &s(&["-f", "markdown+raw_attribute", "-t", "typst-citations", "--citeproc", "--bibliography", &bib_s, "--csl", &csl_n]), &td.0);
    assert!(r.unwrap_err().0.contains("note style"));

    // Non-.bib bibliography
    let r = super::run("X [@a]\n", &s(&["-f", "markdown+raw_attribute", "-t", "typst-citations", "--citeproc", "--bibliography", &json_s, "--csl", &csl_a]), &td.0);
    assert!(r.unwrap_err().0.contains("unsupported extension"));

    // Missing --csl
    let r = super::run("X [@a]\n", &s(&["-f", "markdown+raw_attribute", "-t", "typst-citations", "--citeproc", "--bibliography", &bib_s]), &td.0);
    assert!(r.unwrap_err().0.contains("missing --csl"));

    // Unsupported metadata key
    let r = super::run("---\ncsl-locale: de-DE\n---\n\nX [@a]\n", &s(&["-f", "markdown+raw_attribute", "-t", "typst-citations", "--citeproc", "--bibliography", &bib_s, "--csl", &csl_a]), &td.0);
    assert!(r.unwrap_err().0.contains("unsupported key csl-locale"));
}
