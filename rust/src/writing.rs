//! Writing rules and phrase banks: finding the packs, choosing and layering them for a
//! manuscript, checking them, and the lines a rule's `Flag:` matches. The commands are in
//! `writing_cmd.rs`; `octavo check` (`audit.rs`), `outline` and `revise` read this too.
//!
//! The rules' regular expressions are Python's (`pyre.rs`). A pack that names a version (`name@ref`) is
//! read from git and written out to `~/.cache/octavo/writing/`, the same folder the Python CLI uses.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::build::templates;
use crate::cli_json::{read_text_universal, slot_map, tr, tr_pairs, tr_slots};
use crate::cmdkit::{chars, git, path_text, py_path, say, stem, text_of};
use crate::config::{self, Config, Document};
use crate::paragraphs::{self, EntryFields};
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_str, py_strip};
use crate::pyre::{PY_WORD, PyRe, PyReError};

/// `Err`: why the command is refused.
pub(crate) type Res<T> = Result<T, String>;

const KINDS: [&str; 2] = ["rules", "phrases"];
const LOCAL: &str = "local";

const SECTIONS: &[(&str, &[&str])] = &[
    ("abstract", &["abstract", "要旨", "概要"]),
    (
        "introduction",
        &["introduction", "overview", "はじめに", "序論", "問題の所在"],
    ),
    (
        "literature",
        &[
            "literature",
            "previous research",
            "prior research",
            "existing research",
            "related work",
            "background",
            "先行研究",
        ],
    ),
    (
        "theory",
        &["theor", "hypothes", "argument", "framework", "expectation", "理論", "仮説"],
    ),
    (
        "design",
        &[
            "data",
            "method",
            "research design",
            "empirical strategy",
            "identification",
            "measure",
            "variable",
            "estimation",
            "sample",
            "case selection",
            "design",
            "データ",
            "方法",
            "手法",
            "リサーチデザイン",
            "分析の枠組み",
        ],
    ),
    (
        "results",
        &["result", "finding", "analysis", "estimate", "evidence", "結果", "分析"],
    ),
    (
        "discussion",
        &[
            "discussion",
            "robustness",
            "sensitivity",
            "limitation",
            "mechanism",
            "考察",
            "頑健性",
            "限界",
        ],
    ),
    (
        "conclusion",
        &["conclu", "implication", "おわりに", "結論", "結び"],
    ),
    ("appendix", &["appendix", "supplement", "付録"]),
];

const STAGES: &[&str] = &["draft", "revise", "lookup"];
const SCOPES: &[&str] = &[
    "sentence",
    "paragraph",
    "first-sentence",
    "last-sentence",
    "section",
    "document",
];

static SLUG_NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("[^{PY_WORD}]+")).unwrap());
static FENCE_SIMPLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:```|~~~)").unwrap());
static FENCE_RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(```+|~~~+)").unwrap());
static H2_ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^##\s+(.+?)\s*#*\s*$").unwrap());
static FLAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:Flag|検出)\s*[:：]\s*(.+?)\s*$").unwrap());
static ENTRY_FIELD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(Id|ID|Alias|別名|Stage|段階|Section|節|Scope|範囲|Replaces|置き換え|Count|数える|Good|良い例|Bad|悪い例)\s*[:：]\s*(.*?)\s*$",
    )
    .unwrap()
});
static COUNT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<pat>.+?)\s+per\s+(?P<unit>sentence|paragraph|section)\s*(?P<op>>=|>|≥)\s*(?P<n>\d+)\s*$")
        .unwrap()
});
static EXAMPLE_LEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:>\s?|[-*+]\s+)").unwrap());
static EXAMPLE_CONT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]\s+|>)").unwrap());
static PIN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?P<name>[^@\s]+)@(?P<ref>[^@\s]+)$").unwrap());
static HEADING_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.+?)\s*$").unwrap());
static HEADING_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#{1,6}\s").unwrap());
static HEADING_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\{{[^}}]*#(?:sec-)?([{PY_WORD}-]+)[^}}]*\}}\s*$")).unwrap());
static HEADING_ATTR_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\{[^}]*\}\s*$").unwrap());
static HEADING_APPENDIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{[^}]*\.appendix\b").unwrap());
static NOT_TEXT_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(&format!(
        r"<!--.*?-->|`+[^`
]+`+|\{{\{{.*?\}}\}}|\[[^\]
]*@[^\]
]*\]|(?<![{PY_WORD}.])-?@[{PY_WORD}:.#$%&+?<>~/-]+|\{{[^}}
]*\}}|(?<=\])\([^)
]*\)"
    ))
    .unwrap()
});
fn user_dir() -> Option<PathBuf> {
    templates::user_templates_dir()
        .and_then(|p| p.parent().map(|d| d.join("writing")))
}

fn bases(root: &Path) -> Vec<(&'static str, PathBuf)> {
    let mut out = Vec::new();
    if let Some(u) = user_dir() {
        out.push(("user", u));
    }
    out.push(("project", root.join("writing")));
    out.push(("project", root.join("notes").join("writing")));
    out
}

fn as_list(v: Option<&Value>) -> Vec<String> {
    let Some(v) = v else {
        return Vec::new();
    };
    match v {
        Value::Null => Vec::new(),
        Value::String(s) => {
            let mut trimmed = py_strip(s);
            if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
                trimmed = &trimmed[1..trimmed.len() - 1];
            }
            trimmed
                .split([',', ';'])
                .filter_map(|part| {
                    let s = py_strip(part);
                    if s.is_empty() {
                        None
                    } else {
                        Some(s.trim_matches(['"', '\'']).to_string())
                    }
                })
                .collect()
        }
        Value::Array(arr) => arr
            .iter()
            .filter_map(|x| {
                let s = py_strip(&py_str(x)).to_string();
                if s.is_empty() { None } else { Some(s) }
            })
            .collect(),
        other => {
            let s = py_strip(&py_str(other)).to_string();
            if s.is_empty() { Vec::new() } else { vec![s] }
        }
    }
}

fn slug(title: &str) -> String {
    let lower = py_strip(title).to_lowercase();
    let replaced = SLUG_NON_WORD.replace_all(&lower, "-");
    let trimmed = replaced.trim_matches('-');
    if trimmed.is_empty() {
        "entry".to_string()
    } else {
        trimmed.to_string()
    }
}

fn split_entries(body: &str) -> (String, Vec<(String, String, usize)>) {
    let mut head: Vec<&str> = Vec::new();
    let mut entries: Vec<(String, Vec<&str>, usize)> = Vec::new();
    let mut fence = false;
    for (i, line) in body.split('\n').enumerate() {
        if FENCE_SIMPLE.is_match(line) {
            fence = !fence;
        }
        let m = if fence { None } else { H2_ENTRY.captures(line) };
        if let Some(caps) = m
            && !line.starts_with("###")
        {
            entries.push((caps[1].to_string(), vec![line], i));
        } else if let Some(cur) = entries.last_mut() {
            cur.1.push(line);
        } else {
            head.push(line);
        }
    }
    let head_s = py_strip(&head.join("\n")).to_string();
    let out = entries
        .into_iter()
        .map(|(t, ls, ln)| {
            let joined = ls.join("\n");
            let rstripped = joined.trim_end_matches(char::is_whitespace).to_string();
            (t, rstripped, ln)
        })
        .collect();
    (head_s, out)
}

fn unquote_backticks(src: &str) -> String {
    let s = py_strip(src);
    if s.chars().count() > 2 && s.starts_with('`') && s.ends_with('`') {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn example_text(text: &str) -> String {
    let stripped = EXAMPLE_LEAD.replace(text, "");
    let s = py_strip(&stripped);
    let chars: Vec<char> = s.chars().collect();
    if chars.len() > 1
        && matches!(chars[0], '"' | '“' | '「' | '\'')
        && matches!(chars[chars.len() - 1], '"' | '”' | '」' | '\'')
    {
        let inner: String = chars[1..chars.len() - 1].iter().collect();
        py_strip(&inner).to_string()
    } else {
        s.to_string()
    }
}

fn field_key(raw: &str) -> Option<&'static str> {
    let key = if raw.is_ascii() {
        raw.to_ascii_lowercase()
    } else {
        raw.to_string()
    };
    match key.as_str() {
        "id" => Some("id"),
        "alias" | "別名" => Some("alias"),
        "stage" | "段階" => Some("stage"),
        "section" | "節" => Some("section"),
        "scope" | "範囲" => Some("scope"),
        "replaces" | "置き換え" => Some("replaces"),
        "count" | "数える" => Some("count"),
        "good" | "良い例" => Some("good"),
        "bad" | "悪い例" => Some("bad"),
        _ => None,
    }
}

fn normalize_stage(raw: &str) -> String {
    let v = py_strip(raw).to_lowercase();
    match v.as_str() {
        "both" | "執筆" => "draft".to_string(),
        "推敲" => "revise".to_string(),
        "参照" => "lookup".to_string(),
        _ => v,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CountSpec {
    pub pattern: String,
    pub unit: String,
    pub over: i64,
}

#[derive(Debug, Clone)]
struct EntryMeta {
    id: String,
    aliases: Vec<String>,
    stage: String,
    section: Vec<String>,
    scope: String,
    replaces: Vec<String>,
    counts: Vec<CountSpec>,
    good: Vec<String>,
    bad: Vec<String>,
    flags: Vec<String>,
    problems: Vec<String>,
}

fn entry_meta(block: &str, lang: &str) -> Res<EntryMeta> {
    let mut out = EntryMeta {
        id: String::new(),
        aliases: Vec::new(),
        stage: String::new(),
        section: Vec::new(),
        scope: String::new(),
        replaces: Vec::new(),
        counts: Vec::new(),
        good: Vec::new(),
        bad: Vec::new(),
        flags: Vec::new(),
        problems: Vec::new(),
    };
    let mut fence = false;
    let mut collecting: Option<&'static str> = None;
    for ln in block.split('\n').skip(1) {
        if FENCE_SIMPLE.is_match(ln) {
            fence = !fence;
            collecting = None;
            continue;
        }
        if fence {
            continue;
        }
        if let Some(m) = FLAG_RE.captures(ln) {
            out.flags.push(unquote_backticks(&m[1]));
            collecting = None;
            continue;
        }
        if let Some(m) = ENTRY_FIELD_RE.captures(ln)
            && let Some(key) = field_key(&m[1])
        {
            let value = &m[2];
            collecting = None;
            match key {
                "id" => {
                    out.id = if value.is_empty() {
                        String::new()
                    } else {
                        slug(value)
                    };
                }
                "alias" => {
                    for x in as_list(Some(&Value::String(value.to_string()))) {
                        out.aliases.push(slug(&x));
                    }
                }
                "stage" => {
                    let v = normalize_stage(value);
                    if STAGES.contains(&v.as_str()) {
                        out.stage = v;
                    } else {
                        out.problems.push(tr_slots(
                            "unknown Stage {value} (stages: {names})",
                            lang,
                            &slot_map(&[
                                ("value", Value::String(value.to_string())),
                                ("names", Value::String(STAGES.join(", "))),
                            ]),
                        ));
                    }
                }
                "section" => {
                    out.section = as_list(Some(&Value::String(value.to_string())));
                }
                "scope" => {
                    let v = py_strip(value).to_lowercase();
                    if SCOPES.contains(&v.as_str()) {
                        out.scope = v;
                    } else {
                        out.problems.push(tr_slots(
                            "unknown Scope {value} (scopes: {names})",
                            lang,
                            &slot_map(&[
                                ("value", Value::String(value.to_string())),
                                ("names", Value::String(SCOPES.join(", "))),
                            ]),
                        ));
                    }
                }
                "replaces" => {
                    out.replaces
                        .extend(as_list(Some(&Value::String(value.to_string()))));
                }
                "count" => {
                    if let Some(c) = COUNT_RE.captures(value) {
                        let n: i64 = c["n"].parse().map_err(|_| "a Count whose number this octavo does not read")?;
                        out.counts.push(CountSpec {
                            pattern: unquote_backticks(&c["pat"]),
                            unit: c["unit"].to_string(),
                            over: if &c["op"] == ">" { n } else { n - 1 },
                        });
                    } else {
                        out.problems.push(tr_slots(
                            "Count should read \"<pattern> per paragraph > N\" (sentence, paragraph or section): {value}",
                            lang,
                            &slot_map(&[("value", Value::String(value.to_string()))]),
                        ));
                    }
                }
                "good" | "bad" => {
                    if !value.is_empty() {
                        if key == "good" {
                            out.good.push(example_text(value));
                        } else {
                            out.bad.push(example_text(value));
                        }
                    } else {
                        collecting = Some(key);
                    }
                }
                _ => {}
            }
            continue;
        }
        if let Some(which) = collecting
            && EXAMPLE_CONT.is_match(ln)
        {
            if which == "good" {
                out.good.push(example_text(ln));
            } else {
                out.bad.push(example_text(ln));
            }
        } else if !py_strip(ln).is_empty() {
            collecting = None;
        }
    }
    Ok(out)
}

/// An entry (`## …`) as the AI reads it: without the lines only Octavo reads.
fn for_reader(block: &str) -> String {
    let mut keep = Vec::new();
    let mut fence = false;
    for ln in block.split('\n') {
        if FENCE_SIMPLE.is_match(ln) {
            fence = !fence;
        }
        let ours = |ln: &str| {
            FLAG_RE.is_match(ln)
                || ENTRY_FIELD_RE.captures(ln).is_some_and(|m| !matches!(field_key(&m[1]), Some("good" | "bad")))
        };
        if fence || !ours(ln) {
            keep.push(ln);
        }
    }
    keep.join("\n").trim_end_matches(is_py_ws).to_string()
}

/// The same with the rule's id under its heading, for the AI to name it by.
pub(crate) fn entry_text(block: &str, id: Option<&str>) -> String {
    let text = for_reader(block);
    let Some(id) = id else {
        return text;
    };
    match text.split_once('\n') {
        Some((head, rest)) if !rest.is_empty() => format!("{head}\n<!-- rule: {id} -->\n{rest}"),
        Some((head, _)) => format!("{head}\n<!-- rule: {id} -->"),
        None => format!("{text}\n<!-- rule: {id} -->"),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub title: String,
    pub slug: String,
    pub line: usize,
    pub aliases: Vec<String>,
    pub stage: String,
    pub scope: String,
    pub sections: Vec<String>,
    pub replaces: Vec<String>,
    pub flags: Vec<String>,
    pub counts: Vec<CountSpec>,
    pub good: Vec<String>,
    pub bad: Vec<String>,
    pub problems: Vec<String>,
    /// The entry as written, from its heading on.
    pub block: String,
    // what select() fills in
    pub id: String,
    pub off: bool,
    pub skipped: Option<&'static str>,
    pub fields: Option<EntryFields>,
    pub replaced_by: Option<String>,
    pub triggered: bool,
    pub picked: Option<bool>,
}

#[derive(Debug, Clone)]
pub(crate) struct PackFile {
    pub path: PathBuf,
    pub title: String,
    pub lang: String,
    pub applies: Vec<String>,
    pub section: Vec<String>,
    /// `entries: sentences`: the entries are the sentences of one paragraph, not kinds of paragraph.
    pub sentences: bool,
    pub items: Vec<Item>,
    /// What stands before the first entry.
    pub head: String,
    // what select() fills in
    pub pack: String,
    pub kind: &'static str,
    pub place: &'static str,
    pub id: String,
    pub used: bool,
    pub skipped: Option<&'static str>,
    pub excluded: Option<&'static str>,
}

/// A front matter value that is text; `None` when it is not there.
fn meta_text(meta: &Map<String, Value>, key: &str) -> Res<String> {
    match meta.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("a list for `{key}` in a writing pack")),
    }
}

