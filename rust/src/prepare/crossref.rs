//! `octavo/crossref.py` (the parts the preprocessing uses).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::Msg;

const KINDS: &[&str] = &["fig", "tbl", "eq", "sec"];
const NAME_PAT: &str = r"[A-Za-z0-9](?:[A-Za-z0-9_-]*[A-Za-z0-9])?";
const AUTO_LABEL: &str = "octavo";
const FIGURE_NOTE: &str = "figure-note";
const NOT_BLOCKS: &[&str] = &["restate", "list-of", "octavo-restated"];

const THEOREMS: &[(&str, &str, &str, Option<&str>)] = &[
    ("case", "事例", "Case", Some("case")),
    ("question", "論点", "Question", Some("case")),
    ("aside", "余談", "Aside", None),
    ("nb", "注意", "Note", None),
    ("memo", "付記", "Addendum", None),
    ("theorem", "定理", "Theorem", Some("theorem")),
    ("lemma", "補題", "Lemma", Some("theorem")),
    ("proposition", "命題", "Proposition", Some("theorem")),
    ("corollary", "系", "Corollary", Some("theorem")),
    ("definition", "定義", "Definition", Some("theorem")),
    ("example", "例", "Example", Some("theorem")),
    ("remark", "注", "Remark", None),
];

/// Definition of a theorem-like block environment (`case`, `question`, `theorem`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Env {
    pub name: String,
    pub word: String,
    pub counter: Option<String>,
}

/// A numbered document item (section, figure, table, equation, or theorem block).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub kind: String,
    pub label: Option<String>,
    pub number: String,
    pub line: usize,
    pub appendix: bool,
    pub level: usize,
    pub external: bool,
    pub word: String,
    pub title: String,
}

/// Collection of numbered items in document order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Numbering {
    pub items: Vec<Item>,
}

/// Build the `{class_name: Env}` table in Python dict order.
pub fn theorem_envs(
    cfg_envs: Option<&serde_json::Map<String, serde_json::Value>>,
    lang: &str,
) -> Option<Vec<(String, Env)>> {
    use serde_json::Value;

    let ja = lang == "ja";
    let mut out: Vec<(String, Env)> = THEOREMS
        .iter()
        .map(|&(k, ja_w, en_w, c)| {
            (
                k.to_string(),
                Env {
                    name: k.to_string(),
                    word: (if ja { ja_w } else { en_w }).to_string(),
                    counter: c.map(str::to_string),
                },
            )
        })
        .collect();

    let Some(extra) = cfg_envs else {
        return Some(out);
    };

    for (k, v) in extra {
        let existing_idx = out.iter().position(|(name, _)| name == k);
        let base = existing_idx.map(|i| &out[i].1);
        let env = if let Some(s) = v.as_str() {
            Env {
                name: k.clone(),
                word: s.to_string(),
                counter: base.map_or_else(|| Some(k.clone()), |b| b.counter.clone()),
            }
        } else {
            let map = match v {
                Value::Null => None,
                Value::Object(m) => Some(m),
                _ => return None,
            };
            let word = match map.and_then(|m| m.get("name")) {
                None => base.map_or_else(|| k.clone(), |b| b.word.clone()),
                Some(Value::Object(nm)) => {
                    let chosen = nm
                        .get(lang)
                        .filter(|x| super::preprocess::py_truthy(x))
                        .or_else(|| nm.get("en").filter(|x| super::preprocess::py_truthy(x)))
                        .or_else(|| nm.values().next())?;
                    super::preprocess::py_str(chosen)
                }
                Some(other) => super::preprocess::py_str(other),
            };
            let counter = if map.and_then(|m| m.get("numbered")) == Some(&Value::Bool(false)) {
                None
            } else {
                match map.and_then(|m| m.get("counter")) {
                    None => base.map_or_else(|| Some(k.clone()), |b| b.counter.clone()),
                    Some(Value::Null) => None,
                    Some(Value::String(s)) => Some(s.clone()),
                    Some(_) => return None,
                }
            };
            Env {
                name: k.clone(),
                word,
                counter,
            }
        };
        match existing_idx {
            Some(i) => out[i].1 = env,
            None => out.push((k.clone(), env)),
        }
    }
    Some(out)
}

impl Numbering {
    /// Map of label -> item in document order (later duplicate overwrites value in place).
    pub fn labels_ordered(&self) -> Vec<(String, Item)> {
        let mut out: Vec<(String, Item)> = Vec::new();
        for it in &self.items {
            if let Some(ref lab) = it.label
                && !lab.is_empty()
            {
                if let Some(existing) = out.iter_mut().find(|(k, _)| k == lab) {
                    existing.1 = it.clone();
                } else {
                    out.push((lab.clone(), it.clone()));
                }
            }
        }
        out
    }

    /// Labels used more than once, in order of first duplication.
    pub fn duplicates(&self) -> Vec<String> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut dup: Vec<String> = Vec::new();
        for it in &self.items {
            if let Some(ref lab) = it.label
                && !lab.is_empty()
            {
                if seen.contains(lab.as_str()) && !dup.iter().any(|x| x == lab) {
                    dup.push(lab.clone());
                }
                seen.insert(lab.as_str());
            }
        }
        dup
    }
}

