//! `octavo/md.py`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value, json};

use super::Msg;

static FRONT_MATTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---\s*\n(.*?)\n---\s*\n").unwrap());
static FM_LIST_ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*-\s+").unwrap());
static FM_KV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([\w-]+)\s*:\s*(.*)$").unwrap());
static NOCITE_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^nocite\s*:").unwrap());
static NOCITE_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@[\w*][\w:.#$%&+?<>~/-]*").unwrap());

static H1_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#[ \t]+\S").unwrap());
static SUB_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#{2,3}[ \t]+\S").unwrap());
static H13_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#{1,3}[ \t]+\S").unwrap());

static HEADING_1_3: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#{1,3} ").unwrap());
static ABSTRACT_WORDCOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?sm)^#{1,3} (?:Abstract|要旨|概要|アブストラクト)\s*\n+(.+?)\n\s*\*(?:Word count|字数|文字数):.*?\*\s*\n",
    )
    .unwrap()
});
static ABSTRACT_PLAIN: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(
        r"(?sm)^#{1,3} (?:Abstract|要旨|概要|アブストラクト)[ \t]*\n(.*?)(?=^---|^#{1,3} |\z)",
    )
    .unwrap()
});

static REFERENCES_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(#{1,3}) (?:References|Bibliography|Works Cited|参考文献|引用文献|文献)\s*$")
        .unwrap()
});
// In `md.py`, the module-level `ANY_HEADING` is redefined to this pattern at load time.
static ANY_HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<hash>#{1,6})[ 　]+(?P<title>.*?)[ 　]*(?:\{(?P<attr>[^}]*)\})?[ 　]*$")
        .unwrap()
});
pub(crate) static FENCE_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(```|~~~)").unwrap());
static SETEXT_UNDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:-+|=+)\s*$").unwrap());
static ATX_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#{1,6}[ \t]").unwrap());

static SESSION_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.session(?:\s[^}]*)?)\}\s*$").unwrap()
});
pub(crate) static SESSION_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*\\session\{(?P<title>[^}]*)\}\s*(?:\{(?P<attr>[^}]*)\})?\s*$").unwrap()
});
static SESSION_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)#([\w.:-]+)").unwrap());
pub(crate) static DIV_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(:{3,})\s*(?:\{([^}]*)\}|([A-Za-z][\w.-]*))\s*$").unwrap());
pub(crate) static DIV_CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^:{3,}\s*$").unwrap());

pub(crate) static NEWPAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\\(?:newpage|clearpage)\s*$").unwrap());

static SLIDE_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.slide(?:\s[^}]*)?)\}\s*$").unwrap()
});
static NO_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\.no-title(?:\s|$)").unwrap());
static SAME_SLIDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\.same-slide(?:\s|$)").unwrap());
pub(crate) static NEWSLIDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\\newslide(?:\{(?P<title>[^}]*)\})?\s*$").unwrap());
static DEEPER_HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,6})([ 　].*)$").unwrap());

pub(crate) static ONLY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:only-(.+)|(.+)-only)$").unwrap());
pub(crate) static NOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:no|not)-(.+)$").unwrap());
pub(crate) static SPAN: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?<![!\]\\])\[((?:[^\[\]\n]|\[[^\[\]\n]*\])*)\]\{([^{}\n]*)\}").unwrap()
});
static SPAN_PLAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[((?:[^\[\]\n]|\[[^\[\]\n]*\])*)\]\{([^{}\n]*)\}").unwrap()
});
static CLASS_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\.([\w-]+)").unwrap());
static FOOTNOTE_DEF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[\^[^\]]+\]:").unwrap());

const UNTITLED_SLIDE: &str = "```{=typst}\n#octavo-untitled-slide()\n```";
const NOT_CONDITIONS: &[&str] = &["no-title", "no-lint"];

static TIDY_HR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*---\s*$").unwrap());
static TIDY_NOTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mi)^\*\((?:In the )?(?:LaTeX|Typst|Word|Beamer).*?\)\*\s*$").unwrap()
});
static MULTI_NL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());

static IMAGE_LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(!\[(?:[^\[\]]|\[[^\[\]]*\])*\]\()\s*(<[^>]*>|[^)\s]+)((?:\s+"[^"]*")?\s*\))"#)
        .unwrap()
});
static SCHEME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+.-]*://").unwrap());
static WINDRIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z]:[\\/]").unwrap());

static POSCITE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\poscite\{([\w:.#$%&+?<>~/-]+)\}").unwrap());
static CITE_KEY_PLAIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@([\w][\w:.#$%&+?<>~/-]*)").unwrap());
static BRACED_KEY_PLAIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@\{([^}\n]+)\}").unwrap());
static WORD_CHAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\w\z").unwrap());
static WS_CHAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s\z").unwrap());
static CITE_FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?sm)^```.*?^```").unwrap());

static MACRO_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\\(?:newcommand|renewcommand|providecommand|DeclareMathOperator\*?)(?:$|[^A-Za-z].*$)",
    )
    .unwrap()
});
static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());

// Default cross-reference prefixes (`crossref.kinds_of()`).
const DEFAULT_KINDS: &[&str] = &[
    "fig",
    "tbl",
    "eq",
    "sec",
    "case",
    "question",
    "theorem",
    "lemma",
    "proposition",
    "corollary",
    "definition",
    "example",
];

// ---------------------------------------------------------------- front matter

/// Parse leading YAML front matter without allocating a copy of the body.
pub fn parse_front_matter(md: &str) -> Map<String, Value> {
    if !md.starts_with("---") {
        return Map::new();
    }
    let Some(m) = FRONT_MATTER.captures(md) else {
        return Map::new();
    };
    parse_front_matter_body(&m[1])
}

/// Extract leading YAML front matter as a map and the remaining body.
pub fn split_front_matter(md: &str) -> (Map<String, Value>, String) {
    if !md.starts_with("---") {
        return (Map::new(), md.to_string());
    }
    let Some(m) = FRONT_MATTER.captures(md) else {
        return (Map::new(), md.to_string());
    };
    let meta = parse_front_matter_body(&m[1]);
    let end = m.get(0).unwrap().end();
    (meta, md[end..].to_string())
}

fn parse_front_matter_body(block: &str) -> Map<String, Value> {
    let mut meta: Map<String, Value> = Map::new();
    let mut key: Option<String> = None;
    for raw in block.split('\n') {
        if raw.trim().is_empty() || raw.trim_start().starts_with('#') {
            continue;
        }
        if FM_LIST_ITEM.is_match(raw)
            && let Some(ref k) = key
        {
            let entry = meta.entry(k.clone()).or_insert_with(|| Value::Array(Vec::new()));
            if !entry.is_array() {
                *entry = Value::Array(Vec::new());
            }
            let item = unquote(FM_LIST_ITEM.replace(raw, "").as_ref());
            if let Value::Array(arr) = entry {
                arr.push(Value::String(item));
            }
            continue;
        }
        let Some(km) = FM_KV.captures(raw) else {
            continue;
        };
        let k = km[1].to_string();
        let val = km[2].trim();
        key = Some(k.clone());
        if val.is_empty() {
            meta.insert(k, Value::Array(Vec::new()));
        } else if val.starts_with('[') && val.ends_with(']') {
            let items: Vec<Value> = val[1..val.len() - 1]
                .split(',')
                .filter(|x| !x.trim().is_empty())
                .map(|x| Value::String(unquote(x)))
                .collect();
            meta.insert(k, Value::Array(items));
        } else {
            meta.insert(k, Value::String(unquote(val)));
        }
    }
    meta.into_iter()
        .filter(|(_, v)| !matches!(v, Value::Array(a) if a.is_empty()))
        .collect()
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

/// Turn a leading `nocite:` front-matter field into a standalone YAML block for pandoc.
pub fn nocite_block(md: &str) -> String {
    let Some(m) = FRONT_MATTER.captures(md) else {
        return String::new();
    };
    let lines: Vec<&str> = m[1].split('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        if NOCITE_LINE.is_match(line) {
            let mut text = line.split_once(':').unwrap().1.to_string();
            for &more in &lines[i + 1..] {
                if !more.trim().is_empty() && !more.chars().next().is_some_and(char::is_whitespace) {
                    break;
                }
                text.push(' ');
                text.push_str(more);
            }
            let keys: Vec<&str> = NOCITE_KEY
                .find_iter(&text)
                .map(|m| m.as_str().trim_end_matches(['.', ',', ';', ':']))
                .collect();
            if keys.is_empty() {
                return String::new();
            }
            return format!("\n\n---\nnocite: \"{}\"\n---\n", keys.join(", "));
        }
    }
    String::new()
}

/// Format metadata as a YAML block for pandoc.
pub fn to_yaml_block(meta: &Map<String, Value>) -> String {
    if meta.is_empty() {
        return String::new();
    }
    let mut lines = vec!["---".to_string()];
    for (k, v) in meta {
        match v {
            Value::Array(arr) => {
                lines.push(format!("{k}:"));
                for x in arr {
                    lines.push(format!("  - {}", yq(x)));
                }
            }
            Value::Bool(b) => {
                lines.push(format!("{k}: {}", if *b { "true" } else { "false" }));
            }
            other => {
                lines.push(format!("{k}: {}", yq(other)));
            }
        }
    }
    lines.push("---".to_string());
    lines.push(String::new());
    lines.join("\n")
}

pub(crate) fn yq(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Null => "None".to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    };
    if let Some(first) = s.chars().next()
        && ("[{&*!|>%@`\"'#-".contains(first) || s.contains(':') || s.contains('\n'))
    {
        return format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    }
    s
}

// ---------------------------------------------------------------- body splitting