/// The same, but anything else counts as nothing: it could be none of the words asked for.
fn meta_word(meta: &Map<String, Value>, key: &str) -> String {
    py_strip(meta.get(key).and_then(Value::as_str).unwrap_or("")).to_lowercase()
}

fn or_all(list: Vec<String>) -> Vec<String> {
    if list.is_empty() { vec!["all".to_string()] } else { list }
}

pub(crate) fn describe(path: &Path, lang: &str) -> Res<PackFile> {
    let text = read_text_universal(path)?;
    let (meta, body) = md::split_front_matter(&text);
    let offset = text[..text.len() - body.len()].matches('\n').count();
    let (head, entries) = split_entries(&body);

    let fstage = Some(normalize_stage(&meta_word(&meta, "stage")))
        .filter(|s| STAGES.contains(&s.as_str()))
        .unwrap_or_else(|| "draft".to_string());
    let fscope = Some(meta_word(&meta, "scope"))
        .filter(|s| SCOPES.contains(&s.as_str()))
        .unwrap_or_else(|| "sentence".to_string());
    let fsections = or_all(as_list(meta.get("section")));

    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut items = Vec::with_capacity(entries.len());
    for (title, block, line) in entries {
        let mut em = entry_meta(&block, lang)?;
        let made = slug(&title);
        let mut s = if em.id.is_empty() { made.clone() } else { em.id.clone() };
        let times = seen.entry(s.clone()).or_insert(0);
        *times += 1;
        if *times > 1 {
            if !em.id.is_empty() {
                em.problems.push(say("Id {id} is used twice in this file", lang, [("id", em.id.clone().into())]));
            }
            s = format!("{s}-{times}");
        }
        let mut aliases: Vec<String> = Vec::new();
        let old_name = (!em.id.is_empty() && made != s).then_some(made);
        for a in em.aliases.into_iter().chain(old_name) {
            if a != s && !aliases.contains(&a) {
                aliases.push(a);
            }
        }
        items.push(Item {
            title,
            slug: s,
            line: offset + line + 1,
            aliases,
            stage: if em.stage.is_empty() { fstage.clone() } else { em.stage },
            scope: if em.scope.is_empty() { fscope.clone() } else { em.scope },
            sections: if em.section.is_empty() { fsections.clone() } else { em.section },
            replaces: em.replaces,
            flags: em.flags,
            counts: em.counts,
            good: em.good,
            bad: em.bad,
            problems: em.problems,
            block,
            id: String::new(),
            off: false,
            skipped: None,
            fields: None,
            replaced_by: None,
            triggered: false,
            picked: None,
        });
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let title = meta_text(&meta, "title")?;
    Ok(PackFile {
        path: path.to_path_buf(),
        title: if title.is_empty() { stem(&name).to_string() } else { title },
        lang: meta_text(&meta, "lang")?,
        applies: or_all(as_list(meta.get("applies"))),
        section: fsections,
        sentences: meta_word(&meta, "entries") == "sentences",
        items,
        head,
        pack: String::new(),
        kind: "",
        place: "",
        id: String::new(),
        used: false,
        skipped: None,
        excluded: None,
    })
}

// ---------------------------------------------------------------- versions of a pack

/// `writing: ["name@ref"]`: the names, and the version of each that has one.
pub(crate) type Pins = Vec<(String, String)>;

fn pin_of<'a>(pins: &'a Pins, name: &str) -> Option<&'a str> {
    pins.iter().find(|(n, _)| n == name).map(|(_, r)| r.as_str())
}

pub(crate) fn split_pins(wanted: Option<&Value>) -> (Option<Vec<String>>, Pins) {
    let Some(v) = wanted.filter(|v| !v.is_null()) else {
        return (None, Vec::new());
    };
    let mut names = Vec::new();
    let mut pins: Pins = Vec::new();
    for x in as_list(Some(v)) {
        if let Some(m) = PIN_RE.captures(&x) {
            let name = m["name"].to_string();
            if pin_of(&pins, &name).is_none() {
                pins.push((name.clone(), m["ref"].to_string()));
            }
            names.push(name);
        } else {
            names.push(x);
        }
    }
    (Some(names), pins)
}