static THEOREM_DEFAULT: LazyLock<Vec<(String, Env)>> = LazyLock::new(|| {
    THEOREMS
        .iter()
        .map(|&(k, ja, _en, c)| {
            (
                k.to_string(),
                Env {
                    name: k.to_string(),
                    word: ja.to_string(),
                    counter: c.map(str::to_string),
                },
            )
        })
        .collect()
});

static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(```+|~~~+)").unwrap());
pub(crate) static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<hash>#{1,6})[ \t]+(?P<title>.*?)(?:[ \t]*\{(?P<attr>[^}]*)\})?[ \t]*$")
        .unwrap()
});
pub(crate) static IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^!\[(?P<alt>(?:[^\[\]\\]|\\.|\[[^\[\]]*\])*)\]\((?P<path>[^)\s]+)(?P<title>\s+"[^"]*")?\)(?:\{(?P<attr>[^}]*)\})?[ \t]*$"#,
    )
    .unwrap()
});
pub(crate) static TABLE_CAPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:Table)?:[ \t]+(?P<cap>.*?)(?:[ \t]*\{(?P<attr>[^}]*)\})?[ \t]*$").unwrap()
});
static TABLE_ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*[|+]").unwrap());
static EQ_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?P<pre>.*?)\$\$[ \t]*\{(?P<attr>[^}]*)\}[ \t]*$").unwrap());
static TOP_H1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^# \S").unwrap());
static APPENDIX_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\.appendix(?:\s|$)").unwrap());
static UNNUMBERED_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)(?:\.unnumbered|-)(?:\s|$)").unwrap());

pub(crate) static DIV_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(:{3,})\s*(?:\{(?P<attr>[^}]*)\}|(?P<bare>[A-Za-z][\w-]*))\s*$").unwrap()
});
static DIV_CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^:{3,}\s*$").unwrap());
static DIV_CLASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\.([A-Za-z][\w-]*)").unwrap());
static INLINE_COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<!--.*?-->").unwrap());
static CODE_OR_COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`[^`\n]*`|<!--.*?-->").unwrap());

static DEFAULT_LABEL_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| build_label_re(&kinds_of(None)));
static REF_CACHE: LazyLock<Mutex<HashMap<Vec<String>, Arc<Regex>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static KIND_LABEL_CACHE: LazyLock<Mutex<HashMap<String, Arc<FancyRegex>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Referenceable label prefixes (`fig`/`tbl`/`eq`/`sec` plus numbered block classes).
pub fn kinds_of(envs: Option<&[(String, Env)]>) -> Vec<String> {
    let envs = envs.unwrap_or(&THEOREM_DEFAULT);
    let mut out: Vec<String> = KINDS.iter().map(|&k| k.to_string()).collect();
    for (k, e) in envs {
        if e.counter.as_deref().is_some_and(|c| !c.is_empty()) {
            out.push(k.clone());
        }
    }
    out
}

fn kind_alt(kinds: &[String]) -> String {
    let mut escaped: Vec<String> = kinds.iter().map(|k| regex::escape(k)).collect();
    escaped.sort_by_key(|a| std::cmp::Reverse(a.len()));
    escaped.join("|")
}

pub(crate) fn build_label_re(kinds: &[String]) -> FancyRegex {
    let pat = format!(r"#(?P<label>(?:{})-{NAME_PAT})(?![\w-])", kind_alt(kinds));
    FancyRegex::new(&pat).unwrap()
}

fn build_ref_re(kinds: &[String]) -> Regex {
    let alt = kind_alt(kinds);
    let pat = format!(
        r"(?:\[(?P<short>-)?@(?P<blabel>(?:{alt})-{NAME_PAT})\]|@(?P<label>(?:{alt})-{NAME_PAT}))"
    );
    Regex::new(&pat).unwrap()
}

fn ref_pattern(kinds: Option<&[&str]>) -> Arc<Regex> {
    let key: Vec<String> = match kinds {
        Some(k) if !k.is_empty() => k.iter().map(|&s| s.to_string()).collect(),
        _ => kinds_of(None),
    };
    let mut cache = REF_CACHE.lock().unwrap();
    cache
        .entry(key.clone())
        .or_insert_with(|| Arc::new(build_ref_re(&key)))
        .clone()
}

/// Exact lookbehind check `(?<![A-Za-z0-9_.@-])` for bare `@label` matches.
fn valid_bare_ref_start(text: &str, start: usize) -> bool {
    start == 0
        || !matches!(
            text.as_bytes()[start - 1],
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'@' | b'-'
        )
}

pub(crate) fn label_in(attr: Option<&str>, kind: Option<&str>) -> Option<String> {
    let attr = attr.filter(|a| a.contains('#'))?;
    if let Some(k) = kind {
        let re = {
            let mut cache = KIND_LABEL_CACHE.lock().unwrap();
            cache
                .entry(k.to_string())
                .or_insert_with(|| {
                    let pat = format!(
                        r"#(?P<label>{}-{NAME_PAT})(?![\w-])",
                        regex::escape(k)
                    );
                    Arc::new(FancyRegex::new(&pat).unwrap())
                })
                .clone()
        };
        return re
            .captures(attr)
            .expect("label regex")
            .and_then(|c| c.name("label").map(|m| m.as_str().to_string()));
    }
    DEFAULT_LABEL_RE
        .captures(attr)
        .expect("label regex")
        .and_then(|c| c.name("label").map(|m| m.as_str().to_string()))
}

pub(crate) fn appendix_heading(attr: Option<&str>) -> bool {
    attr.is_some_and(|a| !a.is_empty() && APPENDIX_ATTR.is_match(a))
}

fn unnumbered(attr: Option<&str>) -> bool {
    attr.is_some_and(|a| !a.is_empty() && UNNUMBERED_ATTR.is_match(a))
}

/// Normalize `::: {.nb}` and `::: nb` into the same attribute string (`.nb`).
pub(crate) fn div_attr(m: &regex::Captures<'_>) -> String {
    if let Some(a) = m.name("attr") {
        a.as_str().to_string()
    } else {
        format!(".{}", m.name("bare").unwrap().as_str())
    }
}

/// Extract `.class` names from a Pandoc div attribute string.
pub(crate) fn div_classes(attr: &str) -> Vec<String> {
    DIV_CLASS
        .captures_iter(attr)
        .map(|c| c[1].to_string())
        .collect()
}

pub(crate) fn theorem_env<'a>(attr: &str, envs: &'a [(String, Env)]) -> Option<&'a Env> {
    let cls = div_classes(attr);
    if cls.iter().any(|c| NOT_BLOCKS.contains(&c.as_str())) {
        return None;
    }
    for c in &cls {
        if let Some((_, env)) = envs.iter().find(|(k, _)| k == c) {
            return Some(env);
        }
    }
    None
}

