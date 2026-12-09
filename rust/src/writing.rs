//! Writing rules and phrase banks (`octavo/writing.py`), plus `paragraphs.asks`
//! (`octavo/paragraphs.py::asks`), for `octavo check`.
//!
//! Pinned writing packs (`name@ref` in `writing` or `extends`) are refused so Python runs `git`
//! and populates `~/.cache/octavo/writing/`. Invalid `Flag:`/`Count:` regexes that would emit
//! Python's `re.error` text in warnings are also refused.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value};

use crate::build::templates;
use crate::cli_json::{read_text_universal, slot_map, tr, tr_slots};
use crate::config::{self, Config, Document};
use crate::prepare::md;
use crate::prepare::preprocess::{py_str, py_strip};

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

static SLUG_NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w]+").unwrap());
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
    LazyLock::new(|| Regex::new(r"\{[^}]*#(?:sec-)?([\w-]+)[^}]*\}\s*$").unwrap());
static HEADING_ATTR_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\{[^}]*\}\s*$").unwrap());
static HEADING_APPENDIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{[^}]*\.appendix\b").unwrap());
static NOT_TEXT_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(
        r"<!--.*?-->|`+[^`\n]+`+|\{\{.*?\}\}|\[[^\]\n]*@[^\]\n]*\]|(?<![\w.])-?@[\w:.#$%&+?<>~/-]+|\{[^}\n]*\}|(?<=\])\([^)\n]*\)",
    )
    .unwrap()
});
static ASK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<!--\s*ask\s*:(.*?)-->").unwrap());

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
struct CountSpec {
    pattern: String,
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

fn entry_meta(block: &str, lang: &str) -> EntryMeta {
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
                        out.counts.push(CountSpec {
                            pattern: unquote_backticks(&c["pat"]),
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
    out
}

#[derive(Debug, Clone)]
struct DescribedItem {
    id: String,
    slug: String,
    aliases: Vec<String>,
    stage: String,
    sections: Vec<String>,
    replaces: Vec<String>,
    flags: Vec<String>,
    counts: Vec<CountSpec>,
    bad: Vec<String>,
    problems: Vec<String>,
    off: bool,
    skipped: Option<&'static str>,
    replaced_by: Option<String>,
}

#[derive(Debug, Clone)]
struct DescribedFile {
    lang: String,
    applies: Vec<String>,
    section: Vec<String>,
    items: Vec<DescribedItem>,
    // filled by select()
    kind: &'static str,
    id: String,
    used: bool,
    skipped: Option<&'static str>,
    excluded: Option<&'static str>,
}

fn meta_str(meta: &Map<String, Value>, key: &str) -> String {
    match meta.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(v) => py_str(v),
    }
}

fn describe(path: &Path, lang: &str) -> Result<DescribedFile, &'static str> {
    let text = read_text_universal(path)?;
    let (meta, body) = md::split_front_matter(&text);
    let (_, entries) = split_entries(&body);

    let fstage_raw = normalize_stage(&meta_str(&meta, "stage"));
    let fstage = if STAGES.contains(&fstage_raw.as_str()) {
        fstage_raw
    } else {
        "draft".to_string()
    };
    let fsections = {
        let s = as_list(meta.get("section"));
        if s.is_empty() { vec!["all".to_string()] } else { s }
    };
    let applies = {
        let a = as_list(meta.get("applies"));
        if a.is_empty() { vec!["all".to_string()] } else { a }
    };

    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut items = Vec::with_capacity(entries.len());
    for (title, block, _line) in entries {
        let mut em = entry_meta(&block, lang);
        let made = slug(&title);
        let mut s = if em.id.is_empty() {
            made.clone()
        } else {
            em.id.clone()
        };
        let count = seen.entry(s.clone()).or_insert(0);
        *count += 1;
        let c = *count;
        if c > 1 {
            if !em.id.is_empty() {
                em.problems.push(tr_slots(
                    "Id {id} is used twice in this file",
                    lang,
                    &slot_map(&[("id", Value::String(em.id.clone()))]),
                ));
            }
            s = format!("{s}-{c}");
        }
        let mut aliases: Vec<String> = Vec::new();
        let mut seen_a: HashSet<String> = HashSet::new();
        for a in em.aliases.into_iter().chain(
            if !em.id.is_empty() && made != s {
                Some(made)
            } else {
                None
            },
        ) {
            if a != s && seen_a.insert(a.clone()) {
                aliases.push(a);
            }
        }
        items.push(DescribedItem {
            id: String::new(),
            slug: s,
            aliases,
            stage: if em.stage.is_empty() {
                fstage.clone()
            } else {
                em.stage
            },
            sections: if em.section.is_empty() {
                fsections.clone()
            } else {
                em.section
            },
            replaces: em.replaces,
            flags: em.flags,
            counts: em.counts,
            bad: em.bad,
            problems: em.problems,
            off: false,
            skipped: None,
            replaced_by: None,
        });
    }

    Ok(DescribedFile {
        lang: meta_str(&meta, "lang"),
        applies,
        section: fsections,
        items,
        kind: "",
        id: String::new(),
        used: false,
        skipped: None,
        excluded: None,
    })
}

fn split_pins(wanted: Option<&Value>) -> (Option<Vec<String>>, BTreeMap<String, String>) {
    let Some(v) = wanted else {
        return (None, BTreeMap::new());
    };
    if v.is_null() {
        return (None, BTreeMap::new());
    }
    let mut names = Vec::new();
    let mut pins = BTreeMap::new();
    for x in as_list(Some(v)) {
        if let Some(m) = PIN_RE.captures(&x) {
            let name = m["name"].to_string();
            let rf = m["ref"].to_string();
            names.push(name.clone());
            pins.entry(name).or_insert(rf);
        } else {
            names.push(x);
        }
    }
    (Some(names), pins)
}

#[derive(Debug, Clone)]
struct Pack {
    extends: Vec<String>,
    extends_pins: BTreeMap<String, String>,
    sections: Vec<String>,
    files: BTreeMap<(&'static str, String), (PathBuf, &'static str)>,
}

struct DiscoveredPacks {
    packs: BTreeMap<String, Pack>,
    /// Pack names in Python `dict` insertion (discovery) order, used by `known_sections`.
    discovery_order: Vec<String>,
}

fn discover_packs(root: &Path) -> Result<DiscoveredPacks, &'static str> {
    let mut out: BTreeMap<String, Pack> = BTreeMap::new();
    let mut discovery_order: Vec<String> = Vec::new();