/// The git repository `d` is in, and where in it; `None` without git or outside a repository.
fn repo(d: &Path) -> Res<Option<(PathBuf, String)>> {
    if crate::analysis::which("git").is_none() {
        return Ok(None);
    }
    let d = config::py_resolve(d).map_err(|_| "a folder that cannot be resolved")?;
    let r = git(&d, &["rev-parse", "--show-toplevel"])?;
    let top = text_of(&r.stdout);
    let top = py_strip(&top);
    if !r.status.success() || top.is_empty() {
        return Ok(None);
    }
    let top = config::py_resolve(Path::new(top)).map_err(|_| "a folder that cannot be resolved")?;
    let Ok(rel) = d.strip_prefix(&top) else {
        return Ok(None);
    };
    let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    Ok(Some((top, rel)))
}

/// The versions of a pack: its tags `name@…`, oldest first.
fn versions(d: &Path, name: &str) -> Res<Vec<String>> {
    let Some((top, _)) = repo(d)? else {
        return Ok(Vec::new());
    };
    let r = git(&top, &["tag", "--list", &format!("{name}@*"), "--sort=version:refname"])?;
    if !r.status.success() {
        return Ok(Vec::new());
    }
    Ok(text_of(&r.stdout)
        .split(is_py_ws)
        .filter_map(|x| x.split_once('@').map(|(_, v)| v.to_string()))
        .collect())
}

/// The files of a pack in its folder at one version (`pack.md`, `rules/*.md`, `phrases/*.md`).
fn is_pack_file(rel: &str) -> bool {
    rel == "pack.md"
        || KINDS.iter().any(|k| {
            rel.strip_prefix(k)
                .and_then(|r| r.strip_prefix('/'))
                .and_then(|r| r.strip_suffix(".md"))
                .is_some_and(|name| !name.is_empty() && !name.contains('/'))
        })
}

/// The pack in folder `d` at version `at`: where it was written out, and its commit.
fn pinned(d: &Path, name: &str, at: &str) -> Res<Option<(PathBuf, String)>> {
    let Some((top, rel)) = repo(d)? else {
        return Ok(None);
    };
    let mut sha = None;
    for name in [format!("{name}@{at}"), at.to_string()] {
        let r = git(&top, &["rev-parse", "--verify", "--quiet", &format!("{name}^{{commit}}")])?;
        let out = text_of(&r.stdout);
        if r.status.success() && !py_strip(&out).is_empty() {
            sha = Some(py_strip(&out).to_string());
            break;
        }
    }
    let Some(sha) = sha else {
        return Ok(None);
    };
    let home = templates::cache_base_dir().join("writing");
    let dest = home.join(format!("{name}-{sha}"));
    if dest.join(".complete").is_file() {
        return Ok(Some((dest, sha)));
    }
    let folder = if rel.is_empty() { "." } else { rel.as_str() };
    let r = git(&top, &["ls-tree", "-r", "-z", "--name-only", &sha, "--", folder])?;
    if !r.status.success() {
        return Ok(None);
    }
    let listed = String::from_utf8_lossy(&r.stdout).into_owned();
    let inside: Vec<(&str, &str)> = listed
        .split('\0')
        .filter_map(|p| {
            let q = if rel.is_empty() { p } else { p.strip_prefix(rel.as_str())?.strip_prefix('/')? };
            is_pack_file(q).then_some((p, q))
        })
        .collect();
    if inside.is_empty() {
        return Ok(None);
    }
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let unwritable = |e: std::io::Error| format!("the cache of writing packs cannot be written: {e}");
    fs::create_dir_all(&home).map_err(unwritable)?;
    let tmp = home.join(format!(".{name}-{}-{}", std::process::id(), MADE.fetch_add(1, Ordering::Relaxed)));
    let write = || -> Res<bool> {
        fs::create_dir(&tmp).map_err(unwritable)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).map_err(unwritable)?;
        }
        for (p, q) in &inside {
            let body = git(&top, &["show", &format!("{sha}:{p}")])?;
            if !body.status.success() {
                return Ok(false);
            }
            let to = tmp.join(q);
            if let Some(folder) = to.parent() {
                fs::create_dir_all(folder).map_err(unwritable)?;
            }
            fs::write(&to, &body.stdout).map_err(unwritable)?;
        }
        fs::write(tmp.join(".complete"), format!("{name}@{at} {sha}\n")).map_err(unwritable)?;
        match fs::rename(&tmp, &dest) {
            // another process wrote it first
            Err(e) if !dest.join(".complete").is_file() => Err(unwritable(e)),
            _ => Ok(true),
        }
    };
    let written = write();
    if tmp.exists() {
        let _ = fs::remove_dir_all(&tmp);
    }
    Ok(written?.then_some((dest, sha)))
}

// ---------------------------------------------------------------- finding the packs

#[derive(Debug, Clone)]
pub(crate) struct Pack {
    title: String,
    path: PathBuf,
    place: &'static str,
    extends: Vec<String>,
    extends_pins: Pins,
    sections: Vec<String>,
    description: String,
    files: BTreeMap<(&'static str, String), (PathBuf, &'static str)>,
    pin: Option<String>,
    commit: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Packs {
    by_name: BTreeMap<String, Pack>,
    /// The names as they were found (a Python dict's order).
    found: Vec<String>,
}

impl Packs {
    pub(crate) fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.by_name.len()
    }

    /// The order without a choice: what is extended first, then by name; the loose files last.
    pub(crate) fn order(&self) -> Vec<String> {
        default_order(&self.by_name)
    }