/// Drop title, author, and draft notes before the first body heading.
pub fn strip_title_block(md: &str) -> String {
    let h1: Vec<_> = H1_LINE.find_iter(md).collect();
    let sub = SUB_LINE.find(md);
    if h1.len() == 1
        && let Some(s) = sub
        && h1[0].start() < s.start()
    {
        return md[s.start()..].to_string();
    }
    match H13_LINE.find(md) {
        Some(m) => md[m.start()..].to_string(),
        None => md.to_string(),
    }
}

/// Separate the Abstract / 要旨 section from the body.
pub fn split_abstract(md: &str) -> (String, String) {
    let found = ABSTRACT_WORDCOUNT
        .captures(md)
        .filter(|c| !HEADING_1_3.is_match(&c[1]))
        .map(|c| {
            let full = c.get(0).unwrap();
            (full.start(), full.end(), c[1].trim().to_string())
        })
        .or_else(|| {
            ABSTRACT_PLAIN
                .captures(md)
                .expect("abstract regex")
                .map(|c| {
                    let full = c.get(0).unwrap();
                    (full.start(), full.end(), c[1].trim().to_string())
                })
        });
    let Some((start, end, abs)) = found else {
        return (String::new(), md.to_string());
    };
    (abs, format!("{}{}", &md[..start], &md[end..]))
}

fn placeholder_only(lines: &[&str]) -> bool {
    let joined = lines.join("\n");
    let text = COMMENT.replace_all(&joined, "");
    let rest: Vec<&str> = text
        .split('\n')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    rest.is_empty()
        || (rest.len() == 1
            && rest[0].starts_with(['(', '（'])
            && rest[0].ends_with([')', '）']))
}

/// Drop placeholder References sections while preserving reading lists and line counts.
pub fn drop_references(md: &str) -> String {
    let mut lines: Vec<&str> = md.split('\n').collect();
    let mut heads: Vec<(usize, usize, bool)> = Vec::new();
    let mut has_ref = false;
    let mut fence = false;
    for (i, &ln) in lines.iter().enumerate() {
        if fence_mark(ln).is_some() {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        if ln.starts_with('#')
            && let Some(m) = ANY_HEADING.captures(ln)
        {
            let is_ref = REFERENCES_LINE.is_match(ln);
            if is_ref {
                has_ref = true;
            }
            heads.push((i, m[1].len(), is_ref));
        }
    }
    if !has_ref {
        return md.to_string();
    }
    let top = heads
        .iter()
        .filter(|&&(_, _, is_ref)| !is_ref)
        .map(|&(_, lvl, _)| lvl)
        .min()
        .unwrap_or(1);
    let mut changed = false;
    for (k, &(i, lvl, is_ref)) in heads.iter().enumerate() {
        if !is_ref {
            continue;
        }
        let end = heads[k + 1..]
            .iter()
            .find(|&&(_, l2, _)| l2 <= lvl)
            .map(|&(j, _, _)| j);
        let Some(end) = end else {
            if lvl <= top + 1 {
                return if i > 0 {
                    format!("{}\n", lines[..i].join("\n"))
                } else {
                    String::new()
                };
            }
            continue;
        };
        if placeholder_only(&lines[i + 1..end]) {
            changed = true;
            for slot in &mut lines[i..end] {
                *slot = "";
            }
        }
    }
    if !changed {
        return md.to_string();
    }
    lines.join("\n")
}

// ---------------------------------------------------------------- sessions

fn attr_value(attr: &str, key: &str) -> Option<String> {
    let pat = format!(
        r#"(?:^|\s){}=(?:"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+))"#,
        regex::escape(key)
    );
    let re = super::regex_for(&pat);
    let m = re.captures(attr)?;
    let v = m
        .get(1)
        .or_else(|| m.get(2))
        .or_else(|| m.get(3))
        .unwrap()
        .as_str();
    Some(v.replace("\\\"", "\""))
}

fn session_attrs(attr: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(m) = SESSION_ID.captures(attr) {
        out.insert("id".to_string(), m[1].to_string());
    }
    for k in ["title", "subtitle", "date", "author", "institute"] {
        if let Some(v) = attr_value(attr, k) {
            out.insert(k.to_string(), v);
        }
    }
    out
}

fn fence_mark(line: &str) -> Option<&'static str> {
    let t = line.trim_start();
    if t.starts_with("```") {
        Some("```")
    } else if t.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

fn marker_lines(lines: &[&str]) -> Vec<(usize, Option<usize>, BTreeMap<String, String>)> {
    let mut out = Vec::new();
    let mut fence: Option<&str> = None;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(mark) = fence_mark(line) {
            fence = match fence {
                Some(open) if open == mark => None,
                Some(open) => Some(open),
                None => Some(mark),
            };
            i += 1;
            continue;
        }
        if fence.is_none() {
            if line.contains("\\session{")
                && let Some(one) = SESSION_LINE.captures(line)
            {
                let mut a = session_attrs(one.name("attr").map_or("", |m| m.as_str()));
                let title = one.name("title").unwrap().as_str().trim();
                if !title.is_empty() {
                    a.insert("title".to_string(), title.to_string());
                }
                out.push((i, None, a));
                i += 1;
                continue;
            }
            if line.starts_with(":::")
                && let Some(m) = SESSION_OPEN.captures(line)
            {
                let mut depth = 1usize;
                let mut close = None;
                for (j, &ln) in lines.iter().enumerate().skip(i + 1) {
                    if ln.starts_with(":::") {
                        if DIV_CLOSE.is_match(ln) {
                            depth -= 1;
                            if depth == 0 {
                                close = Some(j);
                                break;
                            }
                        } else if DIV_OPEN.is_match(ln) {
                            depth += 1;
                        }
                    }
                }
                out.push((i, close, session_attrs(m.name("attr").unwrap().as_str())));
            }
        }
        i += 1;
    }
    out
}

static SECTION_HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^#[ 　]+(?P<title>.*?)[ 　]*(?:\{(?P<attr>[^}]*)\})?[ 　]*$").unwrap()
});
static FIRST_HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^#{1,6}[ 　]+(.*?)[ 　]*(?:\{[^}]*\})?[ 　]*$").unwrap());
static LEADING_HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A#{1,6}[ 　]+.*\n?").unwrap());
static HEADING_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#([\w.:-]+)").unwrap());
static UNNUMBERED_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)(?:\.unnumbered|-)(?:\s|$)").unwrap());

/// One session: its key, title, text and the marker's attributes (None when `#` headings
/// make the sessions).
pub type Section = (String, Option<String>, String, Option<BTreeMap<String, String>>);
type Collecting<'a> = (String, Option<String>, Vec<&'a str>, Option<BTreeMap<String, String>>);

fn toggle_fence<'a>(fence: Option<&'a str>, mark: &'a str) -> Option<&'a str> {
    match fence {
        Some(open) if open == mark => None,
        Some(open) => Some(open),
        None => Some(mark),
    }
}

/// `md._sections`: (before the first marker, the sessions, the marker lines in
/// `drop_references(body)`).
pub fn sections(body: &str) -> (String, Vec<Section>, Vec<usize>) {
    let kept = drop_references(body);
    let lines: Vec<&str> = kept.split('\n').collect();
    let markers = marker_lines(&lines);
    let mut head: Vec<&str> = Vec::new();
    let mut parts: Vec<Collecting> = Vec::new();
    let mut at = Vec::new();
    if !markers.is_empty() {
        let skip: HashSet<usize> = markers.iter().filter_map(|m| m.1).collect();
        for (i, line) in lines.iter().enumerate() {
            if let Some((_, _, a)) = markers.iter().find(|m| m.0 == i) {
                let key = a.get("id").cloned().unwrap_or_else(|| format!("{:02}", parts.len() + 1));
                parts.push((key, a.get("title").cloned(), Vec::new(), Some(a.clone())));
                at.push(i);
            } else if skip.contains(&i) {
                continue;
            } else if let Some(p) = parts.last_mut() {
                p.2.push(line);
            } else {
                head.push(line);
            }
        }
        let out = parts
            .into_iter()
            .map(|(key, title, text, a)| {
                let text = text.join("\n");
                let title = title.or_else(|| {
                    Some(FIRST_HEADING.captures(&text).map_or(key.clone(), |h| h[1].to_string()))
                });
                (key, title, text, a)
            })
            .collect();
        return (head.join("\n"), out, at);
    }
    let mut fence: Option<&str> = None;
    for (i, line) in lines.iter().enumerate() {
        let f = fence_mark(line);
        if let Some(mark) = f {
            fence = toggle_fence(fence, mark);
        }
        let m = if fence.is_some() || f.is_some() || !line.starts_with('#') {
            None
        } else {
            SECTION_HEADING.captures(line)
        };
        if let Some(m) = m {
            let attr = m.name("attr").map_or("", |a| a.as_str());
            let key = HEADING_ID
                .captures(attr)
                .map(|c| c[1].to_string())
                .unwrap_or_else(|| format!("{:02}", parts.len() + 1));
            // a slide title of its own ({slide-title="…"}) is the session's title
            let title = super::crossref::attr_value(attr, "slide-title")
                .unwrap_or_else(|| m["title"].to_string());
            parts.push((key, Some(title), Vec::new(), None));
            at.push(i);
        } else if let Some(p) = parts.last_mut() {
            p.2.push(line);
        } else {
            head.push(line);
        }
    }
    let out = parts.into_iter().map(|(k, t, b, a)| (k, t, b.join("\n"), a)).collect();
    (head.join("\n"), out, at)
}