    let mut add_pack = |name: String, where_: &'static str, d: &Path| -> Result<(), &'static str> {
        if !out.contains_key(&name) {
            discovery_order.push(name.clone());
        }
        let p = out.entry(name.clone()).or_insert_with(|| Pack {
            extends: Vec::new(),
            extends_pins: BTreeMap::new(),
            sections: Vec::new(),
            files: BTreeMap::new(),
        });
        let meta_file = d.join("pack.md");
        if name != LOCAL && meta_file.is_file() {
            let text = read_text_universal(&meta_file)?;
            let (meta, _) = md::split_front_matter(&text);
            let ext_raw = as_list(meta.get("extends"));
            let (ext, ext_pins) =
                split_pins(Some(&Value::Array(ext_raw.into_iter().map(Value::String).collect())));
            p.extends = ext.unwrap_or_default();
            p.extends_pins = ext_pins;
            p.sections = as_list(meta.get("sections"));
        }
        for kind in KINDS {
            let kdir = d.join(kind);
            if kdir.is_dir() {
                let Ok(rd) = fs::read_dir(&kdir) else {
                    continue;
                };
                let mut md_files: Vec<(String, PathBuf)> = rd
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter_map(|p| {
                        let fname = p.file_name()?.to_string_lossy().into_owned();
                        if fname.ends_with(".md") && fname.to_lowercase() != "readme.md" {
                            Some((fname, p))
                        } else {
                            None
                        }
                    })
                    .collect();
                md_files.sort_by(|a, b| a.0.cmp(&b.0));
                for (fname, fpath) in md_files {
                    p.files.insert((kind, fname), (fpath, where_));
                }
            }
        }
        Ok(())
    };