    pub(crate) fn sections(&self) -> Vec<String> {
        let mut out: Vec<String> = SECTIONS.iter().map(|&(k, _)| k.to_string()).collect();
        for s in self.found.iter().flat_map(|n| &self.by_name[n].sections) {
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
        out
    }
}

/// `folder / name` as pathlib writes it (`.` leaves nothing).
fn under(folder: &Path, name: &str) -> PathBuf {
    if folder == Path::new(".") { PathBuf::from(name) } else { folder.join(name) }
}

fn is_pack(d: &Path) -> bool {
    d.join("pack.md").is_file() || KINDS.iter().any(|k| d.join(k).is_dir())
}

fn names_in(folder: &Path) -> Res<Vec<String>> {
    let mut out: Vec<String> = fs::read_dir(folder)
        .map_err(|_| "a folder of writing packs that cannot be read")?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    Ok(out)
}

fn add_pack(out: &mut Packs, name: &str, place: &'static str, d: &Path, pins: &Pins, lang: &str) -> Res<()> {
    if !out.by_name.contains_key(name) {
        out.found.push(name.to_string());
        let title = if name == LOCAL { tr("loose files", lang) } else { name };
        out.by_name.insert(
            name.to_string(),
            Pack {
                title: title.to_string(),
                path: d.to_path_buf(),
                place,
                extends: Vec::new(),
                extends_pins: Vec::new(),
                sections: Vec::new(),
                description: String::new(),
                files: BTreeMap::new(),
                pin: None,
                commit: None,
            },
        );
    }
    let p = out.by_name.get_mut(name).expect("just put in");
    let mut d = d.to_path_buf();
    if let Some(at) = pin_of(pins, name).filter(|_| name != LOCAL) {
        p.pin = Some(at.to_string());
        if let Some((folder, sha)) = pinned(&d, name, at)? {
            // what an earlier place has goes: it is no part of this version
            (d, p.commit) = (folder, Some(sha));
            p.files.clear();
        }
    }
    (p.path, p.place) = (d.clone(), place);
    let meta_file = under(&d, "pack.md");
    if name != LOCAL && meta_file.is_file() {
        let (meta, body) = md::split_front_matter(&read_text_universal(&meta_file)?);
        let title = meta_text(&meta, "title")?;
        p.title = if title.is_empty() { name.to_string() } else { title };
        let listed = Value::from(as_list(meta.get("extends")));
        let (names, own) = split_pins(Some(&listed));
        (p.extends, p.extends_pins) = (names.unwrap_or_default(), own);
        p.sections = as_list(meta.get("sections"));
        p.description = py_strip(&body).split("\n\n").next().unwrap_or("").to_string();
    }
    for kind in KINDS {
        let folder = under(&d, kind);
        if !folder.is_dir() {
            continue;
        }
        for f in names_in(&folder)? {
            if f.ends_with(".md") && f.to_lowercase() != "readme.md" {
                let path = folder.join(&f);
                p.files.insert((kind, f), (path, place));
            }
        }
    }
    Ok(())
}

/// Every pack in the usual places, or in `dirs` (each a folder of packs or one pack).
pub(crate) fn packs(root: Option<&Path>, dirs: Option<&[String]>, pins: &Pins, lang: &str) -> Res<Packs> {
    let mut out = Packs::default();
    let places: Vec<(&'static str, PathBuf)> = match (dirs, root) {
        (Some(dirs), _) => dirs.iter().map(|d| ("pack-dir", py_path(d))).collect(),
        (None, Some(root)) => bases(root),
        (None, None) => Vec::new(),
    };
    for (place, base) in places {
        if !base.is_dir() {
            continue;
        }
        if place == "pack-dir" && under(&base, "pack.md").is_file() {
            let real = config::py_resolve(&base).map_err(|_| "a folder that cannot be resolved")?;
            let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            add_pack(&mut out, &name, place, &base, pins, lang)?;
            continue;
        }
        if KINDS.iter().any(|k| base.join(k).is_dir()) {
            add_pack(&mut out, LOCAL, place, &base, pins, lang)?;
        }
        for name in names_in(&base)? {
            let d = under(&base, &name);
            if d.is_dir() && !name.starts_with('.') && !KINDS.contains(&name.as_str()) && is_pack(&d) {
                add_pack(&mut out, &name, place, &d, pins, lang)?;
            }
        }
    }
    for p in out.by_name.values_mut() {
        if p.pin.is_some() && p.commit.is_none() {
            // that version is nowhere: today's folder in its place would hide it
            p.files.clear();
            p.extends.clear();
            p.extends_pins.clear();
        }
    }
    Ok(out)
}

/// The packs to use, their order and what to warn of. An `extends: name@ref` in a pack that is used is
/// read at that version too (what `writing` says wins).
fn load(root: &Path, wanted: Option<&[String]>, pins: Pins, lang: &str) -> Res<(Packs, Vec<String>, Vec<String>)> {
    let mut pins = pins;
    let mut last = None;
    for _ in 0..8 {
        let got = packs(Some(root), None, &pins, lang)?;
        let (order, warnings) = choose(&got.by_name, wanted, lang);
        let mut more: Pins = Vec::new();
        for (n, r) in order.iter().flat_map(|x| &got.by_name[x].extends_pins) {
            if pin_of(&pins, n).is_some() {
                continue;
            }
            match more.iter_mut().find(|(m, _)| m == n) {
                Some(slot) => slot.1.clone_from(r),
                None => more.push((n.clone(), r.clone())),
            }
        }
        let settled = more.is_empty();
        pins.extend(more);
        last = Some((got, order, warnings));
        if settled {
            break;
        }
    }
    let (got, order, warnings) = last.expect("went round at least once");
    let mut all: Vec<String> = got
        .by_name
        .iter()
        .filter(|(_, p)| p.commit.is_none())
        .filter_map(|(n, p)| Some((n, p.pin.as_ref()?)))
        .map(|(n, at)| {
            say(
                "{pack}: no version {ref} (a git tag {pack}@{ref} or {ref} where the pack is); the pack is not used",
                lang,
                [("pack", n.clone().into()), ("ref", at.clone().into())],
            )
        })
        .collect();
    all.extend(warnings);
    Ok((got, order, all))
}

fn default_order(got: &BTreeMap<String, Pack>) -> Vec<String> {
    let names: Vec<String> = got.keys().filter(|n| n.as_str() != LOCAL).cloned().collect();
    let mut order: Vec<String> = Vec::new();
    fn add(
        n: &str,
        got: &BTreeMap<String, Pack>,
        order: &mut Vec<String>,
        stack: &mut Vec<String>,
    ) {
        if order.iter().any(|x| x == n)
            || !got.contains_key(n)
            || stack.iter().any(|x| x == n)
        {
            return;
        }
        stack.push(n.to_string());
        for e in &got[n].extends {
            add(e, got, order, stack);
        }
        stack.pop();
        order.push(n.to_string());
    }
    let mut stack = Vec::new();
    for n in &names {
        add(n, got, &mut order, &mut stack);
    }
    if got.contains_key(LOCAL) {
        order.push(LOCAL.to_string());
    }
    order
}

fn choose(
    got: &BTreeMap<String, Pack>,
    wanted: Option<&[String]>,
    lang: &str,
) -> (Vec<String>, Vec<String>) {
    let Some(wanted) = wanted else {
        return (default_order(got), Vec::new());
    };
    let mut order: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let all_names: String = if got.is_empty() {
        tr("(none)", lang).to_string()
    } else {
        got.keys().cloned().collect::<Vec<_>>().join(", ")
    };

    #[allow(clippy::too_many_arguments)]
    fn add(
        n: &str,
        got: &BTreeMap<String, Pack>,
        order: &mut Vec<String>,
        warnings: &mut Vec<String>,
        stack: &mut Vec<String>,
        all_names: &str,
        lang: &str,
    ) {
        if order.iter().any(|x| x == n) || stack.iter().any(|x| x == n) {
            return;
        }
        if !got.contains_key(n) {
            warnings.push(tr_slots(
                "no writing pack called {name} (packs: {names})",
                lang,
                &slot_map(&[
                    ("name", Value::String(n.to_string())),
                    ("names", Value::String(all_names.to_string())),
                ]),
            ));
            return;
        }
        stack.push(n.to_string());
        for e in &got[n].extends {
            add(e, got, order, warnings, stack, all_names, lang);
        }
        stack.pop();
        order.push(n.to_string());
    }

    let mut stack = Vec::new();
    for n in wanted {
        add(n, got, &mut order, &mut warnings, &mut stack, &all_names, lang);
    }
    if got.contains_key(LOCAL) && !order.iter().any(|x| x == LOCAL) {
        order.push(LOCAL.to_string());
    }
    (order, warnings)
}

fn extends_warnings(got: &BTreeMap<String, Pack>, lang: &str) -> Vec<String> {
    let names = got.keys().cloned().collect::<Vec<_>>().join(", ");
    let mut out = Vec::new();
    for (n, p) in got {
        for e in &p.extends {
            if !got.contains_key(e) {
                out.push(tr_slots(
                    "{pack}: extends {name}, but there is no pack called {name} (packs: {names})",
                    lang,
                    &slot_map(&[
                        ("pack", Value::String(n.clone())),
                        ("name", Value::String(e.clone())),
                        ("names", Value::String(names.clone())),
                    ]),
                ));
            }
        }
    }
    out
}

pub(crate) fn unknown_section(name: &str, known: &[String], lang: &str) -> String {
    say(
        "unknown section {name} (sections: {names})",
        lang,
        [("name", name.into()), ("names", known.join(", ").into())],
    )
}

/// Every pack and its files, for `octavo writing` alone and for `octavo check`.
pub(crate) struct Collected {
    pub packs: Vec<Value>,
    pub names: Vec<String>,
    pub files: Vec<PackFile>,
    pub sections: Vec<String>,
    pub warnings: Vec<String>,
}

pub(crate) fn collect(root: &Path, pins: Pins, lang: &str) -> Res<Collected> {
    let (got, _, mut warnings) = load(root, None, pins, lang)?;
    let known = got.sections();
    warnings.splice(0..0, extends_warnings(&got.by_name, lang));
    let names = got.order();
    let mut files = Vec::new();
    let mut packs = Vec::new();
    for name in &names {
        let p = &got.by_name[name];
        for ((kind, _), (path, place)) in &p.files {
            let mut d = describe(path, lang)?;
            (d.pack, d.kind, d.place) = (name.clone(), kind, place);
            for s in d.section.iter().filter(|s| *s != "all" && !known.contains(s)) {
                warnings.push(say(
                    "{file}: unknown section {name} (sections: {names})",
                    lang,
                    [
                        ("file", path_text(path).into()),
                        ("name", s.clone().into()),
                        ("names", known.join(", ").into()),
                    ],
                ));
            }
            files.push(d);
        }
        // today's folder, not where a version was written out
        let mut source = p.path.clone();
        if p.commit.is_some()
            && let Some((_, base)) = bases(root).into_iter().rev().find(|(_, b)| b.join(name).is_dir())
        {
            source = base.join(name);
        }
        let mut v = json!({
            "name": name, "title": p.title, "path": path_text(&p.path), "where": p.place,
            "extends": p.extends, "sections": p.sections, "description": p.description,
        });
        // a key that is there keeps its place
        if p.pin.is_some() {
            v["pin"] = json!(p.pin);
        }
        if p.commit.is_some() {
            v["commit"] = json!(p.commit);
        }
        v["files"] = json!(p.files.len());
        v["pin"] = json!(p.pin);
        v["commit"] = json!(p.commit);
        v["versions"] = json!(if name == LOCAL { Vec::new() } else { versions(&source, name)? });
        packs.push(v);
    }
    // the rules of every pack first, then the phrases
    files.sort_by_key(|f| f.kind != "rules");
    Ok(Collected { packs, names, files, sections: known, warnings })
}

impl Collected {
    pub(crate) fn json(&self) -> Value {
        let of = |kind: &str| -> Vec<Value> {
            self.files
                .iter()
                .filter(|f| f.kind == kind)
                .map(|f| {
                    let mut v = f.json_head();
                    v["where"] = json!(f.place);
                    v["pack"] = json!(f.pack);
                    v["kind"] = json!(f.kind);
                    v
                })
                .collect()
        };
        json!({
            "rules": of("rules"), "phrases": of("phrases"), "packs": self.packs, "sections": self.sections,
            "warnings": self.warnings,
        })
    }
}

impl PackFile {
    fn json_head(&self) -> Value {
        json!({
            "path": path_text(&self.path), "title": self.title, "lang": self.lang, "applies": self.applies,
            "section": self.section, "entry_kind": if self.sentences { "sentences" } else { "paragraphs" },
            "entries": self.items.len(),
        })
    }

    fn json(&self) -> Value {
        let mut v = self.json_head();
        v["items"] = Value::Array(self.items.iter().map(Item::json).collect());
        v["pack"] = json!(self.pack);
        v["kind"] = json!(self.kind);
        v["where"] = json!(self.place);
        v["id"] = json!(self.id);
        v["used"] = json!(self.used);
        v["skipped"] = json!(self.skipped);
        v["excluded"] = json!(self.excluded);
        v
    }
}

impl Item {
    fn json(&self) -> Value {
        let counts: Vec<Value> = self
            .counts
            .iter()
            .map(|c| json!({"pattern": c.pattern, "unit": c.unit, "over": c.over}))
            .collect();
        let mut v = json!({
            "title": self.title, "slug": self.slug, "line": self.line, "aliases": self.aliases,
            "stage": self.stage, "scope": self.scope, "sections": self.sections, "replaces": self.replaces,
            "flags": self.flags, "counts": counts, "good": self.good, "bad": self.bad,
            "problems": self.problems, "id": self.id, "off": self.off, "skipped": self.skipped,
        });
        if let Some(f) = &self.fields {
            let lines: Vec<Value> =
                f.lines.iter().map(|(at, text)| json!({"position": at, "text": text})).collect();
            v["when"] = json!(f.when);
            v["note"] = json!(f.note);
            v["source"] = json!(f.source);
            v["contains"] = json!(f.contains);
            v["repeat"] = json!(f.repeat);
            v["lines"] = json!(lines);
        }
        if let Some(by) = &self.replaced_by {
            v["replaced_by"] = json!(by);
        }
        if self.triggered {
            v["triggered"] = json!(true);
        }
        if let Some(picked) = self.picked {
            v["picked"] = json!(picked);
        }
        v
    }

