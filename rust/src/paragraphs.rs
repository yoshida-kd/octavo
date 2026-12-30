//! The plan of a manuscript's paragraphs: the marks `<!-- para: kind | claim -->`,
//! the entries of a phrase bank as kinds of paragraph, and `octavo outline` with and without `--paragraphs`.

use std::collections::{HashMap, HashSet};
use std::process::ExitCode;
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;
use serde_json::{Value, json};

use crate::build::tag_for;
use crate::cli_json::{read_text_universal, tr};
use crate::argparse::{self, Given};
use crate::cmdkit::{Said, chars, refuse, say};
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_strip};
use crate::pyre::{self, PyRe, PyReError};
use crate::writing::{self, Kinds, Res};

static PARA_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*<!--\s*para\s*:").unwrap());
static PARA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<!--\s*para\s*:(.*?)-->").unwrap());
static ASK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<!--\s*ask\s*:(.*?)-->").unwrap());
static POSITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*[-*+]\s+(Open|Body|Close)\s*:\s*(.*)$").unwrap());
static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*[-*+]\s+(.*)$").unwrap());
static FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(When|Note|Source|Contains|Repeat|場面|注意|出典|繰り返し)\s*[:：]\s*(.*)$").unwrap()
});
const YES: [&str; 5] = ["yes", "true", "ok", "はい", "可"];
/// `<!-- para: + -->`: the mark above goes on.
pub(crate) const CONTINUES: &str = "+";
static NOT_PROSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:```|~~~|[-*+]\s|\d+[.)]\s|\||!\[|:\s|\\|\[\^[^\]]*\]:|<|>|\$\$|\{\{<)").unwrap()
});
const ABBREVIATIONS: [&str; 19] = [
    "e.g.", "i.e.", "et al.", "cf.", "vs.", "etc.", "Fig.", "Figs.", "Eq.", "No.", "pp.", "p.", "Ch.", "Sec.",
    "Vol.", "Mr.", "Ms.", "Dr.", "St.",
];
const ABBREVIATED_STATES: [&str; 2] = ["U.S.", "U.K."];
static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(```+|~~~+)").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.+?)\s*$").unwrap());
static ATTR_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\{[^}]*\}\s*$").unwrap());
static STOP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[.!?]["'”’)\]]*"#).unwrap());
static NEXT_SENTENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s+["“(\[]?[A-Z0-9]"#).unwrap());
static INITIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|\s)[A-Z]\.$").unwrap());
static QUOTE_MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:>\s?)+").unwrap());
static LIST_MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[-*+]|\d+[.)])\s+").unwrap());
static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"〈([^〉]*)〉").unwrap());
static WORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z]{2,}|[\x{3040}-\x{9fff}]{2,}").unwrap());
static WORD_COUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+)(?:\s*[-–:,]\s*(\d*))?$").unwrap());

/// One paragraph of a manuscript, or a mark still without its text.
#[derive(Debug, Clone, Default)]
pub(crate) struct Para {
    /// The mark's line; `None` without a mark.
    pub line: Option<usize>,
    pub end_line: Option<usize>,
    pub kind: Option<String>,
    pub also: Vec<String>,
    pub claim: Option<String>,
    pub continues: bool,
    pub body_line: Option<usize>,
    pub body_end: Option<usize>,
    pub body: String,
    pub prose: bool,
    /// The mark stands right under a line of text: pandoc would join the two paragraphs.
    pub joined: bool,
    pub heading: Option<String>,
    pub heading_line: Option<usize>,
    pub heading_level: usize,
}

impl Para {
    pub(crate) fn at(&self) -> usize {
        self.line.or(self.body_line).unwrap_or(0)
    }
}