    for (where_, base) in bases(root) {
        if !base.is_dir() {
            continue;
        }
        if KINDS.iter().any(|k| base.join(k).is_dir()) {
            add_pack(LOCAL.to_string(), where_, &base)?;
        }
        let Ok(rd) = fs::read_dir(&base) else {
            continue;
        };
        let mut dirs: Vec<(String, PathBuf)> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter_map(|p| {
                if !p.is_dir() {
                    return None;
                }
                let name = p.file_name()?.to_string_lossy().into_owned();
                if name.starts_with('.') || KINDS.contains(&name.as_str()) {
                    return None;
                }
                if p.join("pack.md").is_file() || KINDS.iter().any(|k| p.join(k).is_dir()) {
                    Some((name, p))
                } else {
                    None
                }
            })
            .collect();
        dirs.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, d) in dirs {
            add_pack(name, where_, &d)?;
        }
    }
    Ok(DiscoveredPacks {
        packs: out,
        discovery_order,
    })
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

fn known_sections(got: &DiscoveredPacks) -> Vec<String> {
    let mut out: Vec<String> = SECTIONS.iter().map(|&(k, _)| k.to_string()).collect();
    for name in &got.discovery_order {
        if let Some(p) = got.packs.get(name) {
            for s in &p.sections {
                if !out.contains(s) {
                    out.push(s.clone());
                }
            }
        }
    }
    out
}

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

fn item_names(fid: &str, it: &DescribedItem) -> Vec<String> {
    let stem = fid.split_once('/').map_or(fid, |(_, s)| s);
    let mut out = Vec::new();
    for n in std::iter::once(&it.slug).chain(it.aliases.iter()) {
        out.push(format!("{fid}#{n}"));
    }
    for n in std::iter::once(&it.slug).chain(it.aliases.iter()) {
        out.push(format!("{stem}#{n}"));
    }
    out
}

fn apply_replaces(out_files: &mut [DescribedFile], warnings: &mut Vec<String>, lang: &str) {
    // Map target name -> (file_idx, item_idx)
    let mut where_map: HashMap<String, (usize, usize)> = HashMap::new();
    for (fi, f) in out_files.iter().enumerate() {
        for (ii, it) in f.items.iter().enumerate() {
            for n in item_names(&f.id, it) {
                where_map.entry(n).or_insert((fi, ii));
            }
        }
    }
    let mut to_mark: Vec<(usize, usize, String)> = Vec::new();
    for (fi, f) in out_files.iter().enumerate() {
        if f.excluded.is_some() {
            continue;
        }
        for (ii, it) in f.items.iter().enumerate() {
            if it.off {
                continue;
            }
            for target in &it.replaces {
                match where_map.get(target) {
                    None => {
                        warnings.push(tr_slots(
                            "{id}: Replaces {target}, but there is no such entry",
                            lang,
                            &slot_map(&[
                                ("id", Value::String(it.id.clone())),
                                ("target", Value::String(target.clone())),
                            ]),
                        ));
                    }
                    Some(&(tfi, tii)) if (tfi, tii) != (fi, ii) => {
                        to_mark.push((tfi, tii, it.id.clone()));
                    }
                    _ => {}
                }
            }
        }
    }
    for (tfi, tii, replacer) in to_mark {
        let hit = &mut out_files[tfi].items[tii];
        hit.replaced_by = Some(replacer);
        if hit.skipped.is_none() {
            hit.skipped = Some("replaced");
        }
    }
    for f in out_files.iter_mut() {
        if f.used
            && !f.items.is_empty()
            && f.items.iter().all(|it| it.skipped.is_some() || it.off)
            && f.items.iter().any(|it| it.skipped == Some("replaced"))
        {
            f.used = false;
            f.skipped = Some("replaced");
        }
    }
}

struct Selected {
    sections: Vec<String>,
    files: Vec<DescribedFile>,
    warnings: Vec<String>,
}