    /// Every way to name the entry: `pack/file#slug`, `file#slug`, and by its other names.
    fn names(&self, file: &str) -> Vec<String> {
        let short = file.split_once('/').map_or(file, |(_, s)| s);
        let own = || std::iter::once(&self.slug).chain(&self.aliases);
        own().map(|n| format!("{file}#{n}")).chain(own().map(|n| format!("{short}#{n}"))).collect()
    }
}

// ---------------------------------------------------------------- for a manuscript

fn doc_kinds(doc: &Document) -> BTreeSet<&'static str> {
    let outs = doc.outputs();
    let mut kinds = BTreeSet::new();
    let has_out = |list: &[&str]| outs.iter().any(|o| list.contains(&o.as_str()));
    if doc.profile == "paper"
        || (doc.profile == "handout" && !doc.sessions)
        || has_out(&["word", "tex"])
    {
        kinds.insert("paper");
    }
    if doc.sessions {
        kinds.insert("lecture");
    }
    if has_out(&["slides", "beamer", "script", "slides-handout"]) || doc.profile == "slides" {
        kinds.insert("slides");
    }
    if has_out(&["poster"]) || doc.profile == "poster" {
        kinds.insert("poster");
    }
    if kinds.is_empty() {
        kinds.insert("paper");
    }
    kinds
}

/// The manuscript whose text or appendix the file is.
pub(crate) fn doc_for_file<'a>(cfg: &'a Config, path: &Path) -> Res<Option<&'a Document>> {
    let real = |p: &Path| config::py_resolve(p).map_err(|_| "a path that cannot be resolved".to_string());
    let p = real(path)?;
    for d in &cfg.documents {
        if real(&d.src)? == p || d.appendix.as_deref().map(real).transpose()?.is_some_and(|a| a == p) {
            return Ok(Some(d));
        }
    }
    Ok(None)
}

/// What to choose (`octavo writing`'s options).
#[derive(Default)]
pub(crate) struct Wanted {
    pub section: Option<String>,
    pub every: bool,
    pub kinds: Option<Vec<String>>,
    pub section_only: bool,
    /// The texts (and whether each is an appendix) in which a `Stage: lookup` rule's Flag is looked for.
    pub lookup_in: Vec<(String, bool)>,
}

pub(crate) struct Selection {
    pub doc: String,
    pub packs: Vec<String>,
    /// The packs read from a version: (name, version, commit).
    pub versions: Vec<(String, String, Option<String>)>,
    pub chosen: bool,
    pub paragraph_kinds: Option<Vec<String>>,
    pub paragraph: Option<Value>,
    pub chosen_here: bool,
    pub kinds: Vec<&'static str>,
    pub lang: String,
    pub section: Option<String>,
    pub section_only: bool,
    pub sections: Vec<String>,
    pub off: Vec<String>,
    pub off_here: Vec<String>,
    pub files: Vec<PackFile>,
    pub warnings: Vec<String>,
    pub no_section: Option<String>,
}

/// The packs, files and entries a manuscript uses. The inner `Err` is a message for the user (exit code 1
/// or 2, as the command has it).
pub(crate) fn select(
    cfg: &Config,
    doc: &Document,
    wanted: &Wanted,
    lang: &str,
) -> Res<Result<Selection, String>> {
    let view = cfg.for_document(doc).map_err(|_| "config::for_document refused")?;
    let own = config::doc_settings(&doc.src, None).map_err(|_| "config::doc_settings refused")?;
    let setting = view.values.get("writing").filter(|v| !v.is_null());
    let (names, pins) = split_pins(setting);
    let (got, order, mut warnings) = load(&cfg.root, names.as_deref(), pins, lang)?;
    if setting.is_none() {
        warnings.splice(0..0, extends_warnings(&got.by_name, lang));
    }
    let off_here = as_list(own.get("writing_off"));
    let mut off: Vec<String> = Vec::new();
    for x in as_list(cfg.values.get("writing_off")).iter().chain(&off_here) {
        if !off.contains(x) {
            off.push(x.clone());
        }
    }
    let known = got.sections();
    let section = wanted.section.as_deref();
    if let Some(s) = section.filter(|s| !known.iter().any(|k| k == s)) {
        return Ok(Err(unknown_section(s, &known, lang)));
    }
    let dk = doc_kinds(doc);
    let doc_lang = view.values.get("lang").and_then(Value::as_str).unwrap_or("").to_string();
    let here = |list: &[String]| section.is_some_and(|s| list.iter().any(|x| x == s));
    let all = |list: &[String]| list.iter().any(|x| x == "all");

    let mut files: Vec<PackFile> = Vec::new();
    for name in &order {
        let mut listed: Vec<_> = got.by_name[name].files.iter().collect();
        listed.sort_by_key(|((kind, _), _)| *kind != "rules");
        for ((kind, fname), (path, place)) in listed {
            let mut d = describe(path, lang)?;
            let short = stem(fname);
            let fid = format!("{name}/{short}");
            let is_off = |x: &str| off.iter().any(|o| o == x);
            let mut reason = if !all(&d.applies) && !d.applies.iter().any(|a| dk.contains(a.as_str())) {
                Some("applies")
            } else if !d.lang.is_empty() && !doc_lang.is_empty() && d.lang != doc_lang {
                Some("lang")
            } else if is_off(&fid) || is_off(short) {
                Some("off")
            } else {
                None
            };
            for it in &mut d.items {
                it.id = format!("{fid}#{}", it.slug);
                it.off = it.names(&fid).iter().any(|n| is_off(n));
                it.skipped = if wanted.every {
                    None
                } else if *kind == "rules" && it.stage == "revise" {
                    Some("stage")
                } else if *kind == "rules" && it.stage == "lookup" {
                    Some("lookup")
                } else if !all(&it.sections) && !here(&it.sections) {
                    Some("section")
                } else if wanted.section_only && all(&it.sections) {
                    Some("always")
                } else {
                    None
                };
                if *kind == "phrases" {
                    it.fields = Some(paragraphs::entry_fields(&it.block));
                }
            }
            if reason.is_none() && !wanted.every {
                if d.items.is_empty() {
                    if !all(&d.section) && !here(&d.section) {
                        reason = Some("section");
                    } else if wanted.section_only && all(&d.section) {
                        reason = Some("always");
                    }
                } else if d.items.iter().all(|it| it.skipped.is_some()) {
                    reason = ["section", "always", "stage", "lookup"]
                        .into_iter()
                        .find(|w| d.items.iter().any(|it| it.skipped == Some(w)));
                }
            }
            (d.pack, d.kind, d.place, d.id) = (name.clone(), kind, place, fid);
            (d.used, d.skipped) = (reason.is_none(), reason);
            d.excluded = reason.filter(|r| matches!(*r, "applies" | "lang" | "off"));
            files.push(d);
        }
    }
    apply_replaces(&mut files, &mut warnings, lang);
    if !wanted.lookup_in.is_empty() && !wanted.every {
        trigger(&mut files, &wanted.lookup_in, &known, section)?;
    }
    let picked = wanted.kinds.as_ref().map(|kinds| pick(&mut files, kinds, &mut warnings, lang));
    for x in &off {
        let named = files.iter().any(|f| {
            *x == f.id
                || f.id.split_once('/').is_some_and(|(_, s)| s == x)
                || f.items.iter().any(|it| it.names(&f.id).contains(x))
        });
        if !named {
            warnings.push(say("writing_off names nothing: {id}", lang, [("id", x.clone().into())]));
        }
    }
    let versions = order
        .iter()
        .filter_map(|n| Some((n.clone(), got.by_name[n].pin.clone()?, got.by_name[n].commit.clone())))
        .collect();
    Ok(Ok(Selection {
        doc: doc.name.clone(),
        packs: order,
        versions,
        chosen: setting.is_some(),
        paragraph_kinds: picked,
        paragraph: None,
        chosen_here: own.contains_key("writing"),
        kinds: dk.into_iter().collect(),
        lang: doc_lang,
        section: wanted.section.clone(),
        section_only: wanted.section_only,
        sections: known,
        off,
        off_here,
        files,
        warnings,
        no_section: None,
    }))
}

/// `select(every=True)`: every entry, whatever the section and the stage.
pub(crate) fn select_every(cfg: &Config, doc: &Document, lang: &str) -> Res<Selection> {
    select(cfg, doc, &Wanted { every: true, ..Wanted::default() }, lang)?
}

/// `--kind`: only these entries of the phrase bank, whatever their section.
fn pick(files: &mut [PackFile], kinds: &[String], warnings: &mut Vec<String>, lang: &str) -> Vec<String> {
    let index = kind_index(files, true);
    let every = kind_index(files, false);
    let mut picked: Vec<String> = Vec::new();
    for k in kinds {
        if let Some(hit) = index.resolve(k) {
            if !picked.contains(&hit) {
                picked.push(hit);
            }
        } else if let Some(hit) = every.resolve(k) {
            let why = every.get(&hit).and_then(|i| i.why).unwrap_or("None");
            warnings.push(say(
                "{kind} is not used for this manuscript ({why})",
                lang,
                [("kind", hit.into()), ("why", why.into())],
            ));
        } else {
            let mut w = say("no paragraph kind called {kind}", lang, [("kind", k.clone().into())]);
            let near = index.suggest(k);
            if !near.is_empty() {
                w.push(' ');
                w.push_str(&say("(did you mean {names}?)", lang, [("names", near.join(", ").into())]));
            }
            warnings.push(w);
        }
    }
    for f in files.iter_mut().filter(|f| f.kind == "phrases") {
        for it in &mut f.items {
            it.picked = Some(picked.contains(&it.id));
        }
        f.used = f.items.iter().any(|it| it.picked == Some(true));
        f.skipped = (!f.used).then_some("kind");
    }
    picked
}

/// `Replaces:` an entry of a child pack puts its parent's out of use, when this manuscript uses the child's.
fn apply_replaces(files: &mut [PackFile], warnings: &mut Vec<String>, lang: &str) {
    let mut names: HashMap<String, (usize, usize)> = HashMap::new();
    for (fi, f) in files.iter().enumerate() {
        for (ii, it) in f.items.iter().enumerate() {
            for n in it.names(&f.id) {
                names.entry(n).or_insert((fi, ii));
            }
        }
    }
    let mut hits = Vec::new();
    for (fi, f) in files.iter().enumerate().filter(|(_, f)| f.excluded.is_none()) {
        for (ii, it) in f.items.iter().enumerate().filter(|(_, it)| !it.off) {
            for target in &it.replaces {
                match names.get(target) {
                    None => warnings.push(say(
                        "{id}: Replaces {target}, but there is no such entry",
                        lang,
                        [("id", it.id.clone().into()), ("target", target.clone().into())],
                    )),
                    Some(&at) if at != (fi, ii) => hits.push((at, it.id.clone())),
                    Some(_) => {}
                }
            }
        }
    }
    for ((fi, ii), by) in hits {
        let it = &mut files[fi].items[ii];
        it.replaced_by = Some(by);
        it.skipped = it.skipped.or(Some("replaced"));
    }
    for f in files.iter_mut() {
        if f.used
            && !f.items.is_empty()
            && f.items.iter().all(|it| it.skipped.is_some() || it.off)
            && f.items.iter().any(|it| it.skipped == Some("replaced"))
        {
            (f.used, f.skipped) = (false, Some("replaced"));
        }
    }
}

