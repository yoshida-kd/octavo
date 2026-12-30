//! `octavo bib rekey`: the citations follow the keys renamed in Zotero, ported from
//! `octavo/rekey.py` and `cli.py::bib_rekey`. The manuscripts and `notes/` are changed, never code
//! blocks; the .bib only with `--bib` (it is fetched anew by `octavo bib pull`).

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::cli_json::read_text_universal;
use crate::config::{self, Config};
use crate::prepare::values::{mask_code, unmask_code};
use crate::prepare::{md, preprocess::is_py_ws};
use crate::argparse::Given;
use crate::pytext::{self, JsonError, shown};
use crate::zotero::t;

/// The record: every name that came up -> the name it has at the end of the history, which may take
/// a rename back. Also a plain `{"old": "new"}`.
fn read_map(path: &Path) -> Result<Result<Vec<(String, String)>, String>, String> {
    let at = shown(path);
    let data = match pytext::read_json(path) {
        Ok(v) => v,
        Err(JsonError::Python(why)) => return Ok(Err(format!("{at}: {why}"))),
        Err(JsonError::Unsupported) => return Err("the record is not plain JSON".into()),
    };
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    match &data {
        Value::Object(m) if m.get("renamed").is_some_and(Value::is_array) => {
            for r in m["renamed"].as_array().into_iter().flatten() {
                pairs.push((r["old"].as_str().unwrap_or(""), r["new"].as_str().unwrap_or("")));
            }
        }
        Value::Object(m) if m.values().all(Value::is_string) => {
            pairs.extend(m.iter().map(|(k, v)| (k.as_str(), v.as_str().unwrap_or(""))));
        }
        _ => return Ok(Err(format!("{at}: no \"renamed\" list"))),
    }
    let mut last: Map<String, Value> = Map::new();
    for (old, new) in pairs {
        if old.is_empty() || new.is_empty() || old == new {
            continue;
        }
        for name in [old, new] {
            last.entry(name).or_insert_with(|| name.into());
        }
        for v in last.values_mut().filter(|v| *v == old) {
            *v = new.into();
        }
    }
    let changed = last.into_iter().filter_map(|(k, v)| Some((k, v.as_str()?.to_string())));
    Ok(Ok(changed.filter(|(k, v)| k != v).collect()))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn in_key(c: char) -> bool {
    ":.#$%&+?<>~/-".contains(c)
}

/// The text with its citations under the new keys, and how many changed.
fn rewrite(text: &str, mapping: &[(String, String)]) -> (String, usize) {
    if mapping.is_empty() {
        return (text.to_string(), 0);
    }
    let (masked, kept) = mask_code(text);
    let mut by_length: Vec<&(String, String)> = mapping.iter().collect();
    by_length.sort_by_key(|(old, _)| std::cmp::Reverse(old.chars().count()));
    let braced = |s: &str| {
        let (key, _) = s.split_once('}')?;
        mapping.iter().find(|(old, _)| old == key)
    };
    let mut out = String::with_capacity(masked.len());
    let (mut at, mut from, mut n) = (0, 0, 0);
    while let Some(i) = masked[from..].find(['@', '\\']).map(|i| from + i) {
        let rest = &masked[i..];
        from = i + 1;
        let (head, new, end) = if let Some(s) = rest.strip_prefix("\\poscite{") {
            let Some((old, new)) = braced(s) else { continue };
            ("\\poscite{", format!("{new}}}"), "\\poscite{".len() + old.len() + 1)
        } else if let Some(s) = rest.strip_prefix('@') {
            let mut before = masked[..i].chars().rev();
            let (last, second) = (before.next(), before.next());
            let starts = last.is_none_or(|c| !(is_word(c) || ".@-".contains(c)))
                || (last == Some('-') && second.is_some_and(|c| "[;".contains(c) || is_py_ws(c)));
            if !starts {
                continue;
            }
            if let Some((old, new)) = s.strip_prefix('{').and_then(braced) {
                ("@", format!("{{{new}}}"), 1 + old.len() + 2)
            } else {
                // the longest key that ends there: a mark inside it counts only before a word
                let ends = |tail: &str| {
                    let mut c = tail.chars();
                    let (a, b) = (c.next(), c.next());
                    !a.is_some_and(|a| is_word(a) || (in_key(a) && b.is_some_and(is_word)))
                };
                let hit = by_length.iter().find(|(old, _)| s.strip_prefix(old.as_str()).is_some_and(ends));
                let Some((old, new)) = hit else { continue };
                ("@", new.clone(), 1 + old.len())
            }
        } else {
            continue;
        };
        out.push_str(&masked[at..i]);
        out.push_str(head);
        out.push_str(&new);
        n += 1;
        at = i + end;
        from = at;
    }
    out.push_str(&masked[at..]);
    (unmask_code(&out, &kept), n)
}

static ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^(\s*@\w+\s*\{\s*)([^,\s]+)(\s*,)").unwrap());

/// The .bib with its entries under the new keys, how many changed, and the old keys left because
/// the new one is there already.
fn rewrite_bib(text: &str, mapping: &[(String, String)]) -> (String, usize, Vec<String>) {
    let have: HashSet<&str> = ENTRY.captures_iter(text).map(|m| m.get(2).unwrap().as_str()).collect();
    let mut clash: Vec<String> = mapping
        .iter()
        .filter(|(old, new)| have.contains(old.as_str()) && have.contains(new.as_str()))
        .map(|(old, _)| old.clone())
        .collect();
    clash.sort();
    let mut n = 0;
    let new = ENTRY.replace_all(text, |m: &regex::Captures<'_>| {
        match mapping.iter().find(|(old, _)| *old == m[2] && !clash.contains(old)) {
            Some((_, new)) => {
                n += 1;
                format!("{}{new}{}", &m[1], &m[3])
            }
            None => m[0].to_string(),
        }
    });
    (new.into_owned(), n, clash)
}

/// Every `.md` below a folder, links to folders not followed.
fn markdown_below(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().ends_with(".md") {
            out.push(p.clone());
        }
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            markdown_below(&p, out);
        }
    }
}