fn select_for_doc(
    cfg: &Config,
    doc: &Document,
    every: bool,
    lang: &str,
) -> Result<Selected, &'static str> {
    let view = cfg
        .for_document(doc)
        .map_err(|_| "config::for_document refused")?;
    let own = config::doc_settings(&doc.src, None).map_err(|_| "config::doc_settings refused")?;
    let (wanted, pins) = split_pins(view.values.get("writing"));
    if !pins.is_empty() {
        return Err("pinned writing pack");
    }
    let discovered = discover_packs(&cfg.root)?;
    let got = &discovered.packs;
    let (order, mut warnings) = choose(got, wanted.as_deref(), lang);
    for name in &order {
        if got
            .get(name)
            .is_some_and(|p| !p.extends_pins.is_empty())
        {
            return Err("pinned writing pack");
        }
    }
    if wanted.is_none() {
        let mut ew = extends_warnings(got, lang);
        ew.extend(warnings);
        warnings = ew;
    }

    let mut off: Vec<String> = Vec::new();
    let mut seen_off: HashSet<String> = HashSet::new();
    for x in as_list(cfg.values.get("writing_off"))
        .into_iter()
        .chain(as_list(own.get("writing_off")))
    {
        if seen_off.insert(x.clone()) {
            off.push(x);
        }
    }

    let known = known_sections(&discovered);
    let dk = doc_kinds(doc);
    let doc_lang = view
        .values
        .get("lang")
        .and_then(Value::as_str)
        .unwrap_or("");

    let mut out_files: Vec<DescribedFile> = Vec::new();
    for name in &order {
        let pack = &got[name];
        let mut entries: Vec<((&'static str, &str), &Path)> = pack
            .files
            .iter()
            .map(|((k, f), (p, _))| ((*k, f.as_str()), p.as_path()))
            .collect();
        entries.sort_by_key(|((k, f), _)| {
            let ki = KINDS.iter().position(|x| x == k).unwrap_or(99);
            (ki, *f)
        });
        for ((kind, fname), path) in entries {
            let mut d = describe(path, lang)?;
            let stem = Path::new(fname)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let fid = format!("{name}/{stem}");
            let mut reason: Option<&'static str> = None;
            if !d.applies.iter().any(|a| a == "all")
                && !d.applies.iter().any(|a| dk.contains(a.as_str()))
            {
                reason = Some("applies");
            } else if !d.lang.is_empty() && !doc_lang.is_empty() && d.lang != doc_lang {
                reason = Some("lang");
            } else if off.iter().any(|x| x == &fid || x == &stem) {
                reason = Some("off");
            }
            for it in &mut d.items {
                it.id = format!("{fid}#{}", it.slug);
                it.off = std::iter::once(&it.slug)
                    .chain(it.aliases.iter())
                    .any(|n| {
                        let a = format!("{fid}#{n}");
                        let b = format!("{stem}#{n}");
                        off.iter().any(|x| x == &a || x == &b)
                    });
                it.skipped = None;
                if every {
                    continue;
                }
                if kind == "rules" && it.stage == "revise" {
                    it.skipped = Some("stage");
                } else if kind == "rules" && it.stage == "lookup" {
                    it.skipped = Some("lookup");
                } else if !it.sections.iter().any(|s| s == "all") {
                    it.skipped = Some("section");
                }
            }
            if reason.is_none() && !every {
                if d.items.is_empty() {
                    if !d.section.iter().any(|s| s == "all") {
                        reason = Some("section");
                    }
                } else if d.items.iter().all(|it| it.skipped.is_some()) {
                    for w in ["section", "always", "stage", "lookup"] {
                        if d.items.iter().any(|it| it.skipped == Some(w)) {
                            reason = Some(w);
                            break;
                        }
                    }
                }
            }
            d.kind = kind;
            d.id = fid;
            d.used = reason.is_none();
            d.skipped = reason;
            d.excluded = match reason {
                Some("applies" | "lang" | "off") => reason,
                _ => None,
            };
            out_files.push(d);
        }
    }

    apply_replaces(&mut out_files, &mut warnings, lang);

    for x in &off {
        let matched = out_files.iter().any(|f| {
            let stem = f.id.split_once('/').map_or(f.id.as_str(), |(_, s)| s);
            x == &f.id
                || x == stem
                || f.items
                    .iter()
                    .any(|it| item_names(&f.id, it).iter().any(|n| n == x))
        });
        if !matched {
            warnings.push(tr_slots(
                "writing_off names nothing: {id}",
                lang,
                &slot_map(&[("id", Value::String(x.clone()))]),
            ));
        }
    }

    Ok(Selected {
        sections: known,
        files: out_files,
        warnings,
    })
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

fn section_at(text: &str, line: usize, known: &[String], appendix: bool) -> Option<String> {
    if appendix {
        return Some("appendix".to_string());
    }
    let heads = headings_up_to(text, line);
    if heads.iter().any(|&(_, _, a, _)| a) {
        return Some("appendix".to_string());
    }
    let mut depth = 7usize;
    for (level, title, _, label) in heads.into_iter().rev() {
        if level >= depth {
            continue;
        }
        depth = level;
        let label_spaced = label.replace('-', " ");
        if let Some(s) = label_section(&label, known)
            .or_else(|| match_section(&title, known))
            .or_else(|| match_section(&label_spaced, known))
        {
            return Some(s.to_string());
        }
    }
    None
}

// ---------------------------------------------------------------- Flag matching

struct FlagSpec {
    id: String,
    sections: Vec<String>,
    patterns: Vec<FancyRegex>,
}

fn compile_flags(sel: &Selected) -> Result<Vec<FlagSpec>, &'static str> {
    let mut out = Vec::new();
    for f in &sel.files {
        if f.kind != "rules" || f.excluded.is_some() {
            continue;
        }
        for it in &f.items {
            if it.off || it.replaced_by.is_some() {
                continue;
            }
            let mut pats = Vec::new();
            for src in &it.flags {
                match FancyRegex::new(src) {
                    Ok(re) => pats.push(re),
                    Err(_) => return Err("invalid Flag regex in writing pack"),
                }
            }
            let mut has_counts = false;
            for c in &it.counts {
                match FancyRegex::new(&c.pattern) {
                    Ok(_) => has_counts = true,
                    Err(_) => return Err("invalid Count regex in writing pack"),
                }
            }
            if !pats.is_empty() || has_counts {
                out.push(FlagSpec {
                    id: it.id.clone(),
                    sections: if it.sections.is_empty() {
                        f.section.clone()
                    } else {
                        it.sections.clone()
                    },
                    patterns: pats,
                });
            }
        }
    }
    Ok(out)
}

fn mask_not_text(raw: &str) -> String {
    NOT_TEXT_RE
        .replace_all(raw, |caps: &fancy_regex::Captures<'_>| {
            " ".repeat(caps[0].chars().count())
        })
        .into_owned()
}

