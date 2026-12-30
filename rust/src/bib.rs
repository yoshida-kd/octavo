//! BibTeX / BibLaTeX reader, ported from `octavo/bib.py`.
//!
//! Keeps Python's exact behaviour: string positions count Unicode code points, invalid UTF-8 bytes
//! are replaced (`errors='replace'`), whitespace collapsing splits on any Unicode whitespace, and
//! entries and fields preserve file order (`serde_json` with `preserve_order`).

#![allow(dead_code)]

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::UNIX_EPOCH;

use regex::Regex;
use serde_json::{Map, Value};

/// One parsed `.bib` entry: `type`, `_src`, `_order`, then fields in file order.
pub type Entry = Map<String, Value>;

/// All entries from a `.bib` file (`{key: Entry}`), keeping first-seen file order.
pub type Entries = Map<String, Value>;

static ENTRY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@(\w+)\s*\{\s*([^,\s}]+)\s*,").unwrap());
static FIELD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\w+)\s*=\s*").unwrap());
static AND_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+and\s+").unwrap());
static YEAR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{4}").unwrap());
static KEY_VALID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\w:.#$%&+?<>~/-]+\z").unwrap());
static NON_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\W").unwrap());

const CORP_WORDS: &[&str] = &[
    "organization",
    "organisation",
    "office",
    "bureau",
    "development",
    "association",
    "commission",
    "ministry",
    "agency",
    "department",
    "institute",
    "university",
    "bank",
    "nations",
    "council",
    "省",
    "庁",
    "機構",
    "協会",
    "学会",
    "委員会",
    "研究所",
    "大学",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    path: PathBuf,
    size: u64,
    mtime_ns: i128,
}

static PARSED: LazyLock<Mutex<Option<(Stamp, Entries)>>> = LazyLock::new(|| Mutex::new(None));

fn is_py_ws(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\x1c'..='\x1f')
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_ws)
}

fn py_split_ws(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_py_ws).filter(|p| !p.is_empty())
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::new();
    for (idx, part) in py_split_ws(s).enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '\u{3000}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        )
    })
}

fn normalize_newlines(s: &str) -> Cow<'_, str> {
    if !s.contains('\r') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

fn mtime_ns(meta: &fs::Metadata) -> i128 {
    match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        },
        Err(_) => 0,
    }
}

fn field_nonempty<'a>(entry: &'a Entry, key: &str) -> Option<&'a str> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------- parser

/// Parse a `.bib` file, caching the last result by `(resolved path, size, mtime ns)` as Python's
/// `bib.parse` does. Returns an empty map if the file cannot be stat'd, and always returns a fresh
/// clone so callers may mutate it without affecting the cache.
pub fn parse(path: &Path) -> Entries {
    let Ok(meta) = fs::metadata(path) else {
        return Entries::new();
    };
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let stamp = Stamp {
        path: resolved,
        size: meta.len(),
        mtime_ns: mtime_ns(&meta),
    };
    {
        let cache = PARSED.lock().unwrap();
        if let Some((cached_stamp, entries)) = cache.as_ref()
            && *cached_stamp == stamp
        {
            return entries.clone();
        }
    }
    let out = _parse(path);
    {
        let mut cache = PARSED.lock().unwrap();
        *cache = Some((stamp, out.clone()));
    }
    out
}

/// Parse BibTeX raw bytes directly (for content-keyed preview caches).
pub fn parse_bytes(bytes: &[u8], path: &Path) -> Entries {
    let decoded = String::from_utf8_lossy(bytes);
    let text = normalize_newlines(&decoded);
    let src = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    parse_str(&text, &src)
}

/// Uncached port of `octavo/bib.py::_parse`.
pub fn _parse(path: &Path) -> Entries {
    let Ok(bytes) = fs::read(path) else {
        return Entries::new();
    };
    parse_bytes(&bytes, path)
}