pub(crate) fn attr_value(attr: &str, key: &str) -> Option<String> {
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

pub(crate) fn lines_outside_code(md: &str) -> Vec<(usize, std::borrow::Cow<'_, str>)> {
    let mut out = Vec::new();
    let mut fence: Option<u8> = None;
    let mut comment = false;
    for (i, raw) in md.split('\n').enumerate() {
        if comment {
            if raw.contains("-->") {
                comment = false;
            }
            continue;
        }
        let trimmed_start = raw.trim_start();
        if trimmed_start.starts_with("```") || trimmed_start.starts_with("~~~") {
            let mark = trimmed_start.as_bytes()[0];
            fence = match fence {
                None => Some(mark),
                Some(open) if open == mark => None,
                Some(open) => Some(open),
            };
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if !raw.contains("<!--") {
            out.push((i, std::borrow::Cow::Borrowed(raw)));
            continue;
        }
        let mut line = INLINE_COMMENT.replace_all(raw, "").into_owned();
        if let Some(pos) = line.find("<!--") {
            comment = true;
            line.truncate(pos);
            if line.trim().is_empty() {
                continue;
            }
        }
        out.push((i, std::borrow::Cow::Owned(line)));
    }
    out
}

fn is_table_neighbour(lines: &[&str], i: usize, step: isize) -> bool {
    let mut j = i as isize + step;
    while j >= 0 && (j as usize) < lines.len() && lines[j as usize].trim().is_empty() {
        j += step;
    }
    j >= 0 && (j as usize) < lines.len() && TABLE_ROW.is_match(lines[j as usize])
}

/// Depth of the top-level heading: `1` if `# ...` is present, otherwise `2`.
pub fn top_level(md: &str) -> usize {
    if TOP_H1.is_match(md) { 1 } else { 2 }
}

/// Number sections, figures, tables, equations, and theorem blocks in document order.
pub fn number(
    md: &str,
    mode: &str,
    mut appendix: bool,
    top: Option<usize>,
    section: Option<i64>,
    start: i64,
    envs: Option<&[(String, Env)]>,
) -> Numbering {
    let top = top.filter(|&t| t != 0).unwrap_or_else(|| top_level(md));
    let envs = envs.unwrap_or(&THEOREM_DEFAULT);
    let lines: Vec<&str> = md.split('\n').collect();
    let mut out = Numbering::default();
    let mut heads = [0i64; 7];
    let mut seen = false;
    let mut counts: HashMap<String, usize> = HashMap::from([
        ("fig".to_string(), 0),
        ("tbl".to_string(), 0),
        ("eq".to_string(), 0),
    ]);
    for (_, e) in envs {
        if let Some(ref c) = e.counter
            && !c.is_empty()
        {
            counts.insert(c.clone(), 0);
        }
    }

    let top_number = |heads: &[i64; 7], appendix: bool| -> String {
        if appendix {
            char::from_u32(('A' as i64 + heads[1] - 1) as u32)
                .unwrap()
                .to_string()
        } else {
            (heads[1] + start - 1).to_string()
        }
    };

    let fmt = |n: usize, heads: &[i64; 7], seen: bool, appendix: bool| -> String {
        let sec_part = if mode != "section" {
            None
        } else if seen {
            Some(top_number(heads, appendix))
        } else {
            section.map(|s| s.to_string())
        };
        if let Some(s) = sec_part
            && !s.is_empty()
        {
            return format!("{s}.{n}");
        }
        if appendix && mode != "section" {
            format!("A{n}")
        } else {
            n.to_string()
        }
    };

    let mut in_math = false;
    for (i, line) in lines_outside_code(md) {
        let s = crate::linemap::strip_leading_inline_mark(line.trim());
        if !in_math
            && let Some(rest) = s.strip_prefix("$$")
        {
            if rest.contains("$$") {
                let lab = EQ_END
                    .captures(s)
                    .and_then(|m| label_in(m.name("attr").map(|a| a.as_str()), Some("eq")));
                if let Some(lab) = lab {
                    let c = counts.get_mut("eq").unwrap();
                    *c += 1;
                    out.items.push(Item {
                        kind: "eq".to_string(),
                        label: Some(lab),
                        number: fmt(*c, &heads, seen, appendix),
                        line: i,
                        appendix,
                        level: 0,
                        external: false,
                        word: String::new(),
                        title: String::new(),
                    });
                }
                continue;
            }
            in_math = true;
            continue;
        }
        if in_math {
            if s.contains("$$") {
                in_math = false;
                let lab = EQ_END
                    .captures(s)
                    .and_then(|m| label_in(m.name("attr").map(|a| a.as_str()), Some("eq")));
                if let Some(lab) = lab {
                    let c = counts.get_mut("eq").unwrap();
                    *c += 1;
                    out.items.push(Item {
                        kind: "eq".to_string(),
                        label: Some(lab),
                        number: fmt(*c, &heads, seen, appendix),
                        line: i,
                        appendix,
                        level: 0,
                        external: false,
                        word: String::new(),
                        title: String::new(),
                    });
                }
            }
            continue;
        }

        if line.starts_with('#')
            && let Some(m) = HEADING.captures(&line)
        {
            let depth = m.name("hash").unwrap().as_str().len() as isize - top as isize + 1;
            let attr = m.name("attr").map(|a| a.as_str());
            if depth == 1 && appendix_heading(attr) && !appendix {
                appendix = true;
                heads = [0; 7];
                if mode != "section" {
                    for v in counts.values_mut() {
                        *v = 0;
                    }
                }
            }
            if depth < 1 || unnumbered(attr) {
                continue;
            }
            let d_idx = depth as usize;
            heads[d_idx] += 1;
            for slot in &mut heads[d_idx + 1..7] {
                *slot = 0;
            }
            if d_idx == 1 {
                seen = true;
                if mode == "section" {
                    for v in counts.values_mut() {
                        *v = 0;
                    }
                }
            }
            let mut parts: Vec<String> = heads[1..=d_idx].iter().map(ToString::to_string).collect();
            parts[0] = top_number(&heads, appendix);
            out.items.push(Item {
                kind: "sec".to_string(),
                label: label_in(attr, Some("sec")),
                number: parts.join("."),
                line: i,
                appendix,
                level: d_idx,
                external: false,
                word: String::new(),
                title: String::new(),
            });
            continue;
        }

        if s.starts_with(":::")
            && let Some(m) = DIV_OPEN.captures(s)
        {
            let attr = div_attr(&m);
            if let Some(env) = theorem_env(&attr, envs)
                && let Some(ref counter) = env.counter
                && !counter.is_empty()
            {
                let c = counts.get_mut(counter).unwrap();
                *c += 1;
                out.items.push(Item {
                    kind: env.name.clone(),
                    label: label_in(Some(&attr), Some(&env.name)),
                    number: fmt(*c, &heads, seen, appendix),
                    line: i,
                    appendix,
                    level: 0,
                    external: false,
                    word: env.word.clone(),
                    title: attr_value(&attr, "title").unwrap_or_default(),
                });
            }
            continue;
        }

        if s.starts_with("![")
            && let Some(m) = IMAGE.captures(s)
        {
            let attr = m.name("attr").map(|a| a.as_str());
            let lab = label_in(attr, Some("fig"));
            if !m.name("alt").unwrap().as_str().trim().is_empty() || lab.is_some() {
                let c = counts.get_mut("fig").unwrap();
                *c += 1;
                out.items.push(Item {
                    kind: "fig".to_string(),
                    label: lab,
                    number: fmt(*c, &heads, seen, appendix),
                    line: i,
                    appendix,
                    level: 0,
                    external: false,
                    word: String::new(),
                    title: String::new(),
                });
            }
            continue;
        }

        if (s.starts_with(':') || s.starts_with("Table:"))
            && let Some(m) = TABLE_CAPTION.captures(s)
        {
            let attr = m.name("attr").map(|a| a.as_str());
            let lab = label_in(attr, Some("tbl"));
            let real = is_table_neighbour(&lines, i, -1) || is_table_neighbour(&lines, i, 1);
            if !real && lab.is_none() {
                continue;
            }
            let c = counts.get_mut("tbl").unwrap();
            *c += 1;
            out.items.push(Item {
                kind: "tbl".to_string(),
                label: lab,
                number: fmt(*c, &heads, seen, appendix),
                line: i,
                appendix,
                level: 0,
                external: !real,
                word: String::new(),
                title: String::new(),
            });
        }
    }
    out
}

/// First 8 lowercase hex digits of the SHA-1 digest of `data` (FIPS 180-4).
fn sha1_hex8(data: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..20 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..40 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..60 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    format!("{h0:08x}")
}

/// Assign internal deterministic labels to unlabeled figures, tables, and numbered blocks.
pub fn autolabel(md: &str, envs: Option<&[(String, Env)]>) -> String {
    let envs = envs.unwrap_or(&THEOREM_DEFAULT);
    let raw_lines: Vec<&str> = md.split('\n').collect();
    let mut lines: Vec<std::borrow::Cow<'_, str>> =
        raw_lines.iter().map(|&l| std::borrow::Cow::Borrowed(l)).collect();
    let mut changed = false;
    let mut seen: HashMap<(String, String), usize> = HashMap::new();

    let mut make_name = |kind: &str, line: &str| -> String {
        let clean = crate::linemap::strip_inline_marks(line);
        let h = sha1_hex8(clean.trim().as_bytes());
        let entry = seen.entry((kind.to_string(), h.clone())).or_insert(0);
        *entry += 1;
        let n = *entry;
        if n > 1 {
            format!("{kind}-{AUTO_LABEL}-{h}-{n}")
        } else {
            format!("{kind}-{AUTO_LABEL}-{h}")
        }
    };

    let with_label = |line: &str, attr: Option<&str>, label: &str| -> String {
        match attr {
            None => format!("{}{{#{label}}}", line.trim_end()),
            Some(a) => {
                let pat = format!("{{{a}}}");
                let rep = if a.trim().is_empty() {
                    format!("{{#{label}}}")
                } else {
                    format!("{{#{label} {a}}}")
                };
                line.replacen(&pat, &rep, 1)
            }
        }
    };

    for (i, line) in lines_outside_code(md) {
        let s = line.trim();
        if s.starts_with(":::")
            && let Some(m) = DIV_OPEN.captures(s)
        {
            let attr = div_attr(&m);
            if let Some(env) = theorem_env(&attr, envs)
                && env.counter.as_deref().is_some_and(|c| !c.is_empty())
                && label_in(Some(&attr), Some(&env.name)).is_none()
            {
                let lab = make_name(&env.name, &line);
                if let Some(a) = m.name("attr") {
                    lines[i] = std::borrow::Cow::Owned(with_label(&line, Some(a.as_str()), &lab));
                } else {
                    let bare = m.name("bare").unwrap().as_str();
                    lines[i] = std::borrow::Cow::Owned(line.replacen(bare, &format!("{{.{bare} #{lab}}}"), 1));
                }
                changed = true;
            }
            continue;
        }
        if s.starts_with("![")
            && let Some(m) = IMAGE.captures(s)
        {
            let attr = m.name("attr").map(|a| a.as_str());
            if !m.name("alt").unwrap().as_str().trim().is_empty()
                && label_in(attr, Some("fig")).is_none()
            {
                let lab = make_name("fig", &line);
                lines[i] = std::borrow::Cow::Owned(with_label(&line, attr, &lab));
                changed = true;
            }
            continue;
        }
        if (s.starts_with(':') || s.starts_with("Table:"))
            && let Some(m) = TABLE_CAPTION.captures(s)
        {
            let attr = m.name("attr").map(|a| a.as_str());
            if label_in(attr, Some("tbl")).is_none()
                && (is_table_neighbour(&raw_lines, i, -1) || is_table_neighbour(&raw_lines, i, 1))
            {
                let lab = make_name("tbl", &line);
                lines[i] = std::borrow::Cow::Owned(with_label(&line, attr, &lab));
                changed = true;
            }
        }
    }
    if !changed {
        return md.to_string();
    }
    lines.join("\n")
}

/// The labels a text refers to (`@fig-x`, `[-@fig-x]`), wherever they stand (`REF.finditer`).
pub(crate) fn labels_referred_to(text: &str, kinds: &[&str]) -> std::collections::BTreeSet<String> {
    let ref_re = ref_pattern(Some(kinds));
    let mut out = std::collections::BTreeSet::new();
    let mut pos = 0;
    while let Some(caps) = ref_re.captures_at(text, pos) {
        let whole = caps.get(0).unwrap();
        if caps.name("blabel").is_none() && !valid_bare_ref_start(text, whole.start()) {
            pos = whole.start() + 1;
            continue;
        }
        if let Some(lab) = caps.name("blabel").or_else(|| caps.name("label")) {
            out.insert(lab.as_str().to_string());
        }
        pos = whole.end();
    }
    out
}

static INLINE_CODE_SIMPLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`[^`\n]*`").unwrap());
static RESTATE_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"#({NAME_PAT})")).unwrap());

/// Port of `octavo/crossref.py::references`: `(label, short, 0-based line)`.
pub(crate) fn references(md: &str, kinds: Option<&[&str]>) -> Vec<(String, bool, usize)> {
    let ref_re = ref_pattern(kinds);
    let mut out = Vec::new();
    for (i, line) in lines_outside_code(md) {
        let s = line.trim();
        if let Some(m) = DIV_OPEN.captures(s) {
            let attr = div_attr(&m);
            if div_classes(&attr).iter().any(|c| c == "restate") {
                if let Some(lab) = RESTATE_LABEL.captures(&attr) {
                    out.push((lab[1].to_string(), false, i));
                }
                continue;
            }
        }
        if !line.contains('@') {
            continue;
        }
        let cleaned = INLINE_CODE_SIMPLE.replace_all(&line, "");
        let mut pos = 0;
        while let Some(caps) = ref_re.captures_at(&cleaned, pos) {
            let whole = caps.get(0).unwrap();
            if caps.name("blabel").is_none() && !valid_bare_ref_start(&cleaned, whole.start()) {
                pos = whole.start() + 1;
                continue;
            }
            let lab = caps
                .name("blabel")
                .or_else(|| caps.name("label"))
                .unwrap()
                .as_str()
                .to_string();
            let short = caps.name("short").is_some();
            out.push((lab, short, i));
            pos = whole.end();
        }
    }
    out
}

/// Convert `$$ ... $$ {#eq-x}` to `\label{eq-x}` or a custom tag inside the display math.
pub fn label_equations(md: &str, mut tag_for: Option<&mut dyn FnMut(&str) -> String>) -> String {
    if !md.contains("$$") {
        return md.to_string();
    }
    let mut out = Vec::new();
    for line in md.split('\n') {
        let m = if line.contains("$$") && line.contains('{') {
            EQ_END.captures(line.trim_end())
        } else {
            None
        };
        let lab = m
            .as_ref()
            .and_then(|c| label_in(c.name("attr").map(|a| a.as_str()), Some("eq")));
        let Some(lab) = lab else {
            out.push(line.to_string());
            continue;
        };
        let inside = match tag_for.as_deref_mut() {
            Some(f) => format!(" \\qquad {} ", f(&lab)),
            None => format!(" \\label{{{lab}}} "),
        };
        let pre = m.unwrap().name("pre").unwrap().as_str();
        out.push(format!("{pre}{inside}$$"));
    }
    out.join("\n")
}

fn block_start(lines: &[&str], mut j: usize) -> usize {
    while j > 0 && !lines[j - 1].trim().is_empty() {
        j -= 1;
    }
    j
}

/// A figure or table note span: `(start_line, open_line, close_line, "fig" | "tbl")`.
pub type FigureNote = (usize, usize, usize, &'static str);

/// Find `::: {.figure-note}` divs following figures or tables, plus stray ones.
pub fn figure_notes(lines: &[&str]) -> (Vec<FigureNote>, Vec<usize>) {
    if !lines.iter().any(|l| l.contains(FIGURE_NOTE)) {
        return (Vec::new(), Vec::new());
    }
    let mut found = Vec::new();
    let mut stray = Vec::new();
    let text = lines.join("\n");
    let outside: HashSet<usize> = lines_outside_code(&text).into_iter().map(|(i, _)| i).collect();
    let mut i = 0;
    while i < lines.len() {
        if !outside.contains(&i) {
            i += 1;
            continue;
        }
        let Some(m) = DIV_OPEN.captures(lines[i].trim()) else {
            i += 1;
            continue;
        };
        let is_note = m.name("bare").is_some_and(|b| b.as_str() == FIGURE_NOTE)
            || div_classes(m.name("attr").map_or("", |a| a.as_str()))
                .iter()
                .any(|c| c == FIGURE_NOTE);
        if !is_note {
            i += 1;
            continue;
        }
        let mut depth = 1usize;
        let mut k = i + 1;
        while k < lines.len() {
            let st = lines[k].trim();
            if DIV_CLOSE.is_match(st) {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            } else if DIV_OPEN.is_match(st) {
                depth += 1;
            }
            k += 1;
        }
        let mut j = i as isize - 1;
        while j >= 0 && lines[j as usize].trim().is_empty() {
            j -= 1;
        }
        let mut start: Option<usize> = None;
        let mut kind: Option<&'static str> = None;
        let prev = if j >= 0 { lines[j as usize].trim() } else { "" };
        if j >= 0 && IMAGE.is_match(prev) {
            start = Some(j as usize);
            kind = Some("fig");
        } else if j >= 0 && (TABLE_CAPTION.is_match(prev) || TABLE_ROW.is_match(lines[j as usize]))
        {
            kind = Some("tbl");
            let mut st = block_start(lines, j as usize);
            let above = if st >= 2 && lines[st - 1].trim().is_empty() {
                Some(block_start(lines, st - 2))
            } else {
                None
            };
            if let Some(ab) = above
                && ((TABLE_CAPTION.is_match(lines[st].trim()) && TABLE_ROW.is_match(lines[ab]))
                    || (TABLE_ROW.is_match(lines[st])
                        && ab == st - 2
                        && TABLE_CAPTION.is_match(lines[ab].trim())))
            {
                st = ab;
            }
            start = Some(st);
        }
        match (start, kind) {
            (Some(st), Some(kd)) => found.push((st, i, k.min(lines.len() - 1), kd)),
            _ => stray.push(i),
        }
        i = k + 1;
    }
    (found, stray)
}

fn split_keep_matches<'a>(re: &Regex, text: &'a str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut last = 0;
    for m in re.find_iter(text) {
        parts.push(&text[last..m.start()]);
        parts.push(m.as_str());
        last = m.end();
    }
    parts.push(&text[last..]);
    parts
}

fn ref_replace_all(
    re: &Regex,
    text: &str,
    mut f: impl FnMut(&regex::Captures<'_>) -> String,
) -> String {
    if !text.contains('@') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut pos = 0;
    while let Some(caps) = re.captures_at(text, pos) {
        let m = caps.get(0).unwrap();
        if caps.name("blabel").is_none() && !valid_bare_ref_start(text, m.start()) {
            pos = m.start() + 1;
            continue;
        }
        out.push_str(&text[last..m.start()]);
        out.push_str(&f(&caps));
        last = m.end();
        pos = m.end();
    }
    out.push_str(&text[last..]);
    out
}

fn has_valid_ref(re: &Regex, text: &str) -> bool {
    if !text.contains('@') {
        return false;
    }
    let mut pos = 0;
    while let Some(caps) = re.captures_at(text, pos) {
        let m = caps.get(0).unwrap();
        if caps.name("blabel").is_some() || valid_bare_ref_start(text, m.start()) {
            return true;
        }
        pos = m.start() + 1;
    }
    false
}

/// Replace `@fig-x` / `[@fig-x]` / `[-@fig-x]` references outside code and comments via `fmt`.
pub fn replace_references(
    md: &str,
    known: &HashMap<String, Item>,
    mut fmt: impl FnMut(&Item, bool) -> String,
    report: Option<&mut Vec<Msg>>,
    kinds: Option<&[&str]>,
) -> String {
    if !md.contains('@') {
        return md.to_string();
    }
    let ref_re = ref_pattern(kinds);
    let mut missing: Vec<String> = Vec::new();
    let mut out: Vec<std::borrow::Cow<'_, str>> =
        md.split('\n').map(std::borrow::Cow::Borrowed).collect();
    let mut changed = false;
    for (i, line) in lines_outside_code(md) {
        if !has_valid_ref(&ref_re, &line) {
            continue;
        }
        let whole = out[i].as_ref();
        let mut rebuilt = String::with_capacity(whole.len());
        for p in split_keep_matches(&CODE_OR_COMMENT, whole) {
            if p.starts_with('`') || p.starts_with("<!--") {
                rebuilt.push_str(p);
            } else {
                let replaced = ref_replace_all(&ref_re, p, |m| {
                    let lab = m
                        .name("blabel")
                        .or_else(|| m.name("label"))
                        .unwrap()
                        .as_str();
                    match known.get(lab) {
                        None => {
                            if !missing.iter().any(|x| x == lab) {
                                missing.push(lab.to_string());
                            }
                            "??".to_string()
                        }
                        Some(item) => fmt(item, m.name("short").is_some()),
                    }
                });
                rebuilt.push_str(&replaced);
            }
        }
        out[i] = std::borrow::Cow::Owned(rebuilt);
        changed = true;
    }
    if !missing.is_empty()
        && let Some(rep) = report
    {
        let names = missing
            .iter()
            .map(|x| format!("@{x}"))
            .collect::<Vec<_>>()
            .join(", ");
        rep.push(Msg::new(
            Some("crossref"),
            "no such {n|label|labels}: {names} (written as ??)",
            [("n", json!(missing.len())), ("names", json!(names))],
        ));
    }
    if !changed {
        return md.to_string();
    }
    out.join("\n")
}

/// Reference words for Japanese and English (`crossref.words`).
pub fn words(lang: &str, key: &str) -> &'static str {
    if lang == "ja" {
        match key {
            "fig" => "図{n}",
            "tbl" => "表{n}",
            "eq" => "式{n}",
            "sec" => "第{n}節",
            "app" => "付録{n}",
            _ => "{n}",
        }
    } else {
        match key {
            "fig" => "Figure {n}",
            "tbl" => "Table {n}",
            "eq" => "Equation {n}",
            "sec" => "Section {n}",
            "app" => "Appendix {n}",
            _ => "{n}",
        }
    }
}

/// Textual cross-reference when the target is outside this output or in speaker notes.
pub fn text_of(item: &Item, lang: &str, short: bool) -> String {
    let n = if item.kind == "eq" {
        format!("({})", item.number)
    } else {
        item.number.clone()
    };
    if short {
        return n;
    }
    if !item.word.is_empty() {
        return if lang == "ja" {
            format!("{}{n}", item.word)
        } else {
            format!("{} {n}", item.word)
        };
    }
    let key = if item.kind == "sec" && item.appendix {
        "app"
    } else {
        item.kind.as_str()
    };
    words(lang, key).replace("{n}", &n)
}

#[cfg(test)]
pub(crate) fn parse_envs(v: &serde_json::Value) -> Vec<(String, Env)> {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, val)| {
            (
                k.clone(),
                serde_json::from_value::<Env>(val.clone()).unwrap(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::cases::{answer, check, s};
    use serde_json::json;

    #[test]
    fn kinds_of_as_python() {
        check("crossref.kinds_of", |r| {
            let envs = r["args"]
                .get("envs")
                .filter(|v| !v.is_null())
                .map(parse_envs);
            json!(kinds_of(envs.as_deref()))
        });
    }

    #[test]
    fn top_level_as_python() {
        check("crossref.top_level", |r| json!(top_level(s(r, "md"))));
    }

    #[test]
    fn number_as_python() {
        check("crossref.number", |r| {
            let args = &r["args"];
            let mode = args
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("section");
            let appendix = args
                .get("appendix")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let top = args
                .get("top")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            let section = args.get("section").and_then(|v| v.as_i64());
            let start = args.get("start").and_then(|v| v.as_i64()).unwrap_or(1);
            let envs = args.get("envs").filter(|v| !v.is_null()).map(parse_envs);
            json!(number(
                s(r, "md"),
                mode,
                appendix,
                top,
                section,
                start,
                envs.as_deref()
            ))
        });
    }

    #[test]
    fn autolabel_as_python() {
        check("crossref.autolabel", |r| {
            let envs = r["args"]
                .get("envs")
                .filter(|v| !v.is_null())
                .map(parse_envs);
            json!(autolabel(s(r, "md"), envs.as_deref()))
        });
    }

    #[test]
    fn label_equations_as_python() {
        check("crossref.label_equations", |r| {
            let has_cb = r["args"].get("tag_for").is_some_and(|v| !v.is_null());
            if has_cb {
                let mut cb = |lab: &str| {
                    answer(r, "tag_for", &json!([lab]))
                        .as_str()
                        .unwrap()
                        .to_string()
                };
                json!(label_equations(s(r, "md"), Some(&mut cb)))
            } else {
                json!(label_equations(s(r, "md"), None))
            }
        });
    }

    #[test]
    fn figure_notes_as_python() {
        check("crossref.figure_notes", |r| {
            let lines: Vec<&str> = r["args"]["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            let (found, stray) = figure_notes(&lines);
            json!([found, stray])
        });
    }

    #[test]
    fn replace_references_as_python() {
        check("crossref.replace_references", |r| {
            let known: HashMap<String, Item> =
                serde_json::from_value(r["args"]["known"].clone()).unwrap();
            let kinds: Option<Vec<&str>> = r["args"]
                .get("kinds")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(|x| x.as_str().unwrap()).collect());
            let res = replace_references(
                s(r, "md"),
                &known,
                |item, short| {
                    answer(r, "fmt", &json!([item, short]))
                        .as_str()
                        .unwrap()
                        .to_string()
                },
                None,
                kinds.as_deref(),
            );
            json!(res)
        });
    }

    #[test]
    fn theorem_envs_as_python() {
        check("crossref.theorem_envs", |r| {
            let args = &r["args"];
            let cfg = args
                .get("cfg")
                .filter(|v| !v.is_null())
                .map(|c| c.get("__config__").unwrap_or(c));
            let lang = args
                .get("lang")
                .and_then(|v| v.as_str())
                .or_else(|| cfg.and_then(|c| c.get("lang")).and_then(|v| v.as_str()))
                .unwrap_or("ja");
            let cfg_envs = cfg
                .and_then(|c| c.get("theorem_envs"))
                .and_then(|v| v.as_object());
            let got = theorem_envs(cfg_envs, lang).unwrap();
            let map: serde_json::Map<String, serde_json::Value> =
                got.into_iter().map(|(k, v)| (k, json!(v))).collect();
            serde_json::Value::Object(map)
        });
    }

    #[test]
    fn references_as_python() {
        check("crossref.references", |r| {
            let kinds: Option<Vec<&str>> = r["args"]
                .get("kinds")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(|x| x.as_str().unwrap()).collect());
            json!(references(s(r, "md"), kinds.as_deref()))
        });
    }

    #[test]
    fn text_of_as_python() {
        check("crossref.text_of", |r| {
            let args = &r["args"];
            let item: Item = serde_json::from_value(args["item"].clone()).unwrap();
            let short = args.get("short").and_then(|v| v.as_bool()).unwrap_or(false);
            json!(text_of(&item, s(r, "lang"), short))
        });
    }

    #[test]
    fn figure_notes_match_figure_table_and_stray() {
        let src = "\
![T[^a]](x.png){#fig-a}

::: {.figure-note}
src
:::

| a |
|---|
| 1 |

: Cap {#tbl-b}

::: figure-note
n
:::

text

::: {.figure-note}
stray
:::";
        let lines: Vec<&str> = src.split('\n').collect();
        let (found, stray) = figure_notes(&lines);
        let pairs: Vec<(usize, &str)> = found.iter().map(|(a, _, _, k)| (*a, *k)).collect();
        assert_eq!(pairs, vec![(0, "fig"), (6, "tbl")]);
        assert_eq!(stray.len(), 1);
        let cap = IMAGE.captures(lines[0]).unwrap();
        assert_eq!(cap.name("alt").unwrap().as_str(), "T[^a]");
    }
}