fn count_flag_hits(
    text: &str,
    found: &[FlagSpec],
    known: &[String],
    appendix: bool,
) -> HashMap<String, usize> {
    let lines: Vec<&str> = text.split('\n').collect();
    let start = md::front_matter_end(text)
        .map(|end| text[..end].matches('\n').count())
        .unwrap_or(0);
    let mut out: HashMap<String, usize> = HashMap::new();
    let mut fence: Option<String> = None;
    let mut comment = false;
    let mut math = false;
    let mut section = section_at(text, start, known, appendix);

    for (i, &orig_raw) in lines.iter().enumerate().skip(start) {
        let raw_owned: String;
        let mut raw = orig_raw;
        let s = py_strip(raw);
        if let Some(ref f) = fence {
            if s.starts_with(f.as_str()) {
                fence = None;
            }
            continue;
        }
        if let Some(f) = FENCE_RUN.captures(raw) {
            fence = Some(f[1].to_string());
            continue;
        }
        if comment {
            let Some(pos) = raw.find("-->") else {
                continue;
            };
            comment = false;
            let after = pos + 3;
            let char_prefix = raw[..after].chars().count();
            raw_owned = format!("{}{}", " ".repeat(char_prefix), &raw[after..]);
            raw = &raw_owned;
        }
        let s = py_strip(raw);
        if s == "$$" || (s.starts_with("$$") && !s[2..].trim_end().ends_with("$$")) {
            math = !math;
            continue;
        }
        if math {
            if s.ends_with("$$") {
                math = false;
            }
            continue;
        }
        if HEADING_START.is_match(raw) {
            section = section_at(text, i + 1, known, appendix);
            continue;
        }
        if s.is_empty() || s.starts_with(":::") {
            continue;
        }
        let mut shown = mask_not_text(raw);
        if let Some(pos) = shown.find("<!--") {
            shown.truncate(pos);
            comment = true;
        }
        if py_strip(&shown).is_empty() {
            continue;
        }
        for fl in found {
            if !fl.sections.iter().any(|x| x == "all")
                && !section
                    .as_deref()
                    .is_some_and(|sec| fl.sections.iter().any(|x| x == sec))
            {
                continue;
            }
            for pat in &fl.patterns {
                if let Ok(Some(m)) = pat.find(&shown)
                    && !m.as_str().is_empty()
                {
                    *out.entry(fl.id.clone()).or_insert(0) += 1;
                    break;
                }
            }
        }
    }
    out
}