/// Parse BibTeX text directly (the body of `_parse`, separated for testing).
pub fn parse_str(t: &str, src: &str) -> Entries {
    let mut out = Entries::new();
    let mut i = 0usize;
    let mut order = 0usize;

    while let Some(caps) = ENTRY_RE.captures_at(t, i) {
        let m = caps.get(0).unwrap();
        let kind = caps[1].to_lowercase();
        if matches!(kind.as_str(), "comment" | "preamble" | "string") {
            i = m.end();
            continue;
        }

        let j = m.end();
        let mut depth: isize = 1;
        let mut last_start: Option<usize> = None;
        let mut end = j;
        for (rel, ch) in t[j..].char_indices() {
            let pos = j + rel;
            depth += isize::from(ch == '{') - isize::from(ch == '}');
            last_start = Some(pos);
            end = pos + ch.len_utf8();
            if depth == 0 {
                break;
            }
        }
        // Python's `t[j:k - 1]` drops the final code point (closing `}` or last char at EOF).
        let body = match last_start {
            Some(stop) => &t[j..stop],
            None => "",
        };
        i = end;

        let mut entry = Entry::new();
        entry.insert("type".to_string(), Value::String(kind));
        entry.insert("_src".to_string(), Value::String(src.to_string()));
        entry.insert("_order".to_string(), Value::from(order));
        for (k, v) in _fields(body) {
            entry.insert(k, v);
        }
        // `serde_json::Map` with `preserve_order` updates existing keys in place, keeping their
        // first position — matching Python's `dict`.
        out.insert(caps[2].to_string(), Value::Object(entry));
        order += 1;
    }

    out
}

/// Port of `octavo/bib.py::_fields`.
pub fn _fields(body: &str) -> Map<String, Value> {
    let mut f = Map::new();
    let mut p = 0usize;

    while let Some(caps) = FIELD_RE.captures_at(body, p) {
        let fm = caps.get(0).unwrap();
        let q = fm.end();
        let (val, r) = match body.as_bytes().get(q) {
            Some(b'{') | Some(b'"') => {
                let open_c = if body.as_bytes()[q] == b'{' { '{' } else { '"' };
                let mut d: isize = 1;
                let mut prev_ch = open_c;
                let mut last_start: Option<usize> = None;
                let mut end = q + 1;
                for (rel, ch) in body[q + 1..].char_indices() {
                    let pos = q + 1 + rel;
                    if open_c == '{' {
                        d += isize::from(ch == '{') - isize::from(ch == '}');
                    } else if ch == '"' && prev_ch != '\\' {
                        d -= 1;
                    }
                    prev_ch = ch;
                    last_start = Some(pos);
                    end = pos + ch.len_utf8();
                    if d == 0 {
                        break;
                    }
                }
                let val = match last_start {
                    Some(stop) => &body[q + 1..stop],
                    None => "",
                };
                (val, end)
            }
            _ => {
                let r = body[q..].find(',').map_or(body.len(), |off| q + off);
                (&body[q..r], r)
            }
        };
        f.insert(caps[1].to_lowercase(), Value::String(collapse_ws(val)));
        p = r;
    }

    f
}

// ---------------------------------------------------------------- authors & year

/// Port of `octavo/bib.py::_surname`.
pub fn _surname(name: &str) -> String {
    let name = py_strip(name);
    if name.starts_with('{') && name.ends_with('}') {
        return py_strip(&name[1..name.len() - 1]).to_string();
    }
    let name = name.replace(['{', '}'], "");
    if let Some((first, _)) = name.split_once(',') {
        return py_strip(first).to_string();
    }
    if has_cjk(&name) {
        if let Some(first) = py_split_ws(&name).next() {
            return py_strip(first).to_string();
        }
        return name;
    }
    if let Some(last) = py_split_ws(&name).last() {
        return last.to_string();
    }
    name
}

/// Port of `octavo/bib.py::surnames`.
pub fn surnames(entry: &Entry) -> Vec<String> {
    let au = field_nonempty(entry, "author")
        .or_else(|| field_nonempty(entry, "editor"))
        .unwrap_or("");
    if au.is_empty() {
        return Vec::new();
    }
    AND_RE
        .split(au)
        .filter(|a| !py_strip(a).is_empty())
        .map(_surname)
        .collect()
}

/// Port of `octavo/bib.py::year`.
pub fn year(entry: &Entry) -> String {
    let v = field_nonempty(entry, "date")
        .or_else(|| field_nonempty(entry, "year"))
        .or_else(|| field_nonempty(entry, "pubstate"))
        .unwrap_or("");
    if let Some(m) = YEAR_RE.find(v) {
        return m.as_str().to_string();
    }
    let head: String = v.chars().take(12).collect();
    if head.is_empty() {
        "n.d.".to_string()
    } else {
        head
    }
}