fn squeeze(s: &str) -> String {
    s.split(is_py_ws).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The inside of a mark as (kind, claim).
fn split_mark(inner: &str) -> (String, String) {
    let inner = squeeze(inner);
    let (kind, claim) = inner.split_once('|').unwrap_or((&inner, ""));
    (py_strip(kind).to_string(), py_strip(claim).to_string())
}

fn front_matter_lines(text: &str) -> usize {
    md::front_matter_end(text).map_or(0, |end| text[..end].matches('\n').count())
}

pub(crate) fn parse(text: &str) -> Vec<Para> {
    let text = &md::blank_locks(text);
    let lines: Vec<&str> = text.split('\n').collect();
    let mut paras: Vec<Para> = Vec::new();
    // the paragraphs under way take their heading from here
    let mut heading: (Option<String>, Option<usize>, usize) = (None, None, 0);
    let mut block: Vec<(usize, &str)> = Vec::new();
    let mut pending: Option<Para> = None;
    let mut fence: Option<String> = None;
    let mut math = false;
    let mut after_text = false;

    let new = |heading: &(Option<String>, Option<usize>, usize)| Para {
        heading: heading.0.clone(),
        heading_line: heading.1,
        heading_level: heading.2,
        ..Para::default()
    };
    macro_rules! flush {
        () => {
            if let (Some(first), Some(last)) = (block.first(), block.last()) {
                let mut p = pending.take().unwrap_or_else(|| new(&heading));
                p.body_line = Some(first.0);
                p.body_end = Some(last.0);
                p.prose = !NOT_PROSE.is_match(first.1);
                p.body = block.iter().map(|b| b.1).collect::<Vec<_>>().join("\n");
                paras.push(p);
            } else if let Some(p) = pending.take() {
                paras.push(p);
            }
            block.clear();
        };
    }

    let mut i = front_matter_lines(text);
    while i < lines.len() {
        let raw = lines[i];
        let s = py_strip(raw);
        if let Some(f) = &fence {
            if s.starts_with(f.as_str()) {
                fence = None;
            }
            block.push((i + 1, raw));
            i += 1;
            continue;
        }
        if let Some(f) = FENCE.captures(raw) {
            fence = Some(f[1].to_string());
            block.push((i + 1, raw));
            after_text = false;
            i += 1;
            continue;
        }
        if PARA_START.is_match(raw) {
            let mut j = i;
            let mut chunk = raw.to_string();
            while !chunk.contains("-->") && j + 1 < lines.len() {
                j += 1;
                chunk.push('\n');
                chunk.push_str(lines[j]);
            }
            let (mut kind, claim) = match PARA.captures(&chunk) {
                Some(m) => split_mark(&m[1]),
                None => split_mark(chunk.split_once(':').map_or("", |(_, rest)| rest)),
            };
            let mut also = Vec::new();
            if kind != CONTINUES && kind.contains(" + ") {
                let mut parts: Vec<String> =
                    kind.split(" + ").map(|x| py_strip(x).to_string()).filter(|x| !x.is_empty()).collect();
                also = if parts.is_empty() { Vec::new() } else { parts.split_off(1) };
                kind = parts.pop().unwrap_or_default();
            }
            flush!();
            let mut p = new(&heading);
            (p.line, p.end_line, p.claim, p.also, p.joined) = (Some(i + 1), Some(j + 1), Some(claim), also, after_text);
            if kind == CONTINUES {
                // the last mark under the same heading; a table or an unmarked paragraph may stand between
                let lead = paras.iter().rev().find(|q| q.kind.is_some() && q.heading_line == heading.1);
                p.continues = true;
                kind = lead.and_then(|q| q.kind.clone()).unwrap_or_default();
            }
            p.kind = Some(kind);
            pending = Some(p);
            after_text = false;
            i = j + 1;
            continue;
        }
        if s.starts_with("<!--") {
            let mut j = i;
            while !lines[j].contains("-->") && j + 1 < lines.len() {
                j += 1;
            }
            i = j + 1;
            continue;
        }
        if s.is_empty() {
            flush!();
            after_text = false;
            i += 1;
            continue;
        }
        if !math && let Some(h) = HEADING.captures(raw) {
            flush!();
            let title = py_strip(&ATTR_END.replace(&h[2], "")).to_string();
            heading = (Some(title), Some(i + 1), h[1].len());
            after_text = false;
            i += 1;
            continue;
        }
        if !math && s.starts_with(":::") {
            flush!();
            after_text = false;
            i += 1;
            continue;
        }
        if s == "$$" {
            math = !math;
        } else if s.starts_with("$$") && !s.ends_with("$$") {
            math = true;
        } else if math && s.ends_with("$$") {
            math = false;
        }
        block.push((i + 1, raw));
        after_text = true;
        i += 1;
    }
    flush!();
    let _ = block;
    paras
}

/// The paragraph line `line` is in (its mark, its text, or a line between).
pub(crate) fn at_line(paras: &[Para], line: usize) -> Option<&Para> {
    paras.iter().find(|p| {
        let (first, last) = (p.line.or(p.body_line), p.body_end.or(p.end_line));
        first.is_some_and(|a| a <= line) && last.is_some_and(|b| line <= b)
    })
}

fn flat<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for ln in lines {
        let ln = py_strip(ln);
        let Some(first) = ln.chars().next() else {
            continue;
        };
        if let Some(last) = out.chars().last()
            && !(is_cjk(last) && is_cjk(first))
        {
            out.push(' ');
        }
        out.push_str(ln);
    }
    out
}

pub(crate) fn is_cjk(c: char) -> bool {
    !c.is_ascii() && md::has_cjk(c.encode_utf8(&mut [0; 4]))
}

/// Where the first sentence ends (a byte offset); `None` when no end is seen.
pub(crate) fn cut(s: &str) -> Option<usize> {
    let mut found = None;
    let mut from = 0;
    while let Some(m) = STOP.find_at(s, from) {
        if !NEXT_SENTENCE.is_match(&s[m.end()..]) {
            from = m.start() + 1;
            continue;
        }
        let before = &s[..m.end()];
        from = m.end();
        let short = ABBREVIATIONS.iter().chain(&ABBREVIATED_STATES).any(|a| before.ends_with(a));
        if !short && !INITIAL.is_match(before) {
            found = Some(m.end());
            break;
        }
    }
    match s.find('。') {
        Some(at) if found.is_none_or(|c| at < c) => Some(at + '。'.len_utf8()),
        _ => found,
    }
}