fn check_packs_problem_count(
    discovered: &DiscoveredPacks,
    lang: &str,
) -> Result<usize, &'static str> {
    let got = &discovered.packs;
    let mut problems = 0usize;
    let mut every: HashSet<String> = HashSet::new();
    let mut rows: Vec<(&'static str, DescribedItem)> = Vec::new();
    let known = known_sections(discovered);

    for name in default_order(got) {
        let pack = &got[&name];
        for ((kind, fname), (path, _)) in &pack.files {
            let mut d = describe(path, lang)?;
            let stem = Path::new(fname)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let fid = format!("{name}/{stem}");
            for mut it in d.items.drain(..) {
                it.id = format!("{fid}#{}", it.slug);
                for n in item_names(&fid, &it) {
                    every.insert(n);
                }
                rows.push((*kind, it));
            }
            for sec in &d.section {
                if sec != "all" && !known.contains(sec) {
                    problems += 1;
                }
            }
        }
    }

    for (kind, it) in rows {
        problems += it.problems.len();
        for sec in &it.sections {
            if sec != "all" && !known.contains(sec) {
                problems += 1;
            }
        }
        for target in &it.replaces {
            if !every.contains(target) {
                problems += 1;
            }
        }
        if kind != "rules" {
            continue;
        }
        let mut pats: Vec<FancyRegex> = Vec::new();
        for src in &it.flags {
            match FancyRegex::new(src) {
                Ok(re) => pats.push(re),
                Err(_) => problems += 1,
            }
        }
        for c in &it.counts {
            if FancyRegex::new(&c.pattern).is_err() {
                problems += 1;
            }
        }
        if it.stage == "lookup" && it.flags.is_empty() {
            problems += 1;
        }
        if pats.is_empty() {
            continue;
        }
        for ex in &it.bad {
            let shown = mask_not_text(ex);
            let matched = pats
                .iter()
                .any(|p| p.find(&shown).ok().flatten().is_some_and(|m| !m.as_str().is_empty()));
            if !matched {
                problems += 1;
            }
        }
    }
    Ok(problems)
}

// ---------------------------------------------------------------- Public audit interface

/// Everything `octavo/audit.py::collect` needs from `writing.py`.
pub struct AuditWriting {
    pub pack_names: Vec<String>,
    pub warnings: Vec<String>,
    pub reread: Vec<(String, usize)>,
}