/// `Stage: lookup` entries come into use where the text has a word of their Flag.
fn trigger(files: &mut [PackFile], texts: &[(String, bool)], known: &[String], section: Option<&str>) -> Res<()> {
    let mut specs: Vec<(usize, usize, FlagRule)> = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        if f.kind != "rules" || f.excluded.is_some() {
            continue;
        }
        for (ii, it) in f.items.iter().enumerate() {
            if it.skipped != Some("lookup") || it.off {
                continue;
            }
            let mut patterns = Vec::new();
            for src in &it.flags {
                if let Ok(re) = compiled(src)? {
                    patterns.push((src.clone(), re));
                }
            }
            if patterns.is_empty() {
                continue;
            }
            let sections = match section {
                Some(s) if it.sections.iter().any(|x| x == "all") => vec![s.to_string()],
                _ => it.sections.clone(),
            };
            let rule = FlagRule {
                id: it.id.clone(),
                title: String::new(),
                file: String::new(),
                sections,
                scope: String::new(),
                stage: String::new(),
                patterns,
                counts: Vec::new(),
            };
            specs.push((fi, ii, rule));
        }
    }
    if specs.is_empty() {
        return Ok(());
    }
    let (at, rules): (Vec<(usize, usize)>, Vec<FlagRule>) =
        specs.into_iter().map(|(fi, ii, r)| ((fi, ii), r)).unzip();
    let mut hit: HashSet<String> = HashSet::new();
    for (text, appendix) in texts {
        hit.extend(find_flags(text, &rules, known, *appendix)?.into_keys());
    }
    for ((fi, ii), r) in at.into_iter().zip(&rules) {
        if hit.contains(&r.id) {
            files[fi].items[ii].skipped = None;
            files[fi].items[ii].triggered = true;
            (files[fi].used, files[fi].skipped) = (true, None);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- kinds of paragraph

/// An entry of the phrase bank as a kind of paragraph.
#[derive(Debug, Clone)]
pub(crate) struct Kind {
    pub title: String,
    pub aliases: Vec<String>,
    pub sections: Vec<String>,
    pub fields: EntryFields,
    /// Why this manuscript does not use it.
    pub why: Option<&'static str>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Kinds {
    pub list: Vec<(String, Kind)>,
    at: HashMap<String, usize>,
}

impl Kinds {
    pub(crate) fn get(&self, id: &str) -> Option<&Kind> {
        self.at.get(id).map(|&i| &self.list[i].1)
    }

    /// The id of the entry a mark names (`pack/file#slug`, `file#slug`, or by an earlier name).
    pub(crate) fn resolve(&self, kind: &str) -> Option<String> {
        if kind.is_empty() {
            return None;
        }
        if self.at.contains_key(kind) {
            return Some(kind.to_string());
        }
        let short = |id: &str| id.split_once('/').map_or_else(|| id.to_string(), |(_, s)| s.to_string());
        // the same name in two packs: the later, more particular one
        self.list.iter().rev().find(|(id, _)| short(id) == kind).map(|(id, _)| id.clone()).or_else(|| {
            let known_as = |(id, k): &&(String, Kind)| {
                let file = id.split_once('#').map_or(id.as_str(), |(f, _)| f);
                k.aliases.iter().map(|a| format!("{file}#{a}")).any(|full| kind == full || kind == short(&full))
            };
            self.list.iter().rev().find(known_as).map(|(id, _)| id.clone())
        })
    }

    pub(crate) fn suggest(&self, kind: &str) -> Vec<String> {
        let ids = || self.list.iter().map(|(id, _)| id.as_str());
        let names: Vec<String> =
            ids().chain(ids().map(|id| id.split_once('/').map_or(id, |(_, s)| s))).map(str::to_string).collect();
        crate::pydiff::close_matches(kind, &names, 2, 0.6)
    }
}

/// The kinds of paragraph of the chosen packs: those the manuscript can use, or all with the reason why not.
pub(crate) fn kind_index(files: &[PackFile], usable: bool) -> Kinds {
    let mut out = Kinds::default();
    for f in files.iter().filter(|f| f.kind == "phrases") {
        for it in &f.items {
            let why = f
                .excluded
                .or(it.off.then_some("off"))
                .or(it.replaced_by.is_some().then_some("replaced"));
            if usable && why.is_some() {
                continue;
            }
            let kind = Kind {
                title: it.title.clone(),
                aliases: it.aliases.clone(),
                sections: it.sections.clone(),
                fields: it.fields.clone().unwrap_or_default(),
                why,
            };
            match out.at.get(&it.id) {
                Some(&i) => out.list[i].1 = kind,
                None => {
                    out.at.insert(it.id.clone(), out.list.len());
                    out.list.push((it.id.clone(), kind));
                }
            }
        }
    }
    out
}

/// The sections whose phrases are the sentences of one paragraph (an abstract): no kind is asked for there.
pub(crate) fn sentence_sections(files: &[PackFile]) -> HashSet<String> {
    let mut by: HashMap<&str, bool> = HashMap::new();
    for f in files.iter().filter(|f| f.kind == "phrases" && f.excluded.is_none()) {
        for s in f.section.iter().filter(|s| *s != "all") {
            *by.entry(s).or_insert(true) &= f.sentences;
        }
    }
    by.into_iter().filter(|(_, only)| *only).map(|(s, _)| s.to_string()).collect()
}

// ---------------------------------------------------------------- for the AI

impl Selection {
    /// The packs in use; one read from a version as `name@version`.
    pub(crate) fn labels(&self) -> Vec<String> {
        self.packs
            .iter()
            .map(|n| match self.versions.iter().find(|(m, _, _)| m == n) {
                Some((_, pin, _)) => format!("{n}@{pin}"),
                None => n.clone(),
            })
            .collect()
    }

    pub(crate) fn json(&self) -> Value {
        let versions: Map<String, Value> = self
            .versions
            .iter()
            .map(|(n, pin, commit)| (n.clone(), json!({"pin": pin, "commit": commit})))
            .collect();
        json!({
            "doc": self.doc, "packs": self.packs, "versions": versions, "chosen": self.chosen,
            "paragraph_kinds": self.paragraph_kinds, "paragraph": self.paragraph,
            "chosen_here": self.chosen_here, "kinds": self.kinds, "lang": self.lang, "section": self.section,
            "section_only": self.section_only, "sections": self.sections, "off": self.off,
            "off_here": self.off_here, "files": self.files.iter().map(PackFile::json).collect::<Vec<_>>(),
            "warnings": self.warnings,
        })
    }

    /// The chosen rules and phrases as one Markdown text (`octavo writing --print`).
    pub(crate) fn render(&self, heading: Option<&str>, lang: &str) -> String {
        let labels = self.labels();
        let order = if labels.is_empty() { tr("(none)", lang).to_string() } else { labels.join(" → ") };
        let mut lines = vec![format!(
            "<!-- octavo writing: {}{}{} -->",
            self.doc,
            self.section.as_deref().filter(|s| !s.is_empty()).map_or(String::new(), |s| format!(", section: {s}")),
            heading.filter(|h| !h.is_empty()).map_or(String::new(), |h| format!(" (heading \"{h}\")")),
        )];
        lines.push(format!(
            "<!-- {} -->",
            say("packs, general first: {order}. Where two disagree, the later one wins.", lang, [("order", order.into())])
        ));
        if self.section_only {
            lines.push(format!(
                "<!-- {} -->",
                tr(
                    "only the files for this section; the rules and phrases read for every section are left out (run without --section-only for those)",
                    lang
                )
            ));
        }
        if let Some(no) = &self.no_section {
            lines.push(format!("<!-- {no} -->"));
        }
        lines.push(String::new());
        if let Some(p) = &self.paragraph {
            let text = |key: &str| p[key].as_str().filter(|s| !s.is_empty());
            if text("kind").is_some() || text("claim").is_some() {
                let kind = text("kind").unwrap_or_else(|| tr("(none yet)", lang));
                let mut s = say(
                    "this paragraph (line {line}): kind {kind}",
                    lang,
                    [("line", p["line"].clone()), ("kind", kind.into())],
                );
                if let Some(claim) = text("claim") {
                    s.push_str("; ");
                    s.push_str(&say("it claims: {claim}", lang, [("claim", claim.into())]));
                }
                lines.push(format!("<!-- {s} -->"));
                lines.push(String::new());
            }
        }
        for (kind, head) in [
            ("rules", "Writing rules (follow them)"),
            ("phrases", "Phrase bank (frames to draw on where they fit; most sentences need none)"),
        ] {
            let used: Vec<&PackFile> = self.files.iter().filter(|f| f.kind == kind && f.used).collect();
            if used.is_empty() {
                continue;
            }
            lines.push(format!("# {}", tr(head, lang)));
            lines.push(String::new());
            for f in used {
                lines.push(format!("# {}: {}", f.pack, f.title));
                lines.push(format!("<!-- {} -->", f.id));
                lines.push(String::new());
                if !f.head.is_empty() {
                    lines.push(f.head.clone());
                    lines.push(String::new());
                }
                for it in &f.items {
                    let wanted = if self.paragraph_kinds.is_some() && kind == "phrases" {
                        it.picked == Some(true)
                    } else {
                        !it.off && it.skipped.is_none()
                    };
                    if wanted {
                        lines.push(for_reader(&it.block));
                        lines.push(String::new());
                    }
                }
            }
        }
        let mut out = lines.join("\n");
        out.truncate(out.trim_end_matches(is_py_ws).len());
        out.push('\n');
        out
    }
}

// ---------------------------------------------------------------- headings & section_at

fn headings_up_to(text: &str, line: usize) -> Vec<(usize, String, bool, String)> {
    let meta_end = md::front_matter_end(text)
        .map(|end| text[..end].matches('\n').count())
        .unwrap_or(0);
    let mut heads = Vec::new();
    let mut fence = false;
    for (i, raw) in text.split('\n').take(line).enumerate() {
        if i < meta_end {
            continue;
        }
        if FENCE_SIMPLE.is_match(raw) {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        if let Some(h) = HEADING_LINE.captures(raw) {
            let title = &h[2];
            let label = HEADING_LABEL
                .captures(title)
                .map(|c| c[1].to_lowercase())
                .unwrap_or_default();
            let clean = py_strip(&HEADING_ATTR_END.replace(title, "")).to_string();
            let is_app = HEADING_APPENDIX.is_match(title);
            heads.push((h[1].len(), clean, is_app, label));
        }
    }
    heads
}

fn label_section<'a>(label: &str, known: &'a [String]) -> Option<&'a str> {
    let mut by_len: Vec<&str> = known.iter().map(String::as_str).collect();
    by_len.sort_by_key(|b| std::cmp::Reverse(b.chars().count()));
    for &name in &by_len {
        if label == name || label.starts_with(&format!("{name}-")) {
            return Some(name);
        }
    }
    if label.chars().count() >= 4 {
        let short: Vec<&str> = known
            .iter()
            .map(String::as_str)
            .filter(|name| name.starts_with(label))
            .collect();
        if short.len() == 1 {
            return Some(short[0]);
        }
    }
    None
}

fn match_in<'a>(title: &str, names: &[&'a str]) -> Option<&'a str> {
    let low = title.to_lowercase();
    let mut best: Option<(usize, &'a str)> = None;
    for &name in names {
        if let Some(&(_, words)) = SECTIONS.iter().find(|&&(k, _)| k == name) {
            for &w in words {
                if let Some(at) = low.find(w)
                    && best.is_none_or(|(b, _)| at < b)
                {
                    best = Some((at, name));
                }
            }
        } else {
            let w = name.replace('-', " ");
            if let Some(at) = low.find(&w)
                && best.is_none_or(|(b, _)| at < b)
            {
                best = Some((at, name));
            }
        }
    }
    best.map(|(_, n)| n)
}