/// The first sentence of a paragraph, for a person to hold against its claim.
pub(crate) fn first_sentence(body: &str) -> String {
    const LONG: usize = 240;
    let bare: Vec<_> = body.split('\n').map(|ln| QUOTE_MARK.replace(ln, "")).collect();
    let s = flat(bare.iter().map(|ln| ln.as_ref()));
    let s = LIST_MARK.replace(&s, "");
    let out = &s[..cut(&s).unwrap_or(s.len())];
    if chars(out) <= LONG {
        return out.to_string();
    }
    let head: String = out.chars().take(LONG - 1).collect();
    format!("{}…", head.trim_end_matches(is_py_ws))
}

pub(crate) fn sentences(body: &str) -> Vec<String> {
    let all = flat(body.split('\n'));
    let mut rest = all.as_str();
    let mut out = Vec::new();
    while !rest.is_empty() {
        let at = cut(rest).unwrap_or(rest.len());
        let s = py_strip(&rest[..at]);
        if !s.is_empty() {
            out.push(s.to_string());
        }
        rest = rest[at..].trim_start_matches(is_py_ws);
    }
    out
}

// ---------------------------------------------------------------- entries of a phrase bank

/// What an entry of a phrase bank says of its kind of paragraph.
#[derive(Debug, Clone, Default)]
pub(crate) struct EntryFields {
    pub when: String,
    pub note: String,
    pub source: String,
    pub contains: String,
    /// `Repeat: yes`: paragraphs of this kind usually come in a row.
    pub repeat: bool,
    /// The phrases, and where each belongs (`- Open: …`).
    pub lines: Vec<(Option<&'static str>, String)>,
}

pub(crate) fn entry_fields(block: &str) -> EntryFields {
    let mut out = EntryFields::default();
    for ln in block.split('\n').skip(1) {
        if let Some(f) = FIELD.captures(py_strip(ln)) {
            let value = py_strip(&f[2]).to_string();
            match &f[1] {
                "When" | "場面" => out.when = value,
                "Note" | "注意" => out.note = value,
                "Source" | "出典" => out.source = value,
                "Contains" => out.contains = value,
                _ => out.repeat = YES.contains(&value.trim_end_matches(['.', '。']).to_lowercase().as_str()),
            }
        } else if let Some(p) = POSITION.captures(ln) {
            let at = match p[1].to_lowercase().as_str() {
                "open" => "open",
                "body" => "body",
                _ => "close",
            };
            out.lines.push((Some(at), py_strip(&p[2]).to_string()));
        } else if let Some(it) = ITEM.captures(ln) {
            out.lines.push((None, py_strip(&it[1]).to_string()));
        }
    }
    out
}

// ---------------------------------------------------------------- the same frame twice

/// `A / B` taken apart, but not inside 〈 〉.
fn alternatives(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0usize;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '〈' {
            depth += 1;
        } else if c == '〉' {
            depth = depth.saturating_sub(1);
        }
        if depth == 0 && rest.starts_with(" / ") {
            out.push(String::new());
            rest = &rest[3..];
            continue;
        }
        out.last_mut().expect("never empty").push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.iter().map(|x| py_strip(x).to_string()).filter(|x| !x.is_empty()).collect()
}

/// The words of a frame as a (Python) pattern: any space between them, whole words only.
fn literal(part: &str) -> String {
    let words: Vec<String> = part.split(is_py_ws).filter(|w| !w.is_empty()).map(pyre::escape).collect();
    let mut out = words.join(r"\s+");
    if part.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        out.insert_str(0, r"\b");
    }
    if part.ends_with(|c: char| c.is_ascii_alphanumeric()) {
        out.push_str(r"\b");
    }
    out
}

fn words(part: &str) -> usize {
    WORDS.find_iter(part).count()
}