/// `md.section_spans`: `(key, title, start_line, end_line)` — 1-based line numbers in the original
/// manuscript, shifted by front matter and excluding a trailing References section.
pub fn section_spans(md: &str) -> Vec<(String, String, usize, usize)> {
    let (_, body) = split_front_matter(md);
    let offset = md[..md.len() - body.len()].matches('\n').count();
    let (_, parts, at) = sections(&body);
    let kept_str = drop_references(&body);
    let mut kept: Vec<&str> = kept_str.split('\n').collect();
    if kept.len() > 1 && kept.last() == Some(&"") {
        kept.pop();
    }
    let last = kept.len() - 1;
    let mut out = Vec::with_capacity(parts.len());
    for (i, (key, title, _, _)) in parts.into_iter().enumerate() {
        let end = if i + 1 < at.len() { at[i + 1] - 1 } else { last };
        out.push((key, title.unwrap_or_default(), offset + at[i] + 1, offset + end + 1));
    }
    out
}

/// `md.section_part`: one session's manuscript (its title block first), None if no such session.
pub fn section_part(md: &str, key: &str) -> Option<String> {
    let (mut meta, body) = split_front_matter(md);
    let (_, parts, _) = sections(&body);
    let (_, title, text, a) = parts.into_iter().find(|p| p.0 == key)?;
    let marked = a.is_some();
    let a = a.unwrap_or_default();
    let whole = meta.get("title").cloned();
    meta.insert("title".into(), title.map_or(Value::Null, Value::String));
    meta.shift_remove("subtitle");
    if let Some(sub) = a.get("subtitle").filter(|s| !s.is_empty()) {
        meta.insert("subtitle".into(), Value::String(sub.clone()));
    } else if let Some(w) = whole.filter(super::preprocess::py_truthy) {
        meta.insert("subtitle".into(), w);
    }
    for f in ["date", "author", "institute"] {
        if let Some(v) = a.get(f).filter(|s| !s.is_empty()) {
            meta.insert(f.into(), Value::String(v.clone()));
        }
    }
    let mut text = text.trim_start_matches('\n').to_string();
    if marked && a.get("title").is_none_or(|t| t.is_empty()) {
        // the heading taken as the title, at the session's head, is dropped
        text = LEADING_HEADING.replacen(&text, 1, "").into_owned();
    }
    Some(to_yaml_block(&meta) + text.trim_start_matches('\n'))
}

/// `md.session_start_sections`: (numbered `#` sections before the session, whether the session's
/// deck has a `#` of its own).
pub fn session_start_sections(md: &str, key: &str) -> (usize, bool) {
    let body = match front_matter_end(md) {
        Some(end) => &md[end..],
        None => md,
    };
    let (_, parts, at) = sections(body);
    let Some(idx) = parts.iter().position(|p| p.0 == key) else { return (0, false) };
    let Some(a) = &parts[idx].3 else { return (idx + 1, false) };
    let kept = drop_references(body);
    let lines: Vec<&str> = kept.split('\n').collect();
    let numbered = |m: &regex::Captures<'_>| !UNNUMBERED_ATTR.is_match(m.name("attr").map_or("", |a| a.as_str()));
    let mut fence: Option<&str> = None;
    let mut before = 0;
    for line in &lines[..at[idx]] {
        if let Some(mark) = fence_mark(line) {
            fence = toggle_fence(fence, mark);
            continue;
        }
        if fence.is_none()
            && line.starts_with('#')
            && SECTION_HEADING.captures(line).is_some_and(|m| numbered(&m))
        {
            before += 1;
        }
    }
    // a session whose `#` heading became its title: that `#` is this session's section
    let first = parts[idx].2.split('\n').find(|l| !py_strip(l).is_empty()).unwrap_or("");
    if a.get("title").is_none_or(|t| t.is_empty())
        && SECTION_HEADING.captures(first).is_some_and(|m| numbered(&m))
    {
        before += 1;
    }
    let trimmed = parts[idx].2.trim_start_matches('\n');
    let ptext = if a.get("title").is_none_or(|t| t.is_empty()) {
        LEADING_HEADING.replacen(trimmed, 1, "")
    } else {
        std::borrow::Cow::Borrowed(trimmed)
    };
    let ptext = ptext.trim_start_matches('\n');
    let own = ptext
        .split('\n')
        .any(|l| l.starts_with('#') && SECTION_HEADING.is_match(l));
    (before, own)
}

/// Whether the document contains any session markers outside code fences.
pub fn has_session_markers(md: &str) -> bool {
    if !md.contains("\\session{") && !md.contains(".session") {
        return false;
    }
    let mut fence: Option<&str> = None;
    for line in md.split('\n') {
        if let Some(mark) = fence_mark(line) {
            fence = toggle_fence(fence, mark);
            continue;
        }
        if fence.is_none() {
            if line.contains("\\session{") && SESSION_LINE.is_match(line) {
                return true;
            }
            if line.starts_with(":::") && SESSION_OPEN.is_match(line) {
                return true;
            }
        }
    }
    false
}

/// Exact equivalent of `has_session_markers(&values::mask_code(text).0)` without masking inline
/// code on the whole file.
pub(crate) fn has_session_markers_raw(text: &str) -> bool {
    if !text.contains("\\session{") && !text.contains(".session") {
        return false;
    }
    let masked = super::values::mask_fences_only(text);
    let mut fence: Option<&str> = None;
    for line in masked.split('\n') {
        if let Some(mark) = fence_mark(line) {
            fence = toggle_fence(fence, mark);
            continue;
        }
        if fence.is_none() {
            if line.contains("\\session{") && SESSION_LINE.is_match(line) {
                if !line.contains('`') {
                    return true;
                }
                let (m, _) = super::values::mask_code_refs(line);
                if SESSION_LINE.is_match(&m) {
                    return true;
                }
            }
            if line.starts_with(":::") && line.contains(".session") && SESSION_OPEN.is_match(line) {
                if !line.contains('`') {
                    return true;
                }
                let (m, _) = super::values::mask_code_refs(line);
                if SESSION_OPEN.is_match(&m) {
                    return true;
                }
            }
        }
    }
    false
}

/// Replace session marker divs / `\session{...}` lines with `fmt(attrs)`.
pub fn replace_session_markers(
    md: &str,
    mut fmt: impl FnMut(&BTreeMap<String, String>) -> String,
) -> String {
    let lines: Vec<&str> = md.split('\n').collect();
    let marks = marker_lines(&lines);
    if marks.is_empty() {
        return md.to_string();
    }
    let opens: HashMap<usize, BTreeMap<String, String>> =
        marks.iter().map(|(o, _, a)| (*o, a.clone())).collect();
    let closes: HashSet<usize> = marks.iter().filter_map(|(_, c, _)| *c).collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut n = 0usize;
    for (i, &line) in lines.iter().enumerate() {
        if let Some(attrs) = opens.get(&i) {
            n += 1;
            let mut a = attrs.clone();
            a.entry("id".to_string())
                .or_insert_with(|| format!("{n:02}"));
            out.push(fmt(&a));
        } else if !closes.contains(&i) {
            out.push(line.to_string());
        }
    }
    out.join("\n")
}

// ---------------------------------------------------------------- slides

fn is_py_ws(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\x1c'..='\x1f')
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_ws)
}

fn py_lstrip(s: &str) -> &str {
    s.trim_start_matches(is_py_ws)
}

fn py_split_ws(s: &str) -> Vec<&str> {
    s.split(is_py_ws).filter(|t| !t.is_empty()).collect()
}

fn heading_levels(md: &str) -> BTreeSet<usize> {
    let mut levels = BTreeSet::new();
    let mut fence: Option<&str> = None;
    for line in md.split('\n') {
        if let Some(mark) = fence_mark(line) {
            fence = toggle_fence(fence, mark);
            continue;
        }
        if fence.is_none()
            && line.starts_with('#')
            && let Some(h) = ANY_HEADING.captures(line)
        {
            levels.insert(h.name("hash").unwrap().as_str().len());
        }
    }
    levels
}

/// Slide heading depth for a standalone deck: second shallowest if adjacent, else shallowest.
pub fn deck_slide_level(md: &str) -> usize {
    let levels = heading_levels(md);
    let top = levels.iter().next().copied().unwrap_or(1);
    if levels.contains(&(top + 1)) || levels.is_empty() {
        top + 1
    } else {
        top
    }
}