fn match_section<'a>(title: &str, known: &'a [String]) -> Option<&'a str> {
    let is_builtin = |n: &str| SECTIONS.iter().any(|&(k, _)| k == n);
    let own: Vec<&str> = known
        .iter()
        .map(String::as_str)
        .filter(|n| !is_builtin(n))
        .collect();
    if !own.is_empty()
        && let Some(hit) = match_in(title, &own)
    {
        return Some(hit);
    }
    let builtin: Vec<&str> = known
        .iter()
        .map(String::as_str)
        .filter(|n| is_builtin(n))
        .collect();
    match_in(title, &builtin)
}

/// The section line `line` (from 1) belongs to, and the heading that said so.
pub(crate) fn section_at(text: &str, line: usize, known: &[String], appendix: bool) -> (Option<String>, Option<String>) {
    if appendix {
        return (Some("appendix".to_string()), None);
    }
    let heads = headings_up_to(text, line);
    if let Some((_, title, _, _)) = heads.iter().rev().find(|(_, _, a, _)| *a) {
        return (Some("appendix".to_string()), Some(title.clone()));
    }
    let mut depth = 7usize;
    for (level, title, _, label) in heads.into_iter().rev() {
        if level >= depth {
            continue;
        }
        depth = level;
        let spaced = label.replace('-', " ");
        let hit = label_section(&label, known)
            .or_else(|| match_section(&title, known))
            .or_else(|| match_section(&spaced, known))
            .map(str::to_string);
        if hit.is_some() {
            return (hit, Some(title));
        }
    }
    (None, None)
}

/// The heading right above the line, to say that it names no section.
pub(crate) fn heading_at(text: &str, line: usize) -> Option<String> {
    headings_up_to(text, line).pop().map(|(_, title, _, _)| title)
}

// ---------------------------------------------------------------- Flag matching

pub(crate) struct FlagRule {
    pub id: String,
    pub title: String,
    /// The file's id (`pack/file`).
    pub file: String,
    pub sections: Vec<String>,
    pub scope: String,
    pub stage: String,
    pub patterns: Vec<(String, PyRe)>,
    pub counts: Vec<(CountSpec, PyRe)>,
}

impl FlagRule {
    pub(crate) fn covers(&self, section: Option<&str>) -> bool {
        self.sections.iter().any(|s| s == "all" || Some(s.as_str()) == section)
    }
}

/// A pattern of a pack: compiled, or what Python says is wrong with it.
fn compiled(src: &str) -> Res<Result<PyRe, String>> {
    match PyRe::new(src, false) {
        Ok(re) => Ok(Ok(re)),
        Err(PyReError::Invalid(why)) => Ok(Err(why)),
        // what Python might still make of it is not worth the whole command: the other rules go on
        Err(PyReError::Unsure(why)) => {
            Ok(Err(tr_pairs("Octavo does not read it: {why}", crate::i18n::language(), &[("why", why)])))
        }
    }
}

/// The Flags and Counts of the rules this manuscript uses, and a warning for each that is no pattern.
pub(crate) fn flags(files: &[PackFile], lang: &str) -> Res<(Vec<FlagRule>, Vec<String>)> {
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    for f in files.iter().filter(|f| f.kind == "rules" && f.excluded.is_none()) {
        for it in f.items.iter().filter(|it| !it.off && it.replaced_by.is_none()) {
            let mut wrong = |en: &str, src: &str, why: String| {
                warnings.push(say(
                    en,
                    lang,
                    [
                        ("file", path_text(&f.path).into()),
                        ("title", it.title.clone().into()),
                        ("pattern", src.into()),
                        ("why", why.into()),
                    ],
                ));
            };
            let mut patterns = Vec::new();
            for src in &it.flags {
                match compiled(src)? {
                    Ok(re) => patterns.push((src.clone(), re)),
                    Err(why) => wrong(
                        "{file}: the Flag under \"{title}\" is not a regular expression ({pattern}: {why})",
                        src,
                        why,
                    ),
                }
            }
            let mut counts = Vec::new();
            for c in &it.counts {
                match compiled(&c.pattern)? {
                    Ok(re) => counts.push((c.clone(), re)),
                    Err(why) => wrong(
                        "{file}: the Count under \"{title}\" is not a regular expression ({pattern}: {why})",
                        &c.pattern,
                        why,
                    ),
                }
            }
            if !patterns.is_empty() || !counts.is_empty() {
                out.push(FlagRule {
                    id: it.id.clone(),
                    title: it.title.clone(),
                    file: f.id.clone(),
                    sections: it.sections.clone(),
                    scope: it.scope.clone(),
                    stage: it.stage.clone(),
                    patterns,
                    counts,
                });
            }
        }
    }
    Ok((out, warnings))
}

/// The line, or 110 characters of it around the match (`start` in characters).
pub(crate) fn excerpt(line: &str, start: usize) -> String {
    const LONG: usize = 110;
    let line = line.trim_end_matches(is_py_ws);
    let all: Vec<char> = line.chars().collect();
    if all.len() <= LONG {
        return py_strip(line).to_string();
    }
    let a = start.saturating_sub(LONG / 3).min(all.len() - LONG);
    let b = a + LONG;
    let shown: String = all[a..b].iter().collect();
    format!(
        "{}{}{}",
        if a > 0 { "…" } else { "" },
        py_strip(&shown),
        if b < all.len() { "…" } else { "" }
    )
}

pub(crate) fn mask_not_text(raw: &str) -> String {
    NOT_TEXT_RE
        .replace_all(raw, |caps: &fancy_regex::Captures<'_>| {
            " ".repeat(caps[0].chars().count())
        })
        .into_owned()
}

#[derive(Clone)]
pub(crate) struct FlagHit {
    pub line: usize,
    pub found: String,
    pub text: String,
}