/// A line of the phrase bank as a pattern for one sentence; `None` when it has too few fixed words.
fn frame_source(text: &str) -> Option<String> {
    const TAIL: &str = r#"(?:\s*\[[^\]]*\])?\s*[.!?。]?["'”’)\]]*\s*$"#;
    let mut pats = Vec::new();
    for alt in alternatives(text) {
        let mut pieces: Vec<Option<String>> = Vec::new();
        let mut fixed = 0;
        let mut last = 0;
        for m in SLOT.captures_iter(&alt) {
            let whole = m.get(0).expect("the match");
            let lit = alt[last..whole.start()].trim_matches([' ', ',', '、']);
            if !lit.is_empty() {
                pieces.push(Some(literal(lit)));
                fixed += words(lit);
            }
            let choices: Vec<&str> = m[1].split(" / ").map(py_strip).collect();
            if choices.len() > 1 && choices.iter().all(|c| words(c) > 0) {
                let any: Vec<String> = choices.into_iter().map(literal).collect();
                pieces.push(Some(format!("(?:{})", any.join("|"))));
                fixed += 1;
            } else {
                pieces.push(None);
            }
            last = whole.end();
        }
        let tail = alt[last..].trim_matches([' ', '.', '。', ',', '、']);
        if !tail.is_empty() {
            pieces.push(Some(literal(tail)));
            fixed += words(tail);
        }
        if fixed < 2 || pieces.iter().all(Option::is_none) {
            continue;
        }
        let mut body = String::new();
        let mut gap = false;
        for x in &pieces {
            let Some(x) = x else {
                gap = true;
                continue;
            };
            if gap {
                body.push_str(".{1,120}?");
            } else if !body.is_empty() {
                body.push_str(r"[\s,、]*");
            }
            body.push_str(x);
            gap = false;
        }
        if pieces[0].is_some() && alt.starts_with(|c: char| c.is_ascii_uppercase()) {
            body.insert_str(0, r#"^["“(]?"#);
        }
        if alt.ends_with(['.', '!', '?', '。']) {
            if gap {
                body.push_str(".+?");
            }
            body.push_str(TAIL);
        }
        pats.push(format!("(?:{body})"));
    }
    (!pats.is_empty()).then(|| pats.join("|"))
}

/// The pattern of a frame, compiled once for all manuscripts.
fn frame_pattern(text: &str) -> Res<Option<Arc<PyRe>>> {
    static MADE: LazyLock<Mutex<HashMap<String, Option<Arc<PyRe>>>>> = LazyLock::new(Mutex::default);
    let mut made = MADE.lock().map_err(|_| "a lock")?;
    if let Some(p) = made.get(text) {
        return Ok(p.clone());
    }
    let p = match frame_source(text) {
        None => None,
        Some(src) => Some(Arc::new(PyRe::new(&src, true).map_err(|e| match e {
            PyReError::Invalid(why) => why,
            PyReError::Unsure(why) => why.to_string(),
        })?)),
    };
    made.insert(text.to_string(), p.clone());
    Ok(p)
}

/// The same line of the phrase bank in two sentences or more under one heading.
pub(crate) struct Repeat {
    pub heading: Option<String>,
    pub heading_line: Option<usize>,
    pub id: String,
    pub text: String,
    pub lines: Vec<usize>,
    pub section: Option<String>,
}

fn repeats(paras: &[Para], index: &Kinds, text: &str, known: &[String], appendix: bool) -> Res<Vec<Repeat>> {
    let mut frames: Vec<(&str, &str, Arc<PyRe>, &[String])> = Vec::new();
    let mut seen: HashSet<(&str, &[String])> = HashSet::new();
    for (id, kind) in &index.list {
        for (_, line) in &kind.fields.lines {
            if seen.insert((line, &kind.sections))
                && let Some(pat) = frame_pattern(line)?
            {
                frames.push((id, line, pat, &kind.sections));
            }
        }
    }
    let mut regions: Vec<Vec<&Para>> = Vec::new();
    for p in paras.iter().filter(|p| p.prose && !py_strip(&p.body).is_empty()) {
        match regions.iter_mut().find(|r| r[0].heading_line == p.heading_line) {
            Some(r) => r.push(p),
            None => regions.push(vec![p]),
        }
    }
    let mut out = Vec::new();
    for ps in regions {
        let section = writing::section_at(text, ps[0].body_line.unwrap_or(0), known, appendix).0;
        let said: Vec<(usize, Vec<String>)> = ps
            .iter()
            .map(|p| (p.body_line.unwrap_or(0), sentences(&md::strip_comments(&p.body))))
            .collect();
        // of frames that match in the same places, the one with the most words
        let mut best: Vec<(usize, Repeat)> = Vec::new();
        for (id, frame, pat, sections) in &frames {
            if !sections.iter().any(|s| s == "all" || Some(s) == section.as_ref()) {
                continue;
            }
            let mut lines = Vec::new();
            for (line, ss) in &said {
                for s in ss {
                    if pat.search(s)?.is_some() {
                        lines.push(*line);
                    }
                }
            }
            if lines.len() < 2 {
                continue;
            }
            let weight = chars(&SLOT.replace_all(frame, ""));
            let at = best.iter().position(|(_, r)| r.lines == lines);
            let row = Repeat {
                heading: ps[0].heading.clone(),
                heading_line: ps[0].heading_line,
                id: id.to_string(),
                text: frame.to_string(),
                lines,
                section: section.clone(),
            };
            match at {
                None => best.push((weight, row)),
                Some(i) if weight > best[i].0 => best[i] = (weight, row),
                Some(_) => {}
            }
        }
        out.extend(best.into_iter().map(|(_, r)| r));
    }
    Ok(out)
}

// ---------------------------------------------------------------- the plan against the text

/// `<!-- ask: … -->` comments outside code: (line, question).
pub fn asks(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut fence: Option<String> = None;
    let mut i = front_matter_lines(text);
    while i < lines.len() {
        let raw = lines[i];
        if let Some(f) = &fence {
            if py_strip(raw).starts_with(f.as_str()) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(f) = FENCE.captures(raw) {
            fence = Some(f[1].to_string());
            i += 1;
            continue;
        }
        let Some(open) = raw.find("<!--") else {
            i += 1;
            continue;
        };
        let mut j = i;
        let mut chunk = raw.to_string();
        while !chunk[open..].contains("-->") && j + 1 < lines.len() {
            j += 1;
            chunk.push('\n');
            chunk.push_str(lines[j]);
        }
        for m in ASK.captures_iter(&chunk) {
            let start = m.get(0).expect("the match").start();
            out.push((i + 1 + chunk[..start].matches('\n').count(), squeeze(&m[1])));
        }
        i = j + 1;
    }
    out
}

/// A paragraph with what is to be said of it.
pub(crate) struct Row {
    pub para: Para,
    pub id: Option<String>,
    pub title: Option<String>,
    pub also: Vec<String>,
    pub contains: String,
    pub also_contains: Vec<String>,
    pub first_sentence: String,
    pub problems: Vec<&'static str>,
    pub near: Vec<String>,
}

pub(crate) struct Review {
    pub rows: Vec<Row>,
    pub repeats: Vec<Repeat>,
    pub asks: Vec<(usize, String)>,
}

/// The marks' problems, in the order they are counted.
const PROBLEMS: [(&str, &str); 7] = [
    ("no-kind", "no kind"),
    ("continues-nothing", "continues nothing (no mark above it under this heading)"),
    ("unknown-kind", "unknown kind"),
    ("unused-kind", "a kind this manuscript does not use"),
    ("no-text", "no text yet"),
    ("joined", "needs a blank line before the mark (it joins the paragraph above)"),
    ("same-kind", "note: the third paragraph in a row of this kind"),
];

pub(crate) fn problem_text(name: &str, lang: &str) -> &'static str {
    let en = PROBLEMS.iter().find(|(n, _)| *n == name).map_or("", |(_, en)| en);
    tr(en, lang)
}

/// The paragraphs of one file against the phrase bank: `index` is what the manuscript can use, `every` all
/// there is, `unplanned` the sections where no kind is asked for.
pub(crate) fn review(
    text: &str,
    index: &Kinds,
    every: &Kinds,
    known: &[String],
    appendix: bool,
    unplanned: &HashSet<String>,
) -> Res<Review> {
    const SAME_RUN: usize = 3;
    let paras = parse(text);
    let mut rows = Vec::new();
    let mut runs: HashMap<Option<usize>, (Option<String>, usize)> = HashMap::new();
    let mut sections: HashMap<Option<usize>, Option<String>> = HashMap::new();
    for p in &paras {
        if p.kind.is_none() && !p.prose {
            continue;
        }
        let kind = p.kind.as_deref().unwrap_or("");
        let hit = index.resolve(kind);
        let mut problems = Vec::new();
        let mut near = Vec::new();
        if hit.is_some() {
        } else if p.continues && kind.is_empty() {
            problems.push("continues-nothing");
        } else if kind.is_empty() {
            let planned = unplanned.is_empty() || {
                let section = sections
                    .entry(p.heading_line)
                    .or_insert_with(|| writing::section_at(text, p.at(), known, appendix).0);
                !section.as_ref().is_some_and(|s| unplanned.contains(s))
            };
            if planned {
                problems.push("no-kind");
            }
        } else if every.resolve(kind).is_some() {
            problems.push("unused-kind");
        } else {
            problems.push("unknown-kind");
            near = index.suggest(kind);
        }
        let mut also = Vec::new();
        for k in &p.also {
            if let Some(id) = index.resolve(k) {
                also.push(id);
            } else if every.resolve(k).is_some() {
                problems.push("unused-kind");
            } else {
                problems.push("unknown-kind");
                near.extend(index.suggest(k));
            }
        }
        if p.kind.is_some() && py_strip(&p.body).is_empty() {
            problems.push("no-text");
        }
        if p.joined {
            problems.push("joined");
        }
        let entry = hit.as_deref().and_then(|id| index.get(id));
        let (last, mut run) = runs.get(&p.heading_line).cloned().unwrap_or((None, 0));
        let same = hit.is_some() && last == hit;
        if !(p.continues && same) {
            run = if same { run + 1 } else { 1 };
            if run >= SAME_RUN && entry.is_some_and(|k| !k.fields.repeat) {
                problems.push("same-kind");
            }
        }
        runs.insert(p.heading_line, (hit.clone(), run));
        rows.push(Row {
            title: entry.map(|k| k.title.clone()),
            contains: entry.map(|k| k.fields.contains.clone()).unwrap_or_default(),
            also_contains: also
                .iter()
                .filter_map(|id| index.get(id))
                .map(|k| k.fields.contains.clone())
                .collect(),
            first_sentence: first_sentence(&md::strip_comments(&p.body)),
            id: hit,
            also,
            problems,
            near,
            para: p.clone(),
        });
    }
    Ok(Review { rows, repeats: repeats(&paras, index, text, known, appendix)?, asks: asks(text) })
}

impl Review {
    fn json(&self) -> [(&'static str, Value); 3] {
        let rows: Vec<Value> = self
            .rows
            .iter()
            .map(|r| {
                let p = &r.para;
                json!({
                    "line": p.at(), "body_line": p.body_line, "kind": p.kind, "continues": p.continues,
                    "id": r.id, "title": r.title, "also": r.also, "claim": p.claim, "contains": r.contains,
                    "also_contains": r.also_contains, "first_sentence": r.first_sentence,
                    "heading": p.heading, "heading_line": p.heading_line, "heading_level": p.heading_level,
                    "problems": r.problems, "near": r.near,
                })
            })
            .collect();
        let repeats: Vec<Value> = self
            .repeats
            .iter()
            .map(|r| {
                json!({
                    "heading": r.heading, "heading_line": r.heading_line, "id": r.id, "text": r.text,
                    "lines": r.lines, "section": r.section,
                })
            })
            .collect();
        let asks: Vec<Value> = self.asks.iter().map(|(line, text)| json!({"line": line, "text": text})).collect();
        [("paragraphs", rows.into()), ("repeats", repeats.into()), ("asks", asks.into())]
    }
}

// ---------------------------------------------------------------- octavo outline

/// `60-120`, `60-` or `60` as (first, last); `last` is `None` for the rest of the file. The inner `Err` is what to
/// say of anything else.
pub(crate) fn line_range(text: &str, lang: &str) -> Res<Result<(usize, Option<usize>), String>> {
    let Some(m) = WORD_COUNT.captures(py_strip(text)) else {
        return Ok(Err(tr("--lines takes a range of lines: 60-120 (or 60- for the rest)", lang).to_string()));
    };
    let number = |s: &str| s.parse::<usize>().map_err(|_| "a line number this octavo does not read".to_string());
    let first = number(&m[1])?;
    let last = match m.get(2).map(|x| x.as_str()) {
        None => Some(first),
        Some("") => None,
        Some(s) => Some(number(s)?),
    };
    Ok(Ok((first, last)))
}

/// `octavo outline [documents] [--paragraphs [--contains] [--lines A-B] [--json]]`.
pub fn run(args: &[String]) -> Result<ExitCode, String> {
    static HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(#{1,4})\s+(.+?)(\s*\{#[^}]*\})?$").unwrap());
    let args = argparse::given(args)?;
    let lang = crate::i18n::language();
    let cfg = args.load_config()?;
    if args.has("--paragraphs") {
        return outline_paragraphs(&cfg, &args, lang);
    }
    if args.has("--contains") || args.one("--lines").is_some() {
        return Ok(refuse(tr("--contains and --lines go with --paragraphs", lang), 2));
    }
    let mut said = Said::default();
    for (name, src, appendix) in cfg.sources() {
        if !args.positional.is_empty() && !args.positional.contains(&name) {
            continue;
        }
        let profile = cfg.documents.iter().find(|d| d.name == name).map_or("", |d| &d.profile);
        let head = if appendix { format!("{name} {}", tr("(appendix)", lang)) } else { name.clone() };
        said.line(format!("== {head}  ({}, profile={profile})", cfg.rel(&src)));
        for line in md::drop_references(&read_text_universal(&src)?).split('\n') {
            if let Some(m) = HEAD.captures(line) {
                said.line(format!("  {}{}", "  ".repeat(m[1].len() - 1), &m[2]));
            }
        }
    }
    Ok(said.done(0))
}

fn outline_paragraphs(cfg: &crate::config::Config, args: &Given, lang: &str) -> Result<ExitCode, String> {
    let range = match args.one("--lines").map(|s| line_range(s, lang)).transpose()? {
        Some(Err(message)) => return Ok(refuse(message, 2)),
        Some(Ok(r)) => Some(r),
        None => None,
    };
    let mut got = Vec::new();
    for (name, src, appendix) in cfg.sources() {
        if !args.positional.is_empty() && !args.positional.contains(&name) {
            continue;
        }
        let doc = cfg.documents.iter().find(|d| d.name == name).ok_or("a source of no document")?;
        let sel = writing::select_every(cfg, doc, lang)?;
        let mut r = review(
            &read_text_universal(&src)?,
            &writing::kind_index(&sel.files, true),
            &writing::kind_index(&sel.files, false),
            &sel.sections,
            appendix,
            &writing::sentence_sections(&sel.files),
        )?;
        if let Some((first, last)) = range {
            // only now: what goes on and what comes in a row is counted over the whole file
            let inside = |n: usize| first <= n && last.is_none_or(|b| n <= b);
            r.rows.retain(|row| inside(row.para.at()));
            r.repeats.retain(|row| row.lines.iter().any(|&n| inside(n)));
            r.asks.retain(|(n, _)| inside(*n));
        }
        got.push((name, cfg.rel(&src), appendix, r));
    }
    let mut said = Said::default();
    if args.has("--json") {
        let all: Vec<Value> = got
            .iter()
            .map(|(name, file, appendix, r)| {
                let mut v = json!({"doc": name, "file": file, "appendix": appendix});
                for (key, rows) in r.json() {
                    v[key] = rows;
                }
                v
            })
            .collect();
        said.json(&all.into());
        return Ok(said.done(0));
    }
    for (name, file, appendix, r) in &got {
        let head = if *appendix { format!("{name} {}", tr("(appendix)", lang)) } else { name.clone() };
        said.line(format!("== {head}  ({file})"));
        print_review(&mut said, r, args.has("--contains"), lang);
    }
    Ok(said.done(0))
}

fn print_review(said: &mut Said, r: &Review, contains: bool, lang: &str) {
    let mut last = None;
    for row in &r.rows {
        let p = &row.para;
        if last != Some(p.heading_line) {
            last = Some(p.heading_line);
            if let (Some(h), Some(line)) = (p.heading.as_ref().filter(|h| !h.is_empty()), p.heading_line) {
                let n = p.heading_level;
                said.line(format!("{}{} {h}  ({line})", "  ".repeat(n), "#".repeat(n)));
            }
        }
        let pad = "  ".repeat(p.heading_level + 1);
        let mut marks: String = row.problems.iter().map(|m| format!(" [{}]", problem_text(m, lang))).collect();
        if !row.near.is_empty() {
            marks.push(' ');
            marks.push_str(&say("(did you mean {names}?)", lang, [("names", row.near.join(", ").into())]));
        }
        let kind = format!(
            "{}{}{}",
            if p.continues { "+ " } else { "" },
            p.kind.as_deref().unwrap_or(""),
            row.also.iter().map(|k| format!(" + {k}")).collect::<String>()
        );
        said.line(format!("{pad}{:>4}  {}{marks}", p.at(), py_strip(&kind)));
        let mut under = |label: &str, text: &str| {
            if !text.is_empty() {
                said.line(format!("{pad}      {}: {text}", tr(label, lang)));
            }
        };
        under("claim", p.claim.as_deref().unwrap_or(""));
        under("first", &row.first_sentence);
        if contains {
            under("contains", &row.contains);
            for c in &row.also_contains {
                under("contains", c);
            }
        }
    }
    let note = tag_for("note", lang);
    for rp in &r.repeats {
        let lines: Vec<String> = rp.lines.iter().map(usize::to_string).collect();
        said.line(format!(
            "  {note} {}",
            say(
                "the same phrase-bank line {n|once|# times} under \"{heading}\": {text} ({id}) at lines {lines}",
                lang,
                [
                    ("n", rp.lines.len().into()),
                    ("heading", rp.heading.clone().unwrap_or_default().into()),
                    ("text", rp.text.clone().into()),
                    ("id", rp.id.clone().into()),
                    ("lines", lines.join(", ").into()),
                ]
            )
        ));
    }
    for (line, text) in &r.asks {
        let slots = [("line", (*line).into()), ("text", text.clone().into())];
        said.line(format!("  {note} {}", say("question for the author at line {line}: {text}", lang, slots)));
    }
    let counts: Vec<String> = PROBLEMS
        .iter()
        .map(|(name, _)| (name, r.rows.iter().filter(|row| row.problems.contains(name)).count()))
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| format!("{} {n}", problem_text(name, lang)))
        .collect();
    let all = say("{n} {n|paragraph|paragraphs}", lang, [("n", r.rows.len().into())]);
    said.line(if counts.is_empty() { format!("  {all}") } else { format!("  {all}: {}", counts.join(", ")) });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_ends_where_the_next_begins() {
        assert_eq!(sentences("See Fig. 2 and J. Smith et al. (2020). Then this!\nAnd U.S. data."), [
            "See Fig. 2 and J. Smith et al. (2020).",
            "Then this!",
            "And U.S. data."
        ]);
        assert_eq!(sentences("一つ。二つ\n続く。 Three."), ["一つ。", "二つ続く。", "Three."]);
        assert_eq!(sentences("Wait ... No."), ["Wait ...", "No."]);
    }

    #[test]
    fn marks_and_text_go_together() {
        let p = parse("# H {#sec-h}\n\n<!-- para: a/b#c + d | It is so -->\nText\nmore.\n\n<!-- para: + -->\n\nPlain.\n<!-- para: x -->\nJoined.\n");
        assert_eq!(p.len(), 4);
        assert_eq!((p[0].kind.as_deref(), p[0].claim.as_deref()), (Some("a/b#c"), Some("It is so")));
        assert_eq!((p[0].also.clone(), p[0].body_line, p[0].body_end), (vec!["d".to_string()], Some(4), Some(5)));
        assert!(p[1].continues && p[1].kind.as_deref() == Some("a/b#c") && p[1].body.is_empty());
        assert!(p[2].kind.is_none() && p[2].prose);
        assert!(p[3].joined && p[3].heading.as_deref() == Some("H"));
    }

    #[test]
    fn a_frame_is_found_by_its_fixed_words() {
        let hit = |frame: &str, s: &str| {
            frame_pattern(frame).unwrap().is_some_and(|p| p.search(s).unwrap().is_some())
        };
        assert!(hit("We find that 〈X〉.", "We find that nothing moved."));
        assert!(!hit("We find that 〈X〉.", "Here we find that nothing moved."));
        assert!(hit("〈X〉 is 〈larger / smaller〉 than", "The gap is smaller than it was"));
        assert!(!hit("〈X〉 is 〈larger / smaller〉 than", "The gap is other than it was"));
        assert!(frame_pattern("〈X〉 is").unwrap().is_none());
    }

    #[test]
    fn entry_fields_reads_contains_when_and_repeat() {
        let got = entry_fields("## Main\n\nWhen: w\nContains: the estimate; its size\n- Open: x 〈y〉.\n");
        assert_eq!(got.contains, "the estimate; its size");
        assert_eq!(got.when, "w");
        assert!(entry_fields("## X\n\n繰り返し: はい\n- a\n").repeat);
        assert!(!entry_fields("## X\n\nRepeat: no\n- a\n").repeat);
    }

    #[test]
    fn marks_are_read_with_their_paragraphs() {
        let plan = "---\ntitle: T\nlang: en\n---\n\n# Results\n\n## Main table\n\n\
                    <!-- para: polisci/results#effect | The effect is large -->\n\
                    For example, the effect is large. It is e.g. bigger than X.\n\n\
                    <!-- para: cases#picking |\n  We picked well -->\n\
                    For example, we picked well.\n\
                    <!-- para: results#efect | joined -->\nJoined text.\n\n\
                    <!-- para: | a claim, no kind yet -->\n\n\
                    Unmarked paragraph. Second.\n\n- a list item\n\n\
                    ```\n<!-- para: x#y | in code -->\n```\n";
        let got = parse(plan);
        let rows: Vec<_> = got
            .iter()
            .map(|p| (p.kind.as_deref(), p.claim.as_deref(), p.body_line.is_some(), p.prose, p.joined))
            .collect();
        assert_eq!(
            rows,
            [
                (Some("polisci/results#effect"), Some("The effect is large"), true, true, false),
                (Some("cases#picking"), Some("We picked well"), true, true, false),
                (Some("results#efect"), Some("joined"), true, true, true),
                (Some(""), Some("a claim, no kind yet"), false, false, false),
                (None, None, true, true, false),
                (None, None, true, false, false),
                (None, None, true, false, false),
            ]
        );
        assert_eq!(got[0].heading.as_deref(), Some("Main table"));
        let lines: Vec<&str> = plan.split('\n').collect();
        let n = lines.iter().position(|&l| l == "For example, we picked well.").unwrap() + 1;
        assert_eq!(at_line(&got, n).and_then(|p| p.kind.as_deref()), Some("cases#picking"));
        assert_eq!(first_sentence(&got[0].body), "For example, the effect is large.");
        assert_eq!(first_sentence("It is e.g. bigger. Next."), "It is e.g. bigger.");
        assert_eq!(first_sentence("日本語の文。次の文。"), "日本語の文。");
    }

    #[test]
    fn frame_must_be_used_word_for_word() {
        let hit = |frame: &str, s: &str| {
            frame_pattern(frame).unwrap().is_some_and(|p| p.search(s).unwrap().is_some())
        };
        let robust = "The 〈results〉 〈hold / remain similar〉 when 〈X〉.";
        assert!(!hit(robust, "The same pattern holds when we drop Tokyo."));
        assert!(hit(robust, "The estimates remain similar when we drop Tokyo [@a]."));
        let share = "Of the 〈N units〉, 〈P〉 percent 〈X〉.";
        assert!(!hit(share, "The share averaged 30 of the units at 40 percent."));
        assert!(hit(share, "Of the 52 divisions, 40 percent were redrawn."));
        let finding = "The 〈results / findings〉 〈show / suggest / indicate〉 that 〈X〉.";
        assert!(!hit(finding, "The data show that it holds."));
        assert!(hit(finding, "The findings suggest that it holds."));
        assert!(hit("In other words,", "In other words, it holds."));
        assert!(frame_pattern("〈X〉, as 〈H1〉.").unwrap().is_none());
        assert_eq!(sentences("It is e.g. bigger. Next one."), ["It is e.g. bigger.", "Next one."]);
    }
}