/// The Markdown to change: the manuscripts with their appendices and translations, and `notes/`.
fn files(cfg: &Config) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = cfg.sources().into_iter().map(|(_, src, _)| src).collect();
    let mut notes = Vec::new();
    markdown_below(&cfg.root.join("notes"), &mut notes);
    notes.sort();
    paths.extend(notes);
    let mut seen = HashSet::new();
    paths.retain(|p| p.is_file() && config::py_resolve(p).is_ok_and(|r| seen.insert(r)));
    paths
}

pub fn run(cfg: &Config, given: &Given) -> Result<u8, String> {
    let Some(record) = given.positional.get(1).filter(|r| !r.is_empty()) else {
        eprintln!("{}", t("usage: octavo bib rekey FILE (a record of renamed keys)", &[]));
        return Ok(2);
    };
    let mapping = match read_map(&pytext::path(record))? {
        Ok(m) => m,
        Err(why) => {
            eprintln!("{why}");
            return Ok(1);
        }
    };
    let dry = given.has("--dry-run");
    // all is read first: what is not text is refused before anything is written
    let text_of = |p: &Path| -> Result<String, String> {
        String::from_utf8(std::fs::read(p).map_err(|e| e.to_string())?).map_err(|_| "a file that is not UTF-8".into())
    };
    let files = files(cfg);
    let texts = files.iter().map(|p| text_of(p)).collect::<Result<Vec<_>, _>>()?;
    let bib = crate::bibcmd::bib_file(cfg);
    let bib_text = if bib.is_file() { Some(text_of(&bib)?) } else { None };
    let write = |p: &Path, text: &str| {
        let r = if dry { Ok(()) } else { std::fs::write(p, text) };
        r.inspect_err(|e| eprintln!("{}", pytext::os_error(e, p))).is_ok()
    };
    let held = crate::locks::hold(cfg); // a renamed key is no change to locked text
    let mut total = 0;
    for (p, text) in files.iter().zip(&texts) {
        let (new, n) = rewrite(text, &mapping);
        if n > 0 {
            total += n;
            println!("  {}: {}", cfg.rel(p), t("{n} {n|citation|citations}", &[("n", &n.to_string())]));
            if !write(p, &new) {
                return Ok(1);
            }
        }
    }
    if !dry {
        held.release();
    }
    if let Some(text) = bib_text.filter(|_| given.has("--bib")) {
        let (new, n, clash) = rewrite_bib(&text, &mapping);
        if n > 0 {
            println!("  {}: {}", cfg.rel(&bib), t("{n} {n|entry|entries}", &[("n", &n.to_string())]));
            if !write(&bib, &new) {
                return Ok(1);
            }
        }
        for k in &clash {
            let new = mapping.iter().find(|(old, _)| old == k).map_or("", |(_, new)| new);
            println!("{}", t("  [skipped] {key}: the .bib already has {new}", &[("key", k), ("new", new)]));
        }
    }
    let counts = [("n", total.to_string()), ("m", mapping.len().to_string())];
    let counts: Vec<(&str, &str)> = counts.iter().map(|(k, v)| (*k, v.as_str())).collect();
    if dry {
        let en = "would change {n} {n|citation|citations} ({m} renamed {m|key|keys} in the record); nothing written";
        println!("{}", t(en, &counts));
        return Ok(0);
    }
    println!("{}", t("changed {n} {n|citation|citations} ({m} renamed {m|key|keys} in the record)", &counts));
    let have: HashSet<String> = read_text_universal(&bib)
        .map(|text| ENTRY.captures_iter(&text).map(|m| m[2].to_string()).collect())
        .unwrap_or_default();
    let mut cited: BTreeSet<String> = BTreeSet::new();
    for p in &files {
        cited.extend(md::cited_keys(&read_text_universal(p)?, None));
    }
    let missing = cited.iter().filter(|k| mapping.iter().any(|(_, new)| new == *k) && !have.contains(*k)).count();
    if missing > 0 {
        println!(
            "{}",
            t(
                "{n} new {n|key is|keys are} not in {path} yet: octavo bib pull",
                &[("n", &missing.to_string()), ("path", &cfg.rel(&bib))]
            )
        );
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn rewrite_forms() {
        let m = vec![("smith2009a".to_string(), "smith2009".to_string())];
        let text = concat!(
            "As @smith2009a shows [-@smith2009a, p. 3; @other2001]. End @smith2009a.\n",
            "Braced @{smith2009a}, \\poscite{smith2009a}, not @smith2009ab nor @smith2009a.b ",
            "nor mail@smith2009a nor `@smith2009a`.\n\n```\n@smith2009a\n```\n"
        );
        let (got, n) = rewrite(text, &m);
        assert_eq!(n, 5);
        let want = text
            .replace("@smith2009a shows", "@smith2009 shows")
            .replace("[-@smith2009a,", "[-@smith2009,")
            .replace("End @smith2009a.", "End @smith2009.")
            .replace("@{smith2009a}", "@{smith2009}")
            .replace("poscite{smith2009a}", "poscite{smith2009}");
        assert_eq!(got, want);
    }

    #[test]
    fn record_is_followed_in_order() {
        let dir = std::env::temp_dir().join(format!("octavo-rekey-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("r.json");

        std::fs::write(
            &p,
            r#"{"renamed":[{"old":"a","new":"b"},{"old":"b","new":"c"},{"old":"x","new":"y"},{"old":"y","new":"x"}]}"#,
        )
        .unwrap();
        let got: BTreeMap<String, String> = read_map(&p).unwrap().unwrap().into_iter().collect();
        assert_eq!(
            got,
            BTreeMap::from([
                ("a".into(), "c".into()),
                ("b".into(), "c".into()),
                ("y".into(), "x".into()),
            ])
        );

        std::fs::write(
            &p,
            r#"{"renamed":[{"old":"smith2009a","new":"smith2009"},{"old":"smith2009","new":"smith2009a","undo":true}]}"#,
        )
        .unwrap();
        let m = read_map(&p).unwrap().unwrap();
        assert_eq!(m, vec![("smith2009".into(), "smith2009a".into())]);
        assert_eq!(rewrite("[@smith2009] [@smith2009a]", &m).0, "[@smith2009a] [@smith2009a]");

        std::fs::write(&p, r#"{"k2001a":"k2001"}"#).unwrap();
        assert_eq!(read_map(&p).unwrap().unwrap(), vec![("k2001a".into(), "k2001".into())]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