/// The lines each rule's Flag matches (once a line), by the rule's id. Headings, code, comments and
/// formulas are not read.
fn find_flags(
    text: &str,
    rules: &[FlagRule],
    known: &[String],
    appendix: bool,
) -> Res<HashMap<String, Vec<FlagHit>>> {
    let start = md::front_matter_end(text).map_or(0, |end| text[..end].matches('\n').count());
    let mut out: HashMap<String, Vec<FlagHit>> = HashMap::new();
    let mut fence: Option<String> = None;
    let mut comment = false;
    let mut math = false;
    let mut section = section_at(text, start, known, appendix).0;

    for (i, line) in text.split('\n').enumerate().skip(start) {
        let mut raw = std::borrow::Cow::Borrowed(line);
        let s = py_strip(line);
        if let Some(ref f) = fence {
            if s.starts_with(f.as_str()) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = FENCE_RUN.captures(line) {
            fence = Some(f[1].to_string());
            continue;
        }
        if comment {
            let Some(at) = line.find("-->") else {
                continue;
            };
            comment = false;
            raw = format!("{}{}", " ".repeat(chars(&line[..at + 3])), &line[at + 3..]).into();
        }
        // `s` stays the line as it was read, before the end of a comment is taken off
        if s == "$$" || (s.starts_with("$$") && !s[2..].trim_end_matches(is_py_ws).ends_with("$$")) {
            math = !math;
            continue;
        }
        if math {
            if s.ends_with("$$") {
                math = false;
            }
            continue;
        }
        if HEADING_START.is_match(&raw) {
            section = section_at(text, i + 1, known, appendix).0;
            continue;
        }
        if s.is_empty() || s.starts_with(":::") {
            continue;
        }
        let mut shown = mask_not_text(&raw);
        if let Some(at) = shown.find("<!--") {
            shown.truncate(at);
            comment = true;
        }
        if py_strip(&shown).is_empty() {
            continue;
        }
        for r in rules.iter().filter(|r| r.covers(section.as_deref())) {
            for (_, pat) in &r.patterns {
                if let Some((a, b)) = pat.search(&shown)?
                    && b > a
                {
                    out.entry(r.id.clone()).or_default().push(FlagHit {
                        line: i + 1,
                        found: shown[a..b].to_string(),
                        text: excerpt(&raw, chars(&shown[..a])),
                    });
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// A rule whose Flag matched, and where.
pub(crate) struct FlagRow {
    pub id: String,
    pub title: String,
    pub file: String,
    pub patterns: Vec<String>,
    pub hits: Vec<(String, FlagHit)>,
}

pub(crate) struct FlagReport {
    pub rules: Vec<FlagRow>,
    pub count: usize,
    pub warnings: Vec<String>,
}

/// Where the Flags match in a manuscript and its appendix, or in the file `only`.
pub(crate) fn flag_report(cfg: &Config, doc: &Document, only: Option<&Path>, lang: &str) -> Res<FlagReport> {
    let sel = select_every(cfg, doc, lang)?;
    let (found, warnings) = flags(&sel.files, lang)?;
    let real = |p: &Path| config::py_resolve(p).map_err(|_| "a path that cannot be resolved".to_string());
    let only = only.map(real).transpose()?;
    let mut hits: HashMap<String, Vec<(String, FlagHit)>> = HashMap::new();
    if !found.is_empty() {
        for (name, src, appendix) in cfg.sources() {
            if name != doc.name || (only.is_some() && only.as_deref() != Some(real(&src)?.as_path())) {
                continue;
            }
            for (id, rows) in find_flags(&read_text_universal(&src)?, &found, &sel.sections, appendix)? {
                hits.entry(id).or_default().extend(rows.into_iter().map(|r| (cfg.rel(&src), r)));
            }
        }
    }
    let mut rules = Vec::new();
    for r in found {
        if let Some(rows) = hits.get(&r.id).cloned() {
            rules.push(FlagRow {
                id: r.id,
                title: r.title,
                file: r.file,
                patterns: r.patterns.into_iter().map(|(src, _)| src).collect(),
                hits: rows,
            });
        }
    }
    Ok(FlagReport { count: rules.iter().map(|r| r.hits.len()).sum(), rules, warnings })
}

// ---------------------------------------------------------------- checking the packs

pub(crate) struct Finding {
    pub file: PathBuf,
    pub line: usize,
    pub id: String,
    pub problem: String,
    /// A Flag that matches a good example: worth knowing, not wrong.
    pub note: bool,
    /// About the file rather than an entry (Python writes the keys in another order).
    whole_file: bool,
}

impl Finding {
    pub(crate) fn json(&self) -> Value {
        let level = if self.note { "note" } else { "problem" };
        let mut v = json!({"file": path_text(&self.file), "line": self.line, "id": self.id});
        if self.whole_file {
            v["level"] = json!(level);
        }
        v["problem"] = json!(self.problem);
        v["level"] = json!(level);
        v
    }
}

/// `octavo writing --check`: fields that cannot be read, Flags against their own examples, `Replaces` that
/// name nothing.
pub(crate) fn check_packs(got: &Packs, lang: &str) -> Res<Vec<Finding>> {
    let mut out = Vec::new();
    let mut every: HashSet<String> = HashSet::new();
    let mut rows: Vec<(&'static str, PathBuf, Item)> = Vec::new();
    let known = got.sections();
    for name in got.order() {
        for ((kind, fname), (path, _)) in &got.by_name[&name].files {
            let d = describe(path, lang)?;
            let fid = format!("{name}/{}", stem(fname));
            for mut it in d.items {
                it.id = format!("{fid}#{}", it.slug);
                every.extend(it.names(&fid));
                rows.push((kind, path.clone(), it));
            }
            for sec in d.section.iter().filter(|s| *s != "all" && !known.contains(s)) {
                out.push(Finding {
                    file: path.clone(),
                    line: 1,
                    id: fid.clone(),
                    problem: unknown_section(sec, &known, lang),
                    note: false,
                    whole_file: true,
                });
            }
        }
    }
    for (kind, path, it) in rows {
        let mut found = |problem: String, note: bool| {
            out.push(Finding { file: path.clone(), line: it.line, id: it.id.clone(), problem, note, whole_file: false });
        };
        for p in &it.problems {
            found(p.clone(), false);
        }
        for sec in it.sections.iter().filter(|s| *s != "all" && !known.contains(s)) {
            found(unknown_section(sec, &known, lang), false);
        }
        for target in it.replaces.iter().filter(|t| !every.contains(*t)) {
            let slots = [("target", target.clone().into())];
            found(say("Replaces {target}, but there is no such entry", lang, slots), false);
        }
        if kind != "rules" {
            continue;
        }
        let mut pats = Vec::new();
        for src in &it.flags {
            match compiled(src)? {
                Ok(re) => pats.push(re),
                Err(why) => {
                    let slots = [("pattern", src.clone().into()), ("why", why.into())];
                    found(say("the Flag {pattern} is not a regular expression ({why})", lang, slots), false);
                }
            }
        }
        for c in &it.counts {
            if let Err(why) = compiled(&c.pattern)? {
                let slots = [("pattern", c.pattern.clone().into()), ("why", why.into())];
                found(say("the Count {pattern} is not a regular expression ({why})", lang, slots), false);
            }
        }
        if it.stage == "lookup" && it.flags.is_empty() {
            let en = "Stage: lookup needs a Flag: the entry is read only when its Flag matches the text";
            found(tr(en, lang).to_string(), false);
        }
        if pats.is_empty() {
            continue;
        }
        let hits = |example: &str| -> Res<bool> {
            let shown = mask_not_text(example);
            for p in &pats {
                if p.search(&shown)?.is_some_and(|(a, b)| b > a) {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        for ex in &it.bad {
            if !hits(ex)? {
                let slots = [("text", ex.clone().into())];
                found(say("the Flag misses the Bad example: {text}", lang, slots), false);
            }
        }
        for ex in &it.good {
            if hits(ex)? && it.stage != "lookup" {
                let slots = [("text", ex.clone().into())];
                found(say("the Flag matches the Good example: {text}", lang, slots), true);
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- for `octavo check`

/// What `octavo check` says of the writing rules.
pub struct AuditWriting {
    pub pack_names: Vec<String>,
    pub warnings: Vec<String>,
    pub reread: Vec<(String, usize)>,
}

pub fn audit_collect(cfg: &Config, lang: &str) -> Res<AuditWriting> {
    let all = collect(&cfg.root, Vec::new(), lang)?;
    let mut out = AuditWriting { pack_names: all.names, warnings: all.warnings.clone(), reread: Vec::new() };
    if out.pack_names.is_empty() {
        out.warnings.clear();
        return Ok(out);
    }
    for d in cfg.documents.iter().filter(|d| d.src.is_file()) {
        let sel = select(cfg, d, &Wanted::default(), lang)??;
        for w in sel.warnings.iter().filter(|w| !all.warnings.contains(w)) {
            out.warnings.push(format!("{}: {w}", d.name));
        }
        let report = flag_report(cfg, d, None, lang)?;
        for w in report.warnings {
            if !out.warnings.contains(&w) {
                out.warnings.push(w);
            }
        }
        if report.count > 0 {
            out.reread.push((d.name.clone(), report.count));
        }
    }
    let now = packs(Some(&cfg.root), None, &Vec::new(), lang)?;
    let bad = check_packs(&now, lang)?.iter().filter(|f| !f.note).count();
    if bad > 0 {
        out.warnings.push(say(
            "{n} {n|problem|problems} in the packs (octavo writing --check)",
            lang,
            [("n", bad.into())],
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builtin_sections() -> Vec<String> {
        SECTIONS.iter().map(|&(k, _)| k.to_string()).collect()
    }

    #[test]
    fn heading_above_line_picks_section() {
        let mut known = builtin_sections();
        known.push("case-selection".into());
        let text = "---\ntitle: T\nlang: en\n---\n\n# Introduction\n\nText.\n\n\
                    # Data and Methods\n\nText.\n\n# Results\n\n## Main table\n\n\
                    Text.\n\n# Robustness {.appendix}\n\nText.\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let line = |s: &str| lines.iter().position(|&l| l == s).unwrap() + 1;
        assert_eq!(section_at(text, 2, &known, false), (None, None));
        assert_eq!(section_at(text, line("# Introduction") + 2, &known, false).0.as_deref(), Some("introduction"));
        assert_eq!(
            section_at(text, line("# Data and Methods") + 2, &known, false),
            (Some("design".into()), Some("Data and Methods".into()))
        );
        // Subheading without a section keyword falls back to the enclosing heading.
        assert_eq!(
            section_at(text, line("## Main table") + 2, &known, false),
            (Some("results".into()), Some("Results".into()))
        );
        assert_eq!(section_at(text, lines.len(), &known, false).0.as_deref(), Some("appendix"));
        assert_eq!(section_at(text, 1, &known, true).0.as_deref(), Some("appendix"));
        assert_eq!(match_section("Theory and Hypotheses", &known), Some("theory"));
        assert_eq!(match_section("Case Selection", &known), Some("case-selection"));
        assert_eq!(match_section("Case Selection", &builtin_sections()), Some("design"));
    }

    #[test]
    fn heading_names_section_by_label() {
        let known = builtin_sections();
        let text = "# Adding Capacity When Work Rises {#sec-literature}\n\nA.\n\n\
                    ## How Offices Respond {#sec-theory-2}\n\nB.\n\n\
                    # Where It All Comes From {#sec-data}\n\nC.\n\n\
                    # What We Did First {#sec-intro}\n\nD.\n\n\
                    # Results {#sec-design}\n\nE.\n\n\
                    # A Title With No Hint {#sec-other}\n\n## Deeper\n\nF.\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let at = |body: &str| lines.iter().position(|&l| l == body).unwrap() + 1;
        let got: Vec<Option<String>> = ["A.", "B.", "C.", "D.", "E.", "F."]
            .into_iter()
            .map(|b| section_at(text, at(b), &known, false).0)
            .collect();
        assert_eq!(
            got,
            [
                Some("literature".into()),
                Some("theory".into()),
                Some("design".into()),
                Some("introduction".into()),
                Some("design".into()), // label beats heading words
                None,
            ]
        );
    }
}