/// Promote headings deeper than `level` up to `level` outside code fences.
pub fn deeper_headings_to_slides(md: &str, level: usize) -> String {
    let mut out = String::with_capacity(md.len());
    let mut fence: Option<&str> = None;
    let mut first = true;
    for line in md.split('\n') {
        if !first {
            out.push('\n');
        }
        first = false;
        let fm = fence_mark(line);
        if let Some(mark) = fm {
            fence = toggle_fence(fence, mark);
        }
        if fence.is_none()
            && fm.is_none()
            && line.starts_with('#')
            && let Some(m) = DEEPER_HEADING.captures(line)
            && m[1].len() > level
        {
            for _ in 0..level {
                out.push('#');
            }
            out.push_str(&m[2]);
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Slide heading depth for a whole lecture note (ignoring the outermost session heading level).
pub fn lecture_slide_level(md: &str) -> usize {
    let levels = heading_levels(md);
    let Some(&min_lvl) = levels.iter().next() else {
        return 2;
    };
    let Some(&top) = levels.iter().nth(1) else {
        return min_lvl;
    };
    if levels.contains(&(top + 1)) {
        top + 1
    } else {
        top
    }
}

/// Put under a section with nothing in it, unseen (Typst decks only; `promote_sections_with_content` reads it).
pub const EMPTY_SECTION: &str = "#metadata(none) <octavo-empty-section>";

static COMMENT_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*<!--(?:[^-]|-[^-]|--[^>])*-->\s*$").unwrap());

/// `md.mark_empty_sections`: a heading above the slide level with neither text nor headings under it gets the
/// mark, and so a slide with its title alone. Called before the divs are dropped: a section whose content is
/// `.pdf-only` was left out on purpose.
pub fn mark_empty_sections(md: &str, depth: usize) -> String {
    let lines: Vec<&str> = md.split('\n').collect();
    let level = |l: &str| {
        l.starts_with('#')
            .then(|| ANY_HEADING.captures(l).map(|h| h.name("hash").unwrap().as_str().len()))
            .flatten()
    };
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    let mut fence: Option<&str> = None;
    for (i, &line) in lines.iter().enumerate() {
        out.push(line);
        if let Some(mark) = fence_mark(line) {
            fence = toggle_fence(fence, mark);
            continue;
        }
        let Some(own) = level(line).filter(|&l| fence.is_none() && l < depth) else {
            continue;
        };
        let next = lines[i + 1..].iter().find(|l| !(py_strip(l).is_empty() || COMMENT_LINE.is_match(l)));
        let empty = match next {
            None => true,
            Some(l) => SESSION_LINE.is_match(l) || level(l).is_some_and(|n| n <= own),
        };
        if empty {
            out.extend(["", "```{=typst}", EMPTY_SECTION, "```", ""]);
        }
    }
    out.join("\n")
}

/// Rewrite slide breaks (`::: {.slide}`, `\newslide`) and heading slide attributes for output.
pub fn slide_marks(md: &str, slides: bool, lang: &str, level: Option<usize>) -> String {
    let lines: Vec<&str> = md.split('\n').collect();
    let depth = level
        .filter(|&l| l != 0)
        .unwrap_or_else(|| deck_slide_level(md));
    let cont = if lang == "ja" {
        "（続き）"
    } else {
        " (cont.)"
    };
    let mut out: Vec<String> = Vec::new();
    let mut last_title = String::new();
    let mut fence: Option<&str> = None;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(mark) = fence_mark(line) {
            fence = match fence {
                Some(open) if open == mark => None,
                Some(open) => Some(open),
                None => Some(mark),
            };
            out.push(line.to_string());
            i += 1;
            continue;
        }
        if fence.is_some() {
            out.push(line.to_string());
            i += 1;
            continue;
        }
        if line.contains("\\newslide")
            && let Some(n) = NEWSLIDE.captures(line)
        {
            let title_group = n.name("title").map(|m| m.as_str());
            let trimmed = title_group.map(py_strip).unwrap_or("");
            if slides && trimmed.is_empty() && (title_group.is_some() || last_title.is_empty()) {
                out.push(String::new());
                out.push(UNTITLED_SLIDE.to_string());
                out.push(String::new());
            } else if slides {
                let title = if !trimmed.is_empty() {
                    trimmed.to_string()
                } else {
                    py_strip(&format!("{last_title}{cont}")).to_string()
                };
                out.push(String::new());
                out.push(format!("{} {title} {{.unnumbered}}", "#".repeat(depth)));
                out.push(String::new());
            } else {
                out.push(String::new());
            }
            i += 1;
            continue;
        }
        if line.starts_with(":::")
            && let Some(m) = SLIDE_MARK.captures(line)
        {
            let mut j = i + 1;
            while j < lines.len() && py_strip(lines[j]).is_empty() {
                j += 1;
            }
            let end = if j < lines.len() && lines[j].starts_with(":::") && DIV_CLOSE.is_match(lines[j]) {
                j
            } else {
                i
            };
            let attr = m.name("attr").map_or("", |a| a.as_str());
            let title_attr = attr_value(attr, "title").filter(|s| !s.is_empty());
            if slides
                && (NO_TITLE.is_match(attr) || (title_attr.is_none() && last_title.is_empty()))
            {
                out.push(String::new());
                out.push(UNTITLED_SLIDE.to_string());
                out.push(String::new());
            } else if slides {
                let title = title_attr
                    .unwrap_or_else(|| py_strip(&format!("{last_title}{cont}")).to_string());
                out.push(String::new());
                out.push(format!("{} {title} {{.unnumbered}}", "#".repeat(depth)));
                out.push(String::new());
            }
            i = end + 1;
            continue;
        }
        if !line.starts_with('#') {
            out.push(line.to_string());
            i += 1;
            continue;
        }
        let mut line_owned = line.to_string();
        if let Some(h) = ANY_HEADING.captures(line)
            && slides
            && let Some(attr) = h.name("attr").map(|a| a.as_str()).filter(|a| !a.is_empty())
        {
            if SAME_SLIDE.is_match(attr) {
                out.push(format!("**{}**", &h["title"]));
                i += 1;
                continue;
            }
            if h["hash"].len() == depth && NO_TITLE.is_match(attr) {
                last_title = h["title"].to_string();
                out.push(String::new());
                out.push(UNTITLED_SLIDE.to_string());
                out.push(String::new());
                i += 1;
                continue;
            }
            if let Some(short) = attr_value(attr, "slide-title").filter(|s| !s.is_empty()) {
                line_owned = format!("{} {short} {{{attr}}}", &h["hash"]);
            }
        }
        if let Some(h) = ANY_HEADING.captures(&line_owned)
            && h["hash"].len() <= depth
        {
            last_title = h["title"].to_string();
        }
        out.push(line_owned);
        i += 1;
    }
    out.join("\n")
}

// ---------------------------------------------------------------- headings and page breaks

static LOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[ \t]*<!--[ \t]*(?i:lock)(?:[ \t]+(?i:(section|document)))?[ \t]*(?::[ \t]*([A-Za-z0-9]*)[ \t]*)?-->[ \t]*$").unwrap()
});

/// A lock's mark (`locks.rs`), alone on its line: what it holds ("" for a paragraph), and its id.
pub fn lock_mark(line: &str) -> Option<(&str, &str)> {
    if !line.contains("<!--") {
        return None;
    }
    let m = LOCK.captures(line)?;
    Some((m.get(1).map_or("", |x| x.as_str()), m.get(2).map_or("", |x| x.as_str())))
}

pub fn is_lock(line: &str) -> bool {
    lock_mark(line).is_some()
}

/// The text with a blank line for each lock's mark: a comment there would come between a figure and
/// its note, or make a slide of its own.
pub fn blank_locks(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains("<!--") || !text.split('\n').any(is_lock) {
        return text.into();
    }
    text.split('\n').map(|l| if is_lock(l) { "" } else { l }).collect::<Vec<_>>().join("\n").into()
}

/// A blank line between an ATX heading and a line of only `-` / `=` right below it (pandoc would
/// read that line as a setext underline). Code is not looked at.
pub fn keep_atx_headings(md: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut fence: Option<&str> = None;
    let mut prev_heading = false;
    for line in md.split('\n') {
        if let Some(mark) = fence_mark(line) {
            fence = match fence {
                Some(open) if open == mark => None,
                Some(open) => Some(open),
                None => Some(mark),
            };
            prev_heading = false;
        } else if fence.is_none() {
            if is_lock(line) {
                out.push(""); // see `blank_locks`
                prev_heading = false;
                continue;
            }
            if prev_heading && SETEXT_UNDER.is_match(line) {
                out.push("");
            }
            prev_heading = line.starts_with('#') && ATX_START.is_match(line);
        }
        out.push(line);
    }
    out.join("\n")
}

/// Replace standalone `\newpage` / `\clearpage` lines outside code fences with `repl`.
pub fn page_breaks(md: &str, repl: &str) -> String {
    if !md.contains("\\newpage") && !md.contains("\\clearpage") {
        return md.to_string();
    }
    let mut out: Vec<&str> = Vec::new();
    let mut fence: Option<&str> = None;
    for line in md.split('\n') {
        if let Some(mark) = fence_mark(line) {
            fence = match fence {
                Some(open) if open == mark => None,
                Some(open) => Some(open),
                None => Some(mark),
            };
        } else if fence.is_none() && line.contains('\\') && NEWPAGE.is_match(line) {
            if repl.is_empty() {
                out.push("");
            } else {
                out.push("");
                out.push(repl);
                out.push("");
            }
            continue;
        }
        out.push(line);
    }
    out.join("\n")
}

/// Remove horizontal rules and draft format notes, collapsing extra blank lines.
pub fn tidy_headings(md: &str) -> String {
    let s1 = if md.contains("---") {
        TIDY_HR.replace_all(md, "")
    } else {
        std::borrow::Cow::Borrowed(md)
    };
    let s2 = if s1.contains("*(") {
        TIDY_NOTE.replace_all(&s1, "")
    } else {
        s1
    };
    let s3 = if s2.contains("\n\n\n") {
        MULTI_NL.replace_all(&s2, "\n\n")
    } else {
        s2
    };
    format!("{}\n", s3.trim())
}

// ---------------------------------------------------------------- figures and links

fn is_external(target: &str) -> bool {
    target.starts_with('/')
        || target.starts_with('#')
        || target.starts_with("data:")
        || SCHEME.is_match(target)
        || WINDRIVE.is_match(target)
}

fn resolve_path(path: &Path) -> PathBuf {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut cur = PathBuf::new();
    for comp in full.components() {
        match comp {
            Component::Prefix(p) => cur.push(p.as_os_str()),
            Component::RootDir => cur.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if cur.parent().is_some() {
                    cur.pop();
                }
            }
            Component::Normal(c) => {
                cur.push(c);
                if let Ok(meta) = std::fs::symlink_metadata(&cur)
                    && meta.file_type().is_symlink()
                    && let Ok(canon) = std::fs::canonicalize(&cur)
                {
                    cur = canon;
                }
            }
        }
    }
    cur
}