/// Port of `octavo/bib.py::narrative_authors`.
pub fn narrative_authors(entry: &Entry, lang: &str) -> String {
    let names = surnames(entry);
    if names.is_empty() {
        return "?".to_string();
    }
    let ja = lang == "ja" || names.iter().any(|n| has_cjk(n));
    match names.len() {
        1 => names[0].clone(),
        2 => {
            if ja {
                format!("{}・{}", names[0], names[1])
            } else {
                format!("{} and {}", names[0], names[1])
            }
        }
        _ => {
            if ja {
                format!("{}ほか", names[0])
            } else {
                format!("{} et al.", names[0])
            }
        }
    }
}

/// Port of `octavo/bib.py::possessive`.
pub fn possessive(entry: &Entry, lang: &str) -> String {
    let a = narrative_authors(entry, lang);
    if lang == "ja" || has_cjk(&a) {
        return a;
    }
    if a.ends_with('s') && !a.ends_with("et al.") {
        format!("{a}'")
    } else {
        format!("{a}'s")
    }
}

// ---------------------------------------------------------------- inspection

/// Port of `octavo/bib.py::accepted_reason`.
pub fn accepted_reason<'a>(
    accepted: &'a HashMap<(String, String), String>,
    key: &str,
    issue: &str,
) -> Option<&'a str> {
    if let Some(reason) = accepted.get(&(key.to_string(), issue.to_string())) {
        return Some(reason.as_str());
    }
    if let Some(ja) = crate::cli_json::ja_of(issue)
        && let Some(reason) = accepted.get(&(key.to_string(), ja.to_string()))
    {
        return Some(reason.as_str());
    }
    accepted.get(&(key.to_string(), String::new())).map(String::as_str)
}

/// `bib_accepted` of octavo.toml: `{key: {finding: reason}}`, or `{key: reason}` for every finding about
/// that entry (kept under an empty finding).
pub fn accepted_of(values: &Map<String, Value>) -> Result<HashMap<(String, String), String>, &'static str> {
    fn reason(v: &Value) -> Result<String, &'static str> {
        match v {
            Value::Null => Ok(String::new()),
            Value::String(s) => Ok(s.clone()),
            _ => Err("a reason in bib_accepted that is not text"),
        }
    }
    let mut out = HashMap::new();
    let table = match values.get("bib_accepted") {
        None | Some(Value::Null) => return Ok(out),
        Some(Value::Object(table)) => table,
        Some(_) => return Err("bib_accepted is not a table"),
    };
    for (key, v) in table {
        if let Value::Object(own) = v {
            for (issue, why) in own {
                out.insert((key.clone(), issue.clone()), reason(why)?);
            }
        } else {
            out.insert((key.clone(), String::new()), reason(v)?);
        }
    }
    Ok(out)
}