pub fn audit_collect(cfg: &Config, lang: &str) -> Result<AuditWriting, &'static str> {
    let discovered = discover_packs(&cfg.root)?;
    let got = &discovered.packs;
    let order = default_order(got);
    for name in &order {
        if got
            .get(name)
            .is_some_and(|p| !p.extends_pins.is_empty())
        {
            return Err("pinned writing pack");
        }
    }
    if order.is_empty() {
        return Ok(AuditWriting {
            pack_names: Vec::new(),
            warnings: Vec::new(),
            reread: Vec::new(),
        });
    }

    let known = known_sections(&discovered);
    let valid: HashSet<&str> = known
        .iter()
        .map(String::as_str)
        .chain(std::iter::once("all"))
        .collect();
    let mut base_warnings = extends_warnings(got, lang);
    for name in &order {
        for ((_, _), (path, _)) in &got[name].files {
            let d = describe(path, lang)?;
            for s in &d.section {
                if !valid.contains(s.as_str()) {
                    base_warnings.push(tr_slots(
                        "{file}: unknown section {name} (sections: {names})",
                        lang,
                        &slot_map(&[
                            ("file", Value::String(path.to_string_lossy().into_owned())),
                            ("name", Value::String(s.clone())),
                            ("names", Value::String(known.join(", "))),
                        ]),
                    ));
                }
            }
        }
    }

    let mut warns = base_warnings.clone();
    let mut reread: Vec<(String, usize)> = Vec::new();
    let sources = cfg.sources();

    for d in &cfg.documents {
        if !d.src.is_file() {
            continue;
        }
        let sel = select_for_doc(cfg, d, false, lang)?;
        for w in sel.warnings {
            if !base_warnings.contains(&w) {
                warns.push(format!("{}: {w}", d.name));
            }
        }
        let sel_every = select_for_doc(cfg, d, true, lang)?;
        let found = compile_flags(&sel_every)?;
        let mut total_hits = 0usize;
        if !found.is_empty() {
            let mut hits_by_rule: HashMap<String, usize> = HashMap::new();
            for (name, src, is_app) in &sources {
                if name != &d.name {
                    continue;
                }
                let text = read_text_universal(src)?;
                let got_hits = count_flag_hits(&text, &found, &sel_every.sections, *is_app);
                for (rid, n) in got_hits {
                    *hits_by_rule.entry(rid).or_insert(0) += n;
                }
            }
            for fl in &found {
                if let Some(&n) = hits_by_rule.get(&fl.id) {
                    total_hits += n;
                }
            }
        }
        if total_hits > 0 {
            reread.push((d.name.clone(), total_hits));
        }
    }

    let bad_count = check_packs_problem_count(&discovered, lang)?;
    if bad_count > 0 {
        warns.push(tr_slots(
            "{n} {n|problem|problems} in the packs (octavo writing --check)",
            lang,
            &slot_map(&[("n", Value::from(bad_count))]),
        ));
    }

    Ok(AuditWriting {
        pack_names: order,
        warnings: warns,
        reread,
    })
}

/// Port of `octavo/paragraphs.py::asks`: `<!-- ask: ... -->` comments outside code fences.
pub fn asks(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let start = md::front_matter_end(text)
        .map(|end| text[..end].matches('\n').count())
        .unwrap_or(0);
    let mut out = Vec::new();
    let mut fence: Option<String> = None;
    let mut i = start;
    while i < lines.len() {
        let raw = lines[i];
        let s = py_strip(raw);
        if let Some(ref f) = fence {
            if s.starts_with(f.as_str()) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(f) = FENCE_RUN.captures(raw) {
            fence = Some(f[1].to_string());
            i += 1;
            continue;
        }
        if let Some(open_pos) = raw.find("<!--") {
            let mut j = i;
            let mut chunk = raw.to_string();
            while !chunk[open_pos..].contains("-->") && j + 1 < lines.len() {
                j += 1;
                chunk.push('\n');
                chunk.push_str(lines[j]);
            }
            for mm in ASK_RE.captures_iter(&chunk) {
                let m0 = mm.get(0).unwrap();
                let at = i + 1 + chunk[..m0.start()].matches('\n').count();
                let body = mm[1].split_whitespace().collect::<Vec<_>>().join(" ");
                out.push((at, body));
            }
            i = j + 1;
            continue;
        }
        i += 1;
    }
    out
}