fn relpath(target: &Path, base: &Path) -> String {
    let t: Vec<_> = target.components().collect();
    let b: Vec<_> = base.components().collect();
    let common = t.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = Vec::new();
    for _ in common..b.len() {
        parts.push("..".to_string());
    }
    for comp in &t[common..] {
        parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// Rebase relative image links from `src_dir` to `out_dir`, leaving code blocks untouched.
pub fn rebase_links(md: &str, src_dir: &Path, out_dir: &Path) -> String {
    if !md.contains("![") {
        return md.to_string();
    }
    let src_dir = resolve_path(src_dir);
    let out_dir = resolve_path(out_dir);
    if src_dir == out_dir {
        return md.to_string();
    }
    let (masked, kept) = super::values::mask_code_refs(md);
    let replaced = IMAGE_LINK.replace_all(&masked, |m: &regex::Captures<'_>| {
        let target = &m[2];
        let angled = target.starts_with('<');
        let bare = if angled {
            let mut chars = target.chars();
            chars.next();
            chars.next_back();
            chars.as_str()
        } else {
            target
        };
        if bare.is_empty() || is_external(bare) {
            return m[0].to_string();
        }
        let resolved = resolve_path(&src_dir.join(bare));
        let rel = relpath(&resolved, &out_dir);
        if angled {
            format!("{}<{rel}>{}", &m[1], &m[3])
        } else {
            format!("{}{rel}{}", &m[1], &m[3])
        }
    });
    match replaced {
        std::borrow::Cow::Borrowed(_) => md.to_string(),
        std::borrow::Cow::Owned(s) => super::values::unmask_code_refs(&s, &kept),
    }
}

// ---------------------------------------------------------------- conditional blocks and spans

/// `mdlib.one_line_mark`: a line written as `\newslide`, `\newpage` or `\session{…}`.
pub(crate) fn one_line_mark(line: &str) -> bool {
    NEWSLIDE.is_match(line) || NEWPAGE.is_match(line) || SESSION_LINE.is_match(line)
}

pub(crate) fn is_condition(c: &str) -> bool {
    !NOT_CONDITIONS.contains(&c) && (ONLY.is_match(c) || NOT.is_match(c))
}

pub(crate) fn classes<'a>(attr: Option<&'a str>, bare: Option<&'a str>) -> Vec<&'a str> {
    if let Some(b) = bare
        && !b.is_empty()
    {
        return vec![b];
    }
    let Some(attr) = attr.filter(|a| !a.is_empty()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for tok in py_split_ws(attr) {
        if let Some(rest) = tok.strip_prefix('.') {
            out.push(rest);
        } else if !tok.contains('=') && !tok.starts_with('#') {
            out.push(tok);
        }
    }
    out
}

fn wanted(cond: &[&str], keep: &HashSet<&str>) -> bool {
    let mut want = true;
    for &c in cond {
        if let Some(mo) = ONLY.captures(c) {
            let tag = mo.get(1).or_else(|| mo.get(2)).unwrap().as_str();
            want = want && keep.contains(tag);
        }
        if let Some(mn) = NOT.captures(c) {
            want = want && !keep.contains(&mn[1]);
        }
    }
    want
}

/// Keep only blocks, sections, and inline spans marked with `mark` (plus `keep_also` and notes).
pub fn select_marked(md: &str, mark: &str, keep_also: &[&str]) -> String {
    let lines: Vec<&str> = md.split('\n').collect();
    let n = lines.len();
    let mut keep = vec![false; n];
    let mut quiet: HashSet<usize> = HashSet::new();
    let mut code = vec![false; n];
    let mut fence: Option<&str> = None;
    for (i, &line) in lines.iter().enumerate() {
        if let Some(f) = FENCE_LINE.captures(line) {
            code[i] = true;
            let mk = f.get(1).unwrap().as_str();
            fence = match fence {
                Some(open) if open == mk => None,
                Some(open) => Some(open),
                None => Some(mk),
            };
        } else if fence.is_some() {
            code[i] = true;
        }
    }

    fn attr_classes(attr: Option<&str>) -> HashSet<&str> {
        let Some(a) = attr.filter(|s| !s.is_empty()) else {
            return HashSet::new();
        };
        CLASS_TOKEN
            .captures_iter(a)
            .map(|c| c.get(1).unwrap().as_str())
            .collect()
    }

    let heading_level = |i: usize| -> Option<(usize, Option<&str>)> {
        if code[i] {
            return None;
        }
        let m = ANY_HEADING.captures(lines[i])?;
        Some((
            m.name("hash").unwrap().as_str().len(),
            m.name("attr").map(|a| a.as_str()),
        ))
    };

    let close_of = |i: usize| -> usize {
        let mut depth = 1usize;
        for j in (i + 1)..n {
            if code[j] {
                continue;
            }
            if DIV_CLOSE.is_match(lines[j]) {
                depth -= 1;
                if depth == 0 {
                    return j;
                }
            } else if DIV_OPEN.is_match(lines[j]) {
                depth += 1;
            }
        }
        n - 1
    };

    let keep_also_set: HashSet<&str> = keep_also.iter().copied().collect();
    let span_pat = format!(
        r"\[([^\[\]]*)\]\{{[^}}]*\.{}(?:\s[^}}]*)?\}}",
        regex::escape(mark)
    );
    let spans = super::regex_for(&span_pat);
    let mut extra: HashMap<usize, String> = HashMap::new();

    let mut i = 0;
    while i < n {
        if code[i] {
            i += 1;
            continue;
        }
        let line = lines[i];
        if let Some((level, attr)) = heading_level(i)
            && attr_classes(attr).contains(mark)
        {
            let mut j = i + 1;
            while j < n && !heading_level(j).is_some_and(|(lvl, _)| lvl <= level) {
                j += 1;
            }
            for slot in &mut keep[i..j] {
                *slot = true;
            }
            i = j;
            continue;
        }
        if let Some(d) = DIV_OPEN.captures(line) {
            let mut cls = attr_classes(d.get(2).map(|m| m.as_str()));
            if let Some(bare) = d.get(3).map(|m| m.as_str()).filter(|s| !s.is_empty()) {
                cls.insert(bare);
            }
            let end = close_of(i);
            if cls.contains(mark) {
                if i + 1 < end {
                    keep[(i + 1)..end].fill(true);
                }
                i = end + 1;
                continue;
            }
            if cls.contains("notes") || cls.iter().any(|c| keep_also_set.contains(c)) {
                keep[i..=end].fill(true);
                i = end + 1;
                continue;
            }
        }
        if FOOTNOTE_DEF.is_match(line) {
            keep[i] = true;
            quiet.insert(i);
            let mut j = i + 1;
            while j < n
                && (py_strip(lines[j]).is_empty() || lines[j].starts_with([' ', '\t']))
            {
                keep[j] = !py_strip(lines[j]).is_empty();
                quiet.insert(j);
                j += 1;
            }
            i = j;
            continue;
        }
        if SESSION_OPEN.is_match(line) || SESSION_LINE.is_match(line) {
            let end = if SESSION_OPEN.is_match(line) {
                close_of(i)
            } else {
                i
            };
            keep[i..=end].fill(true);
            quiet.extend(i..=end);
            i = end + 1;
            continue;
        }
        let found: Vec<&str> = spans
            .captures_iter(line)
            .map(|c| c.get(1).unwrap().as_str())
            .collect();
        if !found.is_empty() {
            let joined: Vec<&str> = found
                .into_iter()
                .map(py_strip)
                .filter(|x| !x.is_empty())
                .collect();
            extra.insert(i, joined.join(" "));
        }
        i += 1;
    }

    // Keep ancestor headings above any kept content.
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for i in 0..n {
        if let Some((level, _)) = heading_level(i) {
            while stack.last().is_some_and(|&(lvl, _)| lvl >= level) {
                stack.pop();
            }
            stack.push((level, i));
            continue;
        }
        if (keep[i] && !py_strip(lines[i]).is_empty() && !quiet.contains(&i))
            || extra.contains_key(&i)
        {
            for &(_, k) in &stack {
                keep[k] = true;
            }
        }
    }

    let mut out: Vec<String> = Vec::new();
    let blank = |out: &mut Vec<String>| {
        if out.last().is_some_and(|l| !py_strip(l).is_empty()) {
            out.push(String::new());
        }
    };

    for i in 0..n {
        if keep[i] {
            let is_heading = heading_level(i).is_some();
            if (i > 0 && !keep[i - 1]) || is_heading {
                blank(&mut out);
            }
            if py_strip(lines[i]).is_empty()
                && !code[i]
                && out.last().is_some_and(|l| py_strip(l).is_empty())
            {
                continue;
            }
            out.push(lines[i].to_string());
            if is_heading {
                blank(&mut out);
            }
        } else if let Some(text) = extra.get(&i) {
            blank(&mut out);
            out.push(text.clone());
            out.push(String::new());
        }
    }

    format!("{}\n", out.join("\n").trim_matches('\n'))
}

/// Filter conditional inline spans (`[text]{.slides-only}`), dropping or unwrapping them.
pub fn filter_spans(md: &str, keep: &HashSet<&str>) -> String {
    if !md.contains("]{") {
        return md.to_string();
    }
    let bytes = md.as_bytes();
    let mut out = String::with_capacity(md.len());
    let mut last = 0;
    let mut search = 0;
    while let Some(m) = SPAN_PLAIN.captures_at(md, search) {
        let whole = m.get(0).unwrap();
        let start = whole.start();
        if start > 0 && matches!(bytes[start - 1], b'!' | b']' | b'\\') {
            search = start + 1;
            continue;
        }
        out.push_str(&md[last..start]);
        let toks = py_split_ws(&m[2]);
        let cond: Vec<&str> = toks
            .iter()
            .filter_map(|t| t.strip_prefix('.'))
            .filter(|c| is_condition(c))
            .collect();
        if cond.is_empty() {
            out.push_str(whole.as_str());
        } else if wanted(&cond, keep) {
            let rest: Vec<&str> = toks
                .iter()
                .copied()
                .filter(|x| !x.strip_prefix('.').is_some_and(|c| cond.contains(&c)))
                .collect();
            if rest.is_empty() {
                out.push_str(&m[1]);
            } else {
                out.push('[');
                out.push_str(&m[1]);
                out.push_str("]{");
                out.push_str(&rest.join(" "));
                out.push('}');
            }
        }
        last = whole.end();
        search = whole.end();
    }
    out.push_str(&md[last..]);
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DivKind {
    Plain,
    Cond,
    Notes,
}

/// Filter conditional fenced divs and speaker notes, leaving code blocks untouched.
pub fn filter_divs(
    md: &str,
    keep: &HashSet<&str>,
    keep_notes: bool,
    notes_wrap: Option<(&str, &str)>,
    notes_mark: Option<&str>,
    report: Option<&mut Vec<Msg>>,
) -> String {
    let has_spans = md.contains("]{");
    let need_inline_mask = has_spans
        || (md.contains(":::")
            && md.contains('`')
            && md
                .split('\n')
                .any(|l| py_strip(l).starts_with(":::") && l.contains('`')));
    let (masked, kept) = if need_inline_mask {
        super::values::mask_code_refs(md)
    } else {
        super::values::mask_fences_refs(md)
    };
    let filtered = if has_spans {
        std::borrow::Cow::Owned(filter_spans(&masked, keep))
    } else {
        masked
    };
    let mut out = String::with_capacity(filtered.len());
    let mut first_out = true;
    let mut stack: Vec<(DivKind, bool, &str)> = Vec::new();
    let mut dropped = 0usize;
    let mut note_no = 0usize;

    let dropping = |stack: &[(DivKind, bool, &str)]| stack.iter().any(|&(_, d, _)| d);
    let push_line = |out: &mut String, first_out: &mut bool, line: &str| {
        if !*first_out {
            out.push('\n');
        }
        *first_out = false;
        out.push_str(line);
    };

    for line in filtered.split('\n') {
        let bare = py_strip(line);
        if !bare.starts_with(":::") {
            if !dropping(&stack) {
                push_line(&mut out, &mut first_out, line);
            }
            continue;
        }
        let indent = &line[..line.len() - py_lstrip(line).len()];
        let open_match = if !DIV_CLOSE.is_match(bare) {
            DIV_OPEN.captures(bare)
        } else {
            None
        };
        if let Some(m) = open_match {
            let cls = classes(m.get(2).map(|x| x.as_str()), m.get(3).map(|x| x.as_str()));
            if dropping(&stack) {
                stack.push((DivKind::Plain, false, indent));
                continue;
            }
            if cls.iter().any(|&c| c == "notes" || c == "speaker-notes") {
                if keep_notes
                    && let Some((open, _)) = notes_wrap
                {
                    stack.push((DivKind::Notes, false, indent));
                    if !first_out {
                        out.push('\n');
                    }
                    first_out = false;
                    out.push_str(indent);
                    out.push_str(open);
                } else if keep_notes {
                    stack.push((DivKind::Plain, false, indent));
                    push_line(&mut out, &mut first_out, line);
                } else {
                    stack.push((DivKind::Cond, true, indent));
                    if let Some(nm) = notes_mark.filter(|s| !s.is_empty()) {
                        let mark = nm.replace("{i}", &note_no.to_string());
                        let indented = mark.replace('\n', &format!("\n{indent}"));
                        if !first_out {
                            out.push('\n');
                        }
                        first_out = false;
                        out.push_str(indent);
                        out.push_str(&indented);
                    } else {
                        dropped += 1;
                    }
                }
                note_no += 1;
                continue;
            }
            let cond: Vec<&str> = cls.into_iter().filter(|c| is_condition(c)).collect();
            if !cond.is_empty() {
                let want = wanted(&cond, keep);
                stack.push((DivKind::Cond, !want, indent));
                if !want {
                    dropped += 1;
                }
                continue;
            }
            stack.push((DivKind::Plain, false, indent));
            push_line(&mut out, &mut first_out, line);
            continue;
        }

        if DIV_CLOSE.is_match(bare) && !stack.is_empty() {
            let (kind, drop, ind) = stack.pop().unwrap();
            if drop || dropping(&stack) || kind == DivKind::Cond {
                continue;
            }
            if kind == DivKind::Notes
                && let Some((_, close)) = notes_wrap
            {
                if !first_out {
                    out.push('\n');
                }
                first_out = false;
                out.push_str(ind);
                out.push_str(close);
                continue;
            }
            push_line(&mut out, &mut first_out, line);
            continue;
        }

        if dropping(&stack) {
            continue;
        }
        push_line(&mut out, &mut first_out, line);
    }

    if dropped > 0
        && let Some(rep) = report
    {
        rep.push(Msg::new(
            Some("conditional"),
            "dropped {n} {n|block that does|blocks that do} not belong in this output",
            [("n", json!(dropped))],
        ));
    }
    if kept.is_empty() {
        out
    } else {
        super::values::unmask_code_refs(&out, &kept)
    }
}

/// `mdlib.hidden_spans`: 1-based source lines `(open, close)` of the blocks `filter_divs`
/// drops (outermost only; an unclosed one runs to the end), for `octavo documents --json`.
pub fn hidden_spans(md: &str, keep: &HashSet<&str>, keep_notes: bool) -> Vec<(usize, usize)> {
    let lines: Vec<&str> = md.split('\n').collect();
    let mut code = vec![false; lines.len()];
    for (a, b) in super::values::code_fences(md) {
        let first = md[..a].matches('\n').count();
        let last = first + md[a..b].matches('\n').count();
        for c in code
            .iter_mut()
            .take((last + 1).min(lines.len()))
            .skip(first)
        {
            *c = true;
        }
    }
    let mut out = Vec::new();
    let mut stack: Vec<(bool, usize)> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let n = i + 1;
        if code[i] {
            continue;
        }
        let bare = py_strip(line);
        let open_match = if !DIV_CLOSE.is_match(bare) {
            DIV_OPEN.captures(bare)
        } else {
            None
        };
        if let Some(m) = open_match {
            let cls = classes(m.get(2).map(|x| x.as_str()), m.get(3).map(|x| x.as_str()));
            let drop = if stack.iter().any(|&(d, _)| d) {
                false
            } else if cls.iter().any(|&c| c == "notes" || c == "speaker-notes") {
                !keep_notes
            } else {
                let cond: Vec<&str> = cls.into_iter().filter(|c| is_condition(c)).collect();
                !cond.is_empty() && !wanted(&cond, keep)
            };
            stack.push((drop, n));
            continue;
        }
        if DIV_CLOSE.is_match(bare)
            && let Some((drop, start)) = stack.pop()
            && drop
        {
            out.push((start, n));
        }
    }
    for (drop, start) in stack {
        if drop {
            out.push((start, lines.len()));
        }
    }
    out.sort();
    out
}

// ---------------------------------------------------------------- citations

/// Expand possessive citations (`\poscite{key}`) using `formatter`.
pub fn replace_poscite(md: &str, mut formatter: impl FnMut(&str) -> String) -> String {
    if !md.contains("\\poscite{") {
        return md.to_string();
    }
    POSCITE
        .replace_all(md, |m: &regex::Captures<'_>| formatter(&m[1]))
        .into_owned()
}

fn is_regex_word(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        let mut buf = [0u8; 4];
        WORD_CHAR.is_match(c.encode_utf8(&mut buf))
    }
}

fn is_regex_ws(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_whitespace()
    } else {
        let mut buf = [0u8; 4];
        WS_CHAR.is_match(c.encode_utf8(&mut buf))
    }
}

/// Exact lookbehind check for `(?:(?<![\w.@-])|(?<=[\[;\s]-))` immediately before `at`.
fn valid_cite_prefix(text: &str, at: usize) -> bool {
    let before = &text[..at];
    let Some(prev) = before.chars().next_back() else {
        return true;
    };
    if prev == '-' {
        let before2 = &before[..before.len() - 1];
        return before2
            .chars()
            .next_back()
            .is_some_and(|p2| p2 == '[' || p2 == ';' || is_regex_ws(p2));
    }
    !(is_regex_word(prev) || prev == '.' || prev == '@')
}

/// Strip single-line `` `[^`\n]*` `` spans (exact equivalent of `CITE_INLINE.replace_all(s, "")`).
fn strip_cite_inline(s: &str) -> std::borrow::Cow<'_, str> {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut last = 0;
    let mut i = 0;
    while i < len {
        if bytes[i] == b'`' {
            let mut j = i + 1;
            while j < len && bytes[j] != b'`' && bytes[j] != b'\n' {
                j += 1;
            }
            if j < len && bytes[j] == b'`' {
                out.push_str(&s[last..i]);
                last = j + 1;
                i = j + 1;
                continue;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    if last == 0 {
        std::borrow::Cow::Borrowed(s)
    } else {
        out.push_str(&s[last..]);
        std::borrow::Cow::Owned(out)
    }
}

/// Collect citation keys before the References section, excluding cross-reference prefixes.
pub fn cited_keys(md: &str, kinds: Option<&[&str]>) -> BTreeSet<String> {
    if !md.contains('@') && !md.contains("\\poscite{") {
        return BTreeSet::new();
    }
    let kinds = match kinds {
        Some(k) if !k.is_empty() => k,
        _ => DEFAULT_KINDS,
    };
    let body = drop_references(md);
    let body = if body.contains("```") {
        CITE_FENCE.replace_all(&body, "")
    } else {
        std::borrow::Cow::Borrowed(body.as_str())
    };
    let body = if body.contains('`') {
        strip_cite_inline(&body)
    } else {
        body
    };

    let mut raw_keys: HashSet<String> = HashSet::new();
    if body.contains('@') {
        for caps in CITE_KEY_PLAIN.captures_iter(&body) {
            let m = caps.get(0).unwrap();
            if valid_cite_prefix(&body, m.start()) {
                raw_keys.insert(caps[1].to_string());
            }
        }
        if body.contains("@{") {
            for caps in BRACED_KEY_PLAIN.captures_iter(&body) {
                let m = caps.get(0).unwrap();
                if valid_cite_prefix(&body, m.start()) {
                    raw_keys.insert(caps[1].to_string());
                }
            }
        }
    }
    if body.contains("\\poscite{") {
        for caps in POSCITE.captures_iter(&body) {
            raw_keys.insert(caps[1].to_string());
        }
    }

    raw_keys
        .into_iter()
        .filter(|k| {
            !kinds
                .iter()
                .any(|x| k.starts_with(x) && k[x.len()..].starts_with('-'))
        })
        .map(|k| k.trim_end_matches(['.', ',', ';', ':']).to_string())
        .collect()
}

// ---------------------------------------------------------------- math macros and comments

fn without_remark(line: &str) -> &str {
    let at = line.char_indices().find(|&(i, c)| c == '%' && !line[..i].ends_with('\\'));
    at.map_or(line, |(i, _)| line[..i].trim_end())
}

fn macro_lines(md: &str) -> Vec<(usize, String)> {
    if !md.contains("\\newcommand")
        && !md.contains("\\renewcommand")
        && !md.contains("\\providecommand")
        && !md.contains("\\DeclareMathOperator")
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut fence: Option<&str> = None;
    for (i, line) in md.split('\n').enumerate() {
        if let Some(mark) = fence_mark(line) {
            fence = match fence {
                Some(open) if open == mark => None,
                Some(open) => Some(open),
                None => Some(mark),
            };
            continue;
        }
        let trimmed = line.trim();
        if fence.is_none() && trimmed.starts_with('\\') && MACRO_LINE.is_match(trimmed) {
            // a `% remark` behind it goes: left, its words would be in the text
            out.push((i, without_remark(trimmed).to_string()));
        }
    }
    out
}

/// Unique math macro definition lines across `texts`, in order of first appearance.
pub fn math_macros(texts: &[&str]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for &md in texts {
        for (_, line) in macro_lines(md) {
            if seen.insert(line.clone()) {
                out.push(line);
            }
        }
    }
    out
}

/// Remove math macro definition lines outside code fences.
pub fn drop_math_macros(md: &str) -> String {
    let drop: HashSet<usize> = macro_lines(md).into_iter().map(|(i, _)| i).collect();
    if drop.is_empty() {
        return md.to_string();
    }
    md.split('\n')
        .enumerate()
        .filter(|(i, _)| !drop.contains(i))
        .map(|(_, l)| l)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Drop lines matching any macro in `macros` from pandoc's LaTeX output.
pub fn drop_output_macros(text: &str, macros: &[&str]) -> String {
    if macros.is_empty() {
        return text.to_string();
    }
    let want: HashSet<&str> = macros.iter().copied().collect();
    text.split('\n')
        .filter(|l| !want.contains(l.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Strip HTML comments (`<!-- ... -->`).
pub fn strip_comments(md: &str) -> String {
    COMMENT.replace_all(md, "").into_owned()
}

/// Where the text of the leading YAML front matter is, without its `---` lines (`m.start(1)`, `m.end(1)`).
pub fn front_matter_block(md: &str) -> Option<std::ops::Range<usize>> {
    FRONT_MATTER.captures(md).map(|m| m.get(1).unwrap().range())
}

/// Byte offset immediately after leading YAML front matter, if present (`FRONT_MATTER.match`).
pub fn front_matter_end(md: &str) -> Option<usize> {
    FRONT_MATTER.find(md).map(|m| m.end())
}

static FOOTNOTE_DEF_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[\^[^\]\s]+\]:").unwrap());
static INLINE_FOOTNOTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\^\[(?:[^\[\]]|\[[^\[\]]*\])*\]").unwrap());
static FOOTNOTE_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\^[^\]\s]+\]").unwrap());
static PROSE_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{[#.][^}\n]*\}").unwrap());
static PROSE_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(!?\[[^\]\n]*\])\([^)\n]*\)").unwrap());
static PROSE_BRACKET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!?\[([^\]\n]*)\]").unwrap());
static WORD_PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[*_>#`]").unwrap());

/// `md.has_cjk`.
pub fn has_cjk(text: &str) -> bool {
    if text.is_ascii() {
        return false;
    }
    text.chars().any(|c| {
        matches!(
            c,
            '\u{3000}'..='\u{30ff}'
                | '\u{3400}'..='\u{4dbf}'
                | '\u{4e00}'..='\u{9fff}'
                | '\u{ff00}'..='\u{ffef}'
        )
    })
}

/// `md.cjk_lines`.
pub fn cjk_lines(text: &str) -> Vec<String> {
    text.split('\n')
        .filter(|l| has_cjk(l))
        .map(|l| {
            let joined = py_split_ws(l).join(" ");
            joined.chars().take(70).collect()
        })
        .collect()
}

/// `md.drop_footnotes`.
pub fn drop_footnotes(md: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut skip = false;
    for line in md.split('\n') {
        if FOOTNOTE_DEF_START.is_match(line) {
            skip = true;
            continue;
        }
        if skip && (line.starts_with("    ") || line.starts_with('\t') || py_strip(line).is_empty()) {
            if !py_strip(line).is_empty() {
                continue;
            }
            skip = false;
        } else {
            skip = false;
        }
        out.push(line);
    }
    let md = out.join("\n");
    let md = INLINE_FOOTNOTE.replace_all(&md, "");
    FOOTNOTE_REF.replace_all(&md, "").into_owned()
}

/// `md._prose`.
fn prose(md: &str) -> String {
    let md = strip_comments(md);
    let md = PROSE_ATTR.replace_all(&md, "");
    let md = PROSE_LINK.replace_all(&md, "$1");
    PROSE_BRACKET.replace_all(&md, "$1").into_owned()
}

/// `md.word_count`: (words excluding pipe-table lines, words including all lines).
pub fn word_count(md: &str) -> (usize, usize) {
    let md = prose(md);
    let wc = |t: &str| {
        let s = WORD_PUNCT.replace_all(t, " ");
        py_split_ws(&s).len()
    };
    let excl_text: String = md
        .split('\n')
        .filter(|l| !py_strip(l).starts_with('|'))
        .collect::<Vec<_>>()
        .join("\n");
    (wc(&excl_text), wc(&md))
}

/// `md.char_count`: character count excluding whitespace and Markdown punctuation.
pub fn char_count(md: &str) -> usize {
    prose(md)
        .chars()
        .filter(|&c| !is_py_ws(c) && !matches!(c, '*' | '_' | '>' | '#' | '`' | '|'))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::cases::{answer, check, s};
    use serde_json::json;

    #[test]
    fn split_front_matter_as_python() {
        check("md.split_front_matter", |r| {
            let (meta, body) = split_front_matter(s(r, "md"));
            json!([meta, body])
        });
    }

    #[test]
    fn drop_references_as_python() {
        check("md.drop_references", |r| json!(drop_references(s(r, "md"))));
    }

    #[test]
    fn drop_math_macros_as_python() {
        check("md.drop_math_macros", |r| json!(drop_math_macros(s(r, "md"))));
    }

    #[test]
    fn math_macros_as_python() {
        check("md.math_macros", |r| {
            let texts: Vec<&str> = r["args"]["texts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            json!(math_macros(&texts))
        });
    }

    #[test]
    fn split_abstract_as_python() {
        check("md.split_abstract", |r| {
            let (abs, body) = split_abstract(s(r, "md"));
            json!([abs, body])
        });
    }

    #[test]
    fn strip_comments_as_python() {
        check("md.strip_comments", |r| json!(strip_comments(s(r, "md"))));
    }

    #[test]
    fn strip_title_block_as_python() {
        check("md.strip_title_block", |r| json!(strip_title_block(s(r, "md"))));
    }

    #[test]
    fn tidy_headings_as_python() {
        check("md.tidy_headings", |r| json!(tidy_headings(s(r, "md"))));
    }

    #[test]
    fn to_yaml_block_as_python() {
        check("md.to_yaml_block", |r| {
            let meta = r["args"]["meta"].as_object().unwrap();
            json!(to_yaml_block(meta))
        });
    }

    #[test]
    fn nocite_block_as_python() {
        check("md.nocite_block", |r| json!(nocite_block(s(r, "md"))));
    }

    #[test]
    fn rebase_links_as_python() {
        check("md.rebase_links", |r| {
            json!(rebase_links(
                s(r, "md"),
                Path::new(s(r, "src_dir")),
                Path::new(s(r, "out_dir")),
            ))
        });
    }

    #[test]
    fn drop_output_macros_as_python() {
        check("md.drop_output_macros", |r| {
            let macros: Vec<&str> = r["args"]["macros"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            json!(drop_output_macros(s(r, "text"), &macros))
        });
    }

    #[test]
    fn keep_atx_headings_as_python() {
        check("md.keep_atx_headings", |r| json!(keep_atx_headings(s(r, "md"))));
    }

    #[test]
    fn page_breaks_as_python() {
        check("md.page_breaks", |r| {
            json!(page_breaks(s(r, "md"), s(r, "repl")))
        });
    }

    #[test]
    fn has_session_markers_as_python() {
        check("md.has_session_markers", |r| {
            json!(has_session_markers(s(r, "md")))
        });
    }

    #[test]
    fn cited_keys_as_python() {
        check("md.cited_keys", |r| {
            let kinds: Option<Vec<&str>> = r["args"]
                .get("kinds")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(|x| x.as_str().unwrap()).collect());
            json!(cited_keys(s(r, "md"), kinds.as_deref()))
        });
    }

    #[test]
    fn filter_spans_as_python() {
        check("md.filter_spans", |r| {
            let keep: HashSet<&str> = r["args"]["keep"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            json!(filter_spans(s(r, "md"), &keep))
        });
    }

    #[test]
    fn filter_divs_as_python() {
        check("md.filter_divs", |r| {
            let args = &r["args"];
            let keep: HashSet<&str> = args["keep"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            let keep_notes = args
                .get("keep_notes")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let notes_wrap = args
                .get("notes_wrap")
                .and_then(|v| v.as_array())
                .map(|a| (a[0].as_str().unwrap(), a[1].as_str().unwrap()));
            let notes_mark = args.get("notes_mark").and_then(|v| v.as_str());
            json!(filter_divs(s(r, "md"), &keep, keep_notes, notes_wrap, notes_mark, None))
        });
    }

    #[test]
    fn select_marked_as_python() {
        check("md.select_marked", |r| {
            let keep_also: Vec<&str> = r["args"]
                .get("keep_also")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(|x| x.as_str().unwrap()).collect())
                .unwrap_or_default();
            json!(select_marked(s(r, "md"), s(r, "mark"), &keep_also))
        });
    }

    #[test]
    fn deeper_headings_to_slides_as_python() {
        check("md.deeper_headings_to_slides", |r| {
            let level = r["args"]["level"].as_u64().unwrap() as usize;
            json!(deeper_headings_to_slides(s(r, "md"), level))
        });
    }

    #[test]
    fn deck_slide_level_as_python() {
        check("md.deck_slide_level", |r| {
            json!(deck_slide_level(s(r, "md")))
        });
    }

    #[test]
    fn lecture_slide_level_as_python() {
        check("md.lecture_slide_level", |r| {
            json!(lecture_slide_level(s(r, "md")))
        });
    }

    #[test]
    fn slide_marks_as_python() {
        check("md.slide_marks", |r| {
            let args = &r["args"];
            let slides = args["slides"].as_bool().unwrap();
            let lang = args.get("lang").and_then(|v| v.as_str()).unwrap_or("ja");
            let level = args.get("level").and_then(|v| v.as_u64()).map(|n| n as usize);
            json!(slide_marks(s(r, "md"), slides, lang, level))
        });
    }

    #[test]
    fn replace_session_markers_as_python() {
        check("md.replace_session_markers", |r| {
            let res = replace_session_markers(s(r, "md"), |a| {
                answer(r, "fmt", &json!([a]))
                    .as_str()
                    .unwrap()
                    .to_string()
            });
            json!(res)
        });
    }

    #[test]
    fn replace_poscite_as_python() {
        check("md.replace_poscite", |r| {
            let res = replace_poscite(s(r, "md"), |key| {
                answer(r, "formatter", &json!([key]))
                    .as_str()
                    .unwrap()
                    .to_string()
            });
            json!(res)
        });
    }

    #[test]
    fn section_part_as_python() {
        check("md.section_part", |r| {
            json!(section_part(s(r, "md"), s(r, "key")))
        });
    }

    #[test]
    fn section_spans_as_python() {
        check("md.section_spans", |r| json!(section_spans(s(r, "md"))));
    }

    #[test]
    fn hidden_spans_as_python() {
        check("md.hidden_spans", |r| {
            let args = &r["args"];
            let keep: HashSet<&str> = args["keep"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            let keep_notes = args
                .get("keep_notes")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            json!(hidden_spans(s(r, "md"), &keep, keep_notes))
        });
    }

    #[test]
    fn char_count_as_python() {
        check("md.char_count", |r| json!(char_count(s(r, "md"))));
    }

    #[test]
    fn word_count_as_python() {
        check("md.word_count", |r| json!(word_count(s(r, "md"))));
    }

    #[test]
    fn notes_backend_wraps_notes_in_raw_typst() {
        let src = "## スライドの題\n\n- 項目\n\n::: notes\nここで*例*を出す。\n:::\n";
        let b = crate::config::backend_attrs("typst-notes").unwrap();
        let wrap = b.notes_wrap.as_ref().map(|(a, z)| (a.as_str(), z.as_str()));
        let keep: HashSet<&str> = ["slides", "slide", "screen", "typst-notes", "script"].into();
        let out = filter_divs(src, &keep, b.keeps_notes, wrap, None, None);
        assert!(out.contains("#octavo-note["));
        assert!(out.contains("ここで*例*を出す。"));
        assert!(!out.contains("::: notes"));
        assert_eq!(out.matches("#octavo-note[").count(), out.matches("] // octavo-note").count());
    }

    #[test]
    fn lecture_slide_level_follows_whole_notes() {
        assert_eq!(lecture_slide_level("# A\n## a\n### s\n# B\n## b\n### t\n"), 3);
        assert_eq!(lecture_slide_level("# A\n## s\n# B\n## t\n"), 2);
        assert_eq!(lecture_slide_level("```\n####### x\n```\n# A\n## s\n"), 2);
    }

    #[test]
    fn inline_conditional_spans_keep_other_attrs_and_links() {
        let src = "a [P]{.handout-only}[S]{.slides-only} [x]{#k .print-only} [l](u){.slides-only}";
        let print: HashSet<&str> = ["print", "doc", "typst", "handout"].into();
        let slides: HashSet<&str> = ["slides", "slide", "screen", "typst-slides"].into();
        assert_eq!(
            filter_divs(src, &print, false, None, None, None),
            "a P [x]{#k} [l](u){.slides-only}"
        );
        assert_eq!(
            filter_divs(src, &slides, false, None, None, None),
            "a S  [l](u){.slides-only}"
        );
    }

    #[test]
    fn one_line_session_marker_has_every_attribute() {
        let src = concat!(
            "\\session{Week 1: Intro} {#w1 date=\"2026-10-14\" subtitle=\"S\" author=\"A\" institute=\"I\"}\n\n",
            "# A\n\ntext\n\n\\session{} {#w2}\n\n# B\n\n```\n\\session{not this}\n```\n"
        );
        let (_, parts, _) = sections(src);
        let summary: Vec<(&str, Option<&str>)> =
            parts.iter().map(|(k, t, _, _)| (k.as_str(), t.as_deref())).collect();
        assert_eq!(summary, vec![("w1", Some("Week 1: Intro")), ("w2", Some("B"))]);
        assert_eq!(
            parts[0].3,
            Some(BTreeMap::from([
                ("author".into(), "A".into()),
                ("date".into(), "2026-10-14".into()),
                ("id".into(), "w1".into()),
                ("institute".into(), "I".into()),
                ("subtitle".into(), "S".into()),
                ("title".into(), "Week 1: Intro".into()),
            ]))
        );
        assert!(has_session_markers(src));
        let out = replace_session_markers(src, |a| format!("<{}>", a["id"]));
        assert!(out.contains("<w1>"));
        assert!(!out.contains("\\session{Week"));
        assert!(out.contains("\\session{not this}"));
    }

    #[test]
    fn session_start_sections_with_markers_and_headings() {
        let src = "\
---
title: 講義
date: 2026-04-01
---

前置き

# ガイダンス

::: {.session #first title=\"第1回\" subtitle=\"副\" date=\"2026-10-08\"}
:::

# 公務員とは

## 小節

::: {.session}
:::

# 政策と政府

本文

```
::: {.session #fake}
:::
```
";
        // first: one `#` before (ガイダンス), and has its own `#` inside the session
        assert_eq!(session_start_sections(src, "first"), (1, true));
        // 02: the `#` taken as its title (政策と政府) is this session's section
        assert_eq!(session_start_sections(src, "02"), (3, false));

        // Heading sessions without markers still work
        let plain = "# 第1回\n\n本文\n\n# 第2回 {#second}\n\n本文\n";
        let keys: Vec<(String, String)> = section_spans(plain)
            .into_iter()
            .map(|(k, t, _, _)| (k, t))
            .collect();
        assert_eq!(
            keys,
            vec![("01".into(), "第1回".into()), ("second".into(), "第2回".into())]
        );
        assert_eq!(session_start_sections(plain, "second"), (2, false));
    }

    #[test]
    fn reading_list_inside_lecture_keeps_sessions() {
        let src = "# S1\n\n### Slide\n\nA.\n\n### 参考文献\n\n- 山田 (2020)\n\n# S2\n\n### Slide B\n\nB.\n";
        let out = drop_references(src);
        assert!(out.contains("# S2"));
        assert!(out.contains("山田 (2020)"));
        let keys: Vec<String> = section_spans(src).into_iter().map(|(k, _, _, _)| k).collect();
        assert_eq!(keys, vec!["01", "02"]);
    }

    #[test]
    fn code_in_a_raw_block_is_not_a_citation() {
        let text = "Text [@smith2003].\n\n```{=typst}\n#import \"@preview/cetz:0.4.2\"\n```\n\n\
                    ```r\nemail <- \"a@b\"\n```\n";
        assert_eq!(cited_keys(text, None).into_iter().collect::<Vec<_>>(), ["smith2003"]);
    }
}