/// One bibliographic finding: `(key, english_issue, detail)`.
pub type ProblemRow = (String, &'static str, String);

/// Port of `octavo/bib.py::problems`. Returns `(unaccepted, accepted)` lists of
/// `(key, english_issue, detail)`.
pub fn problems(
    entries: &Entries,
    keys: &BTreeSet<String>,
    accepted: &HashMap<(String, String), String>,
    lang: &str,
) -> (Vec<ProblemRow>, Vec<ProblemRow>) {
    let mut bad: Vec<(String, &'static str, String)> = Vec::new();
    for k in keys {
        let Some(e) = entries.get(k).and_then(Value::as_object) else {
            continue;
        };
        if field_nonempty(e, "date").is_none()
            && field_nonempty(e, "year").is_none()
            && field_nonempty(e, "pubstate").is_none()
        {
            bad.push((k.clone(), "no year (shows as [n.d.])", String::new()));
        }
        let au = field_nonempty(e, "author")
            .or_else(|| field_nonempty(e, "editor"))
            .unwrap_or("");
        if au.is_empty() {
            bad.push((k.clone(), "no author", String::new()));
        } else {
            let first = AND_RE.split(au).next().unwrap_or("");
            if let Some((before_comma, _)) = first.split_once(',') {
                let low = py_strip(before_comma).to_lowercase();
                if CORP_WORDS.contains(&low.as_str()) {
                    bad.push((
                        k.clone(),
                        "organization name split into surname and given name",
                        first.to_string(),
                    ));
                }
            }
            for raw_name in AND_RE.split(au) {
                let name = py_strip(raw_name);
                if has_cjk(name) && !name.contains(',') && !name.starts_with('{') {
                    let parts: Vec<&str> = py_split_ws(name).collect();
                    if parts.len() == 2 {
                        bad.push((
                            k.clone(),
                            "Japanese name without a comma (the given name is read as the family name)",
                            format!("{name} -> {}, {}", parts[0], parts[1]),
                        ));
                        break;
                    }
                }
            }
        }
        let ty = field_nonempty(e, "type").unwrap_or("");
        if matches!(ty, "article" | "article-journal")
            && field_nonempty(e, "pages").is_none()
            && field_nonempty(e, "pubstate").is_none()
            && field_nonempty(e, "doi").is_none()
        {
            let journal = field_nonempty(e, "journaltitle")
                .or_else(|| field_nonempty(e, "journal"))
                .unwrap_or("");
            let detail: String = journal.chars().take(40).collect();
            bad.push((k.clone(), "no page range or DOI", detail));
        }
        if ty == "article"
            && field_nonempty(e, "journaltitle").is_none()
            && field_nonempty(e, "journal").is_none()
        {
            bad.push((k.clone(), "no journal title", String::new()));
        }
        if matches!(ty, "book" | "incollection" | "inbook")
            && field_nonempty(e, "publisher").is_none()
        {
            bad.push((k.clone(), "no publisher", String::new()));
        }
        if !KEY_VALID_RE.is_match(k) {
            bad.push((
                k.clone(),
                "key contains characters that break typesetting",
                String::new(),
            ));
        }
        let any_cjk = e.values().any(|v| v.as_str().is_some_and(has_cjk));
        if any_cjk && field_nonempty(e, "langid").is_none() {
            bad.push((
                k.clone(),
                "contains Japanese but has no langid",
                crate::cli_json::tr("set Language to ja in Zotero", lang).to_string(),
            ));
        }
    }

    let mut unaccepted = Vec::new();
    let mut ok = Vec::new();
    for item in bad {
        if accepted_reason(accepted, &item.0, item.1).is_some() {
            ok.push(item);
        } else {
            unaccepted.push(item);
        }
    }
    (unaccepted, ok)
}

/// Port of `octavo/bib.py::duplicates`.
pub fn duplicates(entries: &Entries) -> Vec<(String, String)> {
    let mut seen: HashMap<(Option<String>, String, String), String> = HashMap::new();
    let mut dups = Vec::new();
    for (k, v) in entries {
        let Some(e) = v.as_object() else {
            continue;
        };
        let title = field_nonempty(e, "title").unwrap_or("");
        let stripped = NON_WORD_RE.replace_all(title, "");
        let norm_title: String = stripped.chars().take(24).collect::<String>().to_lowercase();
        if norm_title.is_empty() {
            continue;
        }
        let first_surname = surnames(e).into_iter().next();
        let sig = (first_surname, year(e), norm_title);
        if let Some(prev) = seen.get(&sig) {
            dups.push((prev.clone(), k.clone()));
        } else {
            seen.insert(sig, k.clone());
        }
    }
    dups
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "octavo-bib-test-{}-{}-{n}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn duplicate_key_replaces_value_and_keeps_first_position() {
        let src = "\
@article{first, title={One}, year={2001}}
@book{second, title={Two}, year={2002}}
@misc{first, title={Updated}, year={2020}}
";
        let got = parse_str(src, "refs.bib");
        let keys: Vec<&String> = got.keys().collect();
        assert_eq!(keys, vec!["first", "second"]);
        assert_eq!(got["first"]["type"], json!("misc"));
        assert_eq!(got["first"]["_order"], json!(2));
        assert_eq!(got["first"]["title"], json!("Updated"));
        assert_eq!(got["second"]["_order"], json!(1));
    }

    #[test]
    fn skips_comment_preamble_string_without_advancing_order() {
        let src = "\
@string{JPE = {Journal of Political Economy}}
@preamble{\"hi\"}
@comment{ignore, foo={bar}}
@article{smith2020, author={Smith, Alice}, year=2020}
";
        let got = parse_str(src, "refs.bib");
        let keys: Vec<&String> = got.keys().collect();
        assert_eq!(keys, vec!["smith2020"]);
        assert_eq!(got["smith2020"]["_order"], json!(0));
        assert_eq!(got["smith2020"]["year"], json!("2020"));
    }

    #[test]
    fn utf8_code_point_slicing_and_unicode_whitespace() {
        // Unclosed braces ending with multibyte characters drop one code point (never one byte):
        // outer `_parse` drops `あ`, and inner `_fields` drops `尾` -> `"末"`.
        let got = parse_str("@article{k1, title={日本語\u{3000}タイトル}, note={末尾あ", "u.bib");
        assert_eq!(got["k1"]["title"], json!("日本語 タイトル"));
        assert_eq!(got["k1"]["note"], json!("末"));
        assert_eq!(_fields("note={末尾あ")["note"], json!("末尾"));

        // `year` slices by 12 code points, never bytes.
        let mut e = Entry::new();
        e.insert("pubstate".to_string(), json!("あいうえおかきくけこさしすせそ"));
        assert_eq!(year(&e), "あいうえおかきくけこさし");
    }

    #[test]
    fn invalid_utf8_bytes_are_replaced() {
        let dir = tmp_dir("invalid-utf8");
        let path = dir.join("bad.bib");
        let mut bytes = b"@article{k1, title={A".to_vec();
        bytes.extend_from_slice(&[0xff, 0xfe]);
        bytes.extend_from_slice(b"B}, year={2024}}\n");
        fs::write(&path, &bytes).unwrap();

        let got = parse(&path);
        assert_eq!(got["k1"]["title"], json!("A\u{FFFD}\u{FFFD}B"));
        assert_eq!(got["k1"]["_src"], json!("bad.bib"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quoted_fields_with_escaped_quotes_and_braces() {
        let src = r#"@article{q1, title="A \"quoted\" {Title}", author = "Jones, Bob"}"#;
        let got = parse_str(src, "q.bib");
        assert_eq!(got["q1"]["title"], json!(r#"A \"quoted\" {Title}"#));
        assert_eq!(possessive(got["q1"].as_object().unwrap(), "en"), "Jones'");
        assert_eq!(possessive(got["q1"].as_object().unwrap(), "ja"), "Jones");
    }

    #[test]
    fn parse_caches_and_returns_independent_copy() {
        let dir = tmp_dir("cache");
        let path = dir.join("a.bib");
        fs::write(&path, "@book{k1, title={One}, year={2001}}\n").unwrap();

        let mut first = parse(&path);
        first
            .get_mut("k1")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("title".to_string(), json!("mutated"));

        let second = parse(&path);
        assert_eq!(second["k1"]["title"], json!("One"));

        // Change content (different size -> different stamp) and verify re-parse.
        fs::write(&path, "@book{k2, title={Two updated}, year={2002}}\n").unwrap();
        let third = parse(&path);
        let keys: Vec<&String> = third.keys().collect();
        assert_eq!(keys, vec!["k2"]);
        assert_eq!(third["k2"]["title"], json!("Two updated"));

        // Non-existent file returns empty.
        assert!(parse(&dir.join("missing.bib")).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn author_and_possessive_rules() {
        let e = parse_str(
            "\
@book{corp, author={{World Bank}}, date={2023-05}}
@article{ja2, author={田中 太郎 and 佐藤 花子}}
@article{en3, editor={Smith, Alice and Lee, Bob and Chen, Mei}, year={2019}}
@misc{none, title={Anonymous}}
",
            "t.bib",
        );
        let corp = e["corp"].as_object().unwrap();
        assert_eq!(surnames(corp), vec!["World Bank"]);
        assert_eq!(year(corp), "2023");
        assert_eq!(possessive(corp, "en"), "World Bank's");

        let ja2 = e["ja2"].as_object().unwrap();
        assert_eq!(surnames(ja2), vec!["田中", "佐藤"]);
        assert_eq!(narrative_authors(ja2, "en"), "田中・佐藤");
        assert_eq!(possessive(ja2, "en"), "田中・佐藤");
        assert_eq!(year(ja2), "n.d.");

        let en3 = e["en3"].as_object().unwrap();
        assert_eq!(narrative_authors(en3, "en"), "Smith et al.");
        assert_eq!(narrative_authors(en3, "ja"), "Smithほか");
        assert_eq!(possessive(en3, "en"), "Smith et al.'s");
        assert_eq!(possessive(en3, "ja"), "Smithほか");

        let none = e["none"].as_object().unwrap();
        assert_eq!(narrative_authors(none, "en"), "?");
        assert_eq!(possessive(none, "en"), "?'s");
        assert_eq!(possessive(none, "ja"), "?");
    }

    #[test]
    fn problems_accepted_and_duplicates() {
        let e = parse_str(
            "\
@article{yamada2020, author={山田 太郎}, title={研究}, date={2020}, journaltitle={紀要}}
@article{dup1, author={Smith, Alice}, title={An Example: Study}, date={2003}, journaltitle={J}, pages={1--2}}
@article{dup2, author={Smith, Alice}, title={An Example — Study!}, date={2003}, journaltitle={J}, pages={1--2}}
",
            "t.bib",
        );
        let keys: BTreeSet<String> = e.keys().cloned().collect();
        let mut acc = HashMap::new();
        acc.insert(
            ("yamada2020".to_string(), "ページも DOI もない".to_string()),
            "紀要".to_string(),
        );
        let (bad, ok) = problems(&e, &keys, &acc, "en");
        assert_eq!(
            accepted_reason(&acc, "yamada2020", "no page range or DOI"),
            Some("紀要")
        );
        assert!(ok.iter().any(|(k, w, _)| k == "yamada2020" && *w == "no page range or DOI"));
        assert!(!bad.iter().any(|(k, w, _)| k == "yamada2020" && *w == "no page range or DOI"));
        assert!(bad.iter().any(|(k, w, d)| {
            k == "yamada2020"
                && *w == "Japanese name without a comma (the given name is read as the family name)"
                && d == "山田 太郎 -> 山田, 太郎"
        }));
        assert_eq!(duplicates(&e), vec![("dup1".to_string(), "dup2".to_string())]);
    }

    #[test]
    fn recorded_bib_cases() {
        let Ok(dir) = std::env::var("OCTAVO_BIB_CASES") else {
            eprintln!("bib cases: no OCTAVO_BIB_CASES, not checked");
            return;
        };
        if dir.is_empty() {
            eprintln!("bib cases: empty OCTAVO_BIB_CASES, not checked");
            return;
        }

        let mut dirs: Vec<_> = fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("cannot read OCTAVO_BIB_CASES={dir}: {e}"))
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .collect();
        dirs.sort_by_key(|e| e.file_name());

        let mut folders = 0usize;
        let mut entries_total = 0usize;
        let mut entries_equal = 0usize;
        let mut wrong: Vec<String> = Vec::new();

        for d in dirs {
            let case_dir = d.path();
            let bib_path = case_dir.join("refs.bib");
            let exp_path = case_dir.join("expected.json");
            if !bib_path.is_file() || !exp_path.is_file() {
                continue;
            }
            folders += 1;
            let case_id = d.file_name().to_string_lossy().into_owned();
            let raw = fs::read_to_string(&exp_path)
                .unwrap_or_else(|e| panic!("read {}: {e}", exp_path.display()));
            let expected: Value = serde_json::from_str(&raw)
                .unwrap_or_else(|e| panic!("parse {}: {e}", exp_path.display()));
            let exp_map = expected
                .as_object()
                .unwrap_or_else(|| panic!("{case_id}: expected.json is not an object"));

            let parsed = parse(&bib_path);
            let mut got_map = Map::new();
            for (k, v) in &parsed {
                let entry = v.as_object().expect("entry is an object");
                got_map.insert(
                    k.clone(),
                    json!({
                        "entry": Value::Object(entry.clone()),
                        "possessive": {
                            "en": possessive(entry, "en"),
                            "ja": possessive(entry, "ja"),
                        },
                        "year": year(entry),
                    }),
                );
            }

            let exp_keys: Vec<&String> = exp_map.keys().collect();
            let got_keys: Vec<&String> = got_map.keys().collect();
            if exp_keys != got_keys {
                wrong.push(format!(
                    "{case_id}: key order/set differs (python={} keys, rust={} keys)",
                    exp_keys.len(),
                    got_keys.len()
                ));
            }

            for (k, exp_rec) in exp_map {
                entries_total += 1;
                match got_map.get(k) {
                    None => {
                        wrong.push(format!("{case_id} [{k}]: missing in rust"));
                    }
                    Some(got_rec) => {
                        let exp_fields: Vec<&String> =
                            exp_rec["entry"].as_object().unwrap().keys().collect();
                        let got_fields: Vec<&String> =
                            got_rec["entry"].as_object().unwrap().keys().collect();
                        if got_rec != exp_rec {
                            wrong.push(format!(
                                "{case_id} [{k}]: value differs\n  python: {exp_rec}\n  rust:   {got_rec}"
                            ));
                        } else if exp_fields != got_fields {
                            wrong.push(format!(
                                "{case_id} [{k}]: field order differs\n  python: {exp_fields:?}\n  rust:   {got_fields:?}"
                            ));
                        } else {
                            entries_equal += 1;
                        }
                    }
                }
            }
        }

        eprintln!(
            "bib cases: {folders} folders, {entries_equal}/{entries_total} entries equal"
        );
        assert!(
            wrong.is_empty(),
            "{} mismatches across {folders} folders ({entries_equal}/{entries_total} equal):\n{}",
            wrong.len(),
            wrong.iter().take(5).cloned().collect::<Vec<_>>().join("\n\n")
        );
    }

    fn parse_accepted(v: Option<&Value>) -> HashMap<(String, String), String> {
        let mut out = HashMap::new();
        let Some(obj) = v.and_then(Value::as_object) else {
            return out;
        };
        for (k, val) in obj {
            if let Some(inner) = val.as_object() {
                for (issue, why) in inner {
                    out.insert(
                        (k.clone(), issue.clone()),
                        why.as_str().unwrap_or("").to_string(),
                    );
                }
            } else if let Some(inner) = k.strip_prefix("('").and_then(|s| s.strip_suffix("')"))
                && let Some((a, b)) = inner.split_once("', '")
            {
                out.insert(
                    (a.to_string(), b.to_string()),
                    val.as_str().unwrap_or("").to_string(),
                );
            } else {
                out.insert(
                    (k.clone(), String::new()),
                    val.as_str().unwrap_or("").to_string(),
                );
            }
        }
        out
    }

    #[test]
    fn year_as_python() {
        use crate::prepare::cases::check;
        check("bib.year", |r| {
            json!(year(r["args"]["entry"].as_object().unwrap()))
        });
    }

    #[test]
    fn surnames_as_python() {
        use crate::prepare::cases::check;
        check("bib.surnames", |r| {
            json!(surnames(r["args"]["entry"].as_object().unwrap()))
        });
    }

    #[test]
    fn possessive_as_python() {
        use crate::prepare::cases::check;
        check("bib.possessive", |r| {
            let entry = r["args"]["entry"].as_object().unwrap();
            let lang = r["args"]
                .get("lang")
                .and_then(|v| v.as_str())
                .unwrap_or("en");
            json!(possessive(entry, lang))
        });
    }

    #[test]
    fn duplicates_as_python() {
        use crate::prepare::cases::check;
        check("bib.duplicates", |r| {
            json!(duplicates(r["args"]["entries"].as_object().unwrap()))
        });
    }

    #[test]
    fn problems_as_python() {
        use crate::prepare::cases::check;
        check("bib.problems", |r| {
            let args = &r["args"];
            let entries = args["entries"].as_object().unwrap();
            let keys: BTreeSet<String> = args["keys"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            let accepted = parse_accepted(args.get("accepted"));
            let (bad, ok) = problems(entries, &keys, &accepted, "en");
            json!([bad, ok])
        });
    }

    #[test]
    fn parse_multiline_entries_and_fields() {
        let src = "\
@article{smith2003,
  author = {Smith, Alice and Taylor, Bob},
  title = {An Example Article},
  journaltitle = {JPART},
  date = {2003},
  pages = {441--468},
  langid = {english},
}

@book{exampleorg2011,
  author = {{Example Organization}},
  title = {Report},
  publisher = {Example Organization},
  date = {2011},
  file = {/home/x/zotero/storage/ABC/report.pdf},
  abstract = {長い要約が入っている},
}

@article{yamada2020,
  author = {山田 太郎 and 田中 花子},
  title = {日本語の論文},
  journaltitle = {見本学会誌},
  date = {2020},
  langid = {japanese},
}

@article{noyear,
  author = {Someone, A.},
  title = {No Year},
  journaltitle = {J},
}
";
        let got = parse_str(src, "lit.bib");
        assert_eq!(got.len(), 4);
        assert_eq!(got["smith2003"]["type"], json!("article"));
        assert_eq!(got["smith2003"]["pages"], json!("441--468"));
    }

    #[test]
    fn accepted_reason_as_python() {
        use crate::prepare::cases::{check, s};
        check("bib.accepted_reason", |r| {
            let accepted = parse_accepted(r["args"].get("accepted"));
            json!(accepted_reason(&accepted, s(r, "key"), s(r, "issue")))
        });
    }
}
