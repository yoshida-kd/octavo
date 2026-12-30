//! `octavo revise`: the places to reread in a manuscript gathered into one list, what to hand the AI pass by
//! pass, and the author's decisions. Octavo changes no text and judges nothing.
//!
//! The record `docs/<name>/revise.json` is shared with the Python CLI: the same keys and fingerprints.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::build::tag_for;
use crate::cli_json::{hex_sha256, read_text_universal, tr};
use crate::argparse::{self, Given};
use crate::cmdkit::{Said, chars, document, from_here, refuse, say};
use crate::config::{Config, Document};
use crate::locks;
use crate::paragraphs;
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_strip};
use crate::pyre::{self, PY_WORD, PyRe};
use crate::translation::{self, State};
use crate::writing::{self, CountSpec, FlagRule, Item, Res, Selection};
use crate::{handmade, lint};

const KEEP_PASSES: usize = 3;
/// Rules handed to the AI at once: few enough that a small model does not skip some.
const RULES_PER_PASS: usize = 8;
/// So many of the same in a row are reported.
const RUN: usize = 3;
const CHECKS: [&str; 9] = ["rule", "count", "lookup", "octavo", "outline", "ask", "lint", "translation", "ai"];

static LIST_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d+[.)]|>)\s+").unwrap());
static MATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$[^$\n]+\$").unwrap());
const ABBR: &str = "([A-Z][A-Za-z0-9&]*[A-Z0-9]s?)";
static ABBR_ALONE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(&format!("(?<![{PY_WORD}-]){ABBR}(?![{PY_WORD}-])")).unwrap());
static ABBR_IN_BRACKETS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"[(（]\s*{ABBR}\s*[)）;；,，]")).unwrap());
static ABBR_EXPLAINED: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(&format!(r"(?<![{PY_WORD}-]){ABBR}\s*[(（]([^)）]{{4,}})[)）]")).unwrap()
});
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("[A-Za-z0-9][{PY_WORD}'’-]*")).unwrap());
static FIRST_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r#"^\s*["“(]?([A-Za-z][{PY_WORD}’'-]*)"#)).unwrap());
static ENDING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s。．.!?！？」』)）\]]+$").unwrap());

fn sha(text: &str, n: usize) -> String {
    hex_sha256(text.as_bytes())[..n].to_string()
}

/// Octavo's own checks, as rules.
fn builtin(rule: &str, lang: &str) -> String {
    let en = match rule {
        "octavo/long-sentence" => "a long sentence",
        "octavo/repeated-ending" => "the same sentence ending again and again",
        "octavo/repeated-opening" => "the same opening again and again",
        "octavo/abbreviation" => "an abbreviation used before it is defined",
        _ => "a variant of a term in terms.csv",
    };
    tr(en, lang).to_string()
}

/// A line with what no rule is held against (code, values, citations, formulas …) made blank.
fn mask(line: &str) -> String {
    let blank = |c: &regex::Captures<'_>| " ".repeat(chars(&c[0]));
    let line = LIST_HEAD.replace(line, blank);
    let line = MATH.replace_all(&line, blank);
    writing::mask_not_text(&line)
}

/// A paragraph (or a list or a quotation) to reread.
struct Unit {
    file: String,
    line: usize,
    end: usize,
    heading: Option<String>,
    heading_line: Option<usize>,
    section: Option<String>,
    kind: Option<String>,
    claim: Option<String>,
    /// The paragraph's fingerprint.
    fp: String,
    lines: Vec<(usize, String)>,
    /// In locked text (`octavo lock`): nothing is to be proposed for it.
    locked: bool,
    /// The masked sentences and the line each begins on.
    sentences: Vec<(usize, String)>,
}

fn sentences(lines: &[(usize, String)]) -> Vec<(usize, String)> {
    let mut flat = String::new();
    let mut at: Vec<(usize, usize)> = Vec::new();
    for (n, raw) in lines {
        let s = mask(&md::strip_comments(raw));
        let s = py_strip(&s);
        let Some(first) = s.chars().next() else {
            continue;
        };
        if let Some(last) = flat.chars().last()
            && !(paragraphs::is_cjk(last) && paragraphs::is_cjk(first))
        {
            flat.push(' ');
        }
        at.push((flat.len(), *n));
        flat.push_str(s);
    }
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < flat.len() {
        pos = flat.len() - flat[pos..].trim_start_matches(' ').len();
        let rest = &flat[pos..];
        if rest.is_empty() {
            break;
        }
        let cut = paragraphs::cut(rest).unwrap_or(rest.len());
        let text = rest[..cut].split(is_py_ws).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            let line = at.iter().rev().find(|(off, _)| *off <= pos).map_or(0, |(_, n)| *n);
            out.push((line, text));
        }
        pos += cut;
    }
    out
}

/// The paragraphs of the manuscript and its appendix; no headings, tables, figures, code or formulas.
fn units(cfg: &Config, doc: &Document, known: &[String]) -> Res<Vec<Unit>> {
    let mut out = Vec::new();
    for (name, src, appendix) in cfg.sources() {
        if name != doc.name {
            continue;
        }
        let text = read_text_universal(&src)?;
        let all: Vec<&str> = text.split('\n').collect();
        let locked = locks::locked_lines(&text);
        let mut sections: HashMap<Option<usize>, Option<String>> = HashMap::new();
        for p in paragraphs::parse(&text) {
            let (Some(line), Some(end)) = (p.body_line, p.body_end) else {
                continue;
            };
            if py_strip(&p.body).is_empty() || (!p.prose && !LIST_HEAD.is_match(&p.body)) {
                continue;
            }
            let section = sections
                .entry(p.heading_line)
                .or_insert_with(|| writing::section_at(&text, line, known, appendix).0)
                .clone();
            let lines: Vec<(usize, String)> = (line..=end).map(|n| (n, all[n - 1].to_string())).collect();
            let bare: Vec<&str> = lines.iter().map(|(_, x)| x.trim_end_matches(is_py_ws)).collect();
            let u = Unit {
                file: cfg.rel(&src),
                line,
                end,
                heading: p.heading,
                heading_line: p.heading_line,
                section,
                kind: p.kind,
                claim: p.claim,
                fp: sha(&bare.join("\n"), 16),
                locked: locked.contains(&line),
                sentences: sentences(&lines),
                lines,
            };
            if !u.sentences.is_empty() {
                out.push(u);
            }
        }
    }
    Ok(out)
}

fn excerpt(text: &str, found: &str) -> String {
    writing::excerpt(text, text.find(found).map_or(0, |at| chars(&text[..at])))
}

#[derive(Clone)]
struct Finding {
    check: &'static str,
    rule: String,
    title: String,
    file: String,
    line: usize,
    para: String,
    found: String,
    text: String,
    note: String,
    section: Option<String>,
    key: String,
    state: &'static str,
}

impl Finding {
    fn json(&self) -> Value {
        json!({
            "check": self.check, "rule": self.rule, "title": self.title, "file": self.file, "line": self.line,
            "para": self.para, "match": self.found, "text": self.text, "note": self.note,
            "section": self.section, "key": self.key, "state": self.state,
        })
    }
}

fn finding(check: &'static str, rule: &str, title: &str, u: &Unit, line: usize) -> Finding {
    Finding {
        check,
        rule: rule.to_string(),
        title: title.to_string(),
        file: u.file.clone(),
        line,
        para: u.fp.clone(),
        found: String::new(),
        text: String::new(),
        note: String::new(),
        section: u.section.clone(),
        key: String::new(),
        state: "",
    }
}

// ---------------------------------------------------------------- the rules' Flags and Counts

fn rule_findings(rules: &[FlagRule], us: &[Unit], lang: &str) -> Res<Vec<Finding>> {
    let mut out = Vec::new();
    for r in rules {
        let check = if r.stage == "lookup" { "lookup" } else { "rule" };
        for u in us.iter().filter(|u| r.covers(u.section.as_deref())) {
            let ss = match r.scope.as_str() {
                "first-sentence" => &u.sentences[..1],
                "last-sentence" => &u.sentences[u.sentences.len() - 1..],
                _ => &u.sentences[..],
            };
            for (line, s) in ss {
                for (_, pat) in &r.patterns {
                    if let Some((a, b)) = pat.search(s)?
                        && b > a
                    {
                        out.push(Finding {
                            found: s[a..b].to_string(),
                            text: excerpt(s, &s[a..b]),
                            ..finding(check, &r.id, &r.title, u, *line)
                        });
                        break;
                    }
                }
            }
        }
        for (c, re) in &r.counts {
            counted(r, c, re, us, &mut out, lang)?;
        }
    }
    Ok(out)
}

fn counted(r: &FlagRule, c: &CountSpec, re: &PyRe, us: &[Unit], out: &mut Vec<Finding>, lang: &str) -> Res<()> {
    let within: Vec<&Unit> = us.iter().filter(|u| r.covers(u.section.as_deref())).collect();
    let in_unit = |u: &Unit| -> Res<usize> {
        let mut n = 0;
        for (_, s) in &u.sentences {
            n += re.count(s)?;
        }
        Ok(n)
    };
    let too_many = |n: usize| i64::try_from(n).is_ok_and(|n| n > c.over);
    let mut found = |u: &Unit, line: usize, n: usize, text: String| {
        out.push(Finding {
            found: n.to_string(),
            text,
            note: say(
                "{n} matches of {pattern} in one {unit}; the rule allows {limit}",
                lang,
                [
                    ("n", n.into()),
                    ("pattern", c.pattern.clone().into()),
                    ("unit", c.unit.clone().into()),
                    ("limit", c.over.into()),
                ],
            ),
            ..finding("count", &r.id, &r.title, u, line)
        });
    };
    match c.unit.as_str() {
        "sentence" => {
            for u in within {
                for (line, s) in &u.sentences {
                    let n = re.count(s)?;
                    if too_many(n) {
                        found(u, *line, n, excerpt(s, ""));
                    }
                }
            }
        }
        "paragraph" => {
            for u in within {
                let n = in_unit(u)?;
                if too_many(n) {
                    found(u, u.line, n, excerpt(&u.sentences[0].1, ""));
                }
            }
        }
        _ => {
            let mut groups: Vec<Vec<&Unit>> = Vec::new();
            for u in within {
                match groups.iter_mut().find(|g| g[0].file == u.file && g[0].heading_line == u.heading_line) {
                    Some(g) => g.push(u),
                    None => groups.push(vec![u]),
                }
            }
            for g in groups {
                let mut n = 0;
                for u in &g {
                    n += in_unit(u)?;
                }
                if too_many(n) {
                    let head = g[0].heading.clone().filter(|h| !h.is_empty());
                    found(g[0], g[0].line, n, head.unwrap_or_else(|| excerpt(&g[0].sentences[0].1, "")));
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- Octavo's own checks

fn ending(s: &str) -> String {
    let s = ENDING.replace(s, "");
    let last: Vec<char> = s.chars().rev().take(2).collect();
    let tail: String = last.iter().rev().collect();
    if last.len() == 2 && md::has_cjk(&tail) { tail } else { String::new() }
}

fn first_word(s: &str) -> String {
    FIRST_WORD.captures(s).map_or(String::new(), |m| m[1].to_lowercase())
}

/// How a paragraph opens: the first word, or in Japanese what stands before an early 、.
fn opener(s: &str) -> String {
    if !s.starts_with(paragraphs::is_cjk) {
        return first_word(s);
    }
    match s.find('、') {
        Some(at) if at > 0 && chars(&s[..at]) <= 8 => s[..at + '、'.len_utf8()].to_string(),
        _ => String::new(),
    }
}

fn long_sentences(us: &[Unit], words: i64, characters: i64, lang: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    for u in us {
        for (line, s) in &u.sentences {
            let (n, limit, en) = if md::has_cjk(s) {
                let n = s.chars().filter(|c| !is_py_ws(*c)).count();
                (n, characters, "{n} characters (revise_sentence_chars: {limit})")
            } else {
                (WORD.find_iter(s).count(), words, "{n} words (revise_sentence_words: {limit})")
            };
            if limit != 0 && i64::try_from(n).is_ok_and(|n| n > limit) {
                let rule = "octavo/long-sentence";
                out.push(Finding {
                    found: n.to_string(),
                    text: excerpt(s, ""),
                    note: say(en, lang, [("n", n.into()), ("limit", limit.into())]),
                    ..finding("octavo", rule, &builtin(rule, lang), u, *line)
                });
            }
        }
    }
    out
}

/// The same ending or opening in sentence after sentence, and the same opening in paragraph after paragraph;
/// from the third on.
fn repeats(us: &[Unit], lang: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let put = |rule: &str, u: &Unit, line: usize, en: &str, n: usize, k: String, s: &str| Finding {
        text: excerpt(s, ""),
        note: say(en, lang, [("n", n.into()), ("text", k.clone().into())]),
        found: k,
        ..finding("octavo", rule, &builtin(rule, lang), u, line)
    };
    type Key = fn(&str) -> String;
    let within: [(Key, &str, &str); 2] = [
        (ending, "octavo/repeated-ending", "{n} sentences in a row end with {text}"),
        (first_word, "octavo/repeated-opening", "{n} sentences in a row open with {text}"),
    ];
    for u in us {
        for (key, rule, en) in within {
            let (mut run, mut last) = (0, String::new());
            for (line, s) in &u.sentences {
                let k = key(s);
                run = if !k.is_empty() && k == last { run + 1 } else { 1 };
                if !k.is_empty() && run >= RUN {
                    out.push(put(rule, u, *line, en, run, k.clone(), s));
                }
                last = k;
            }
        }
    }
    let (mut run, mut last) = (0, String::new());
    let mut region = None;
    for u in us {
        let s = &u.sentences[0].1;
        let k = opener(s);
        if region != Some((&u.file, u.heading_line)) {
            (region, run, last) = (Some((&u.file, u.heading_line)), 0, String::new());
        }
        run = if !k.is_empty() && k == last { run + 1 } else { 1 };
        if !k.is_empty() && run >= RUN {
            let en = "{n} paragraphs in a row open with {text}";
            out.push(put("octavo/repeated-opening", u, u.line, en, run, k.clone(), s));
        }
        last = k;
    }
    out
}

fn is_abbreviation(token: &str) -> bool {
    let upper = |s: &str| s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase);
    let core = token.strip_suffix('s').filter(|c| upper(c)).unwrap_or(token);
    core.chars().filter(|c| c.is_uppercase()).count() >= 2
}

/// Abbreviations used before the place that defines them; one that nothing defines (US, OLS) is left alone.
fn abbreviations(us: &[Unit], lang: &str) -> Res<Vec<Finding>> {
    let slow = |_| "a sentence that took too long".to_string();
    let seq: Vec<(&Unit, usize, &str)> =
        us.iter().flat_map(|u| u.sentences.iter().map(move |(n, s)| (u, *n, s.as_str()))).collect();
    let mut defined: HashMap<String, (usize, usize)> = HashMap::new();
    for (i, (_, _, s)) in seq.iter().enumerate() {
        for m in ABBR_IN_BRACKETS.captures_iter(s) {
            if is_abbreviation(&m[1]) {
                defined.entry(m[1].to_string()).or_insert((i, m.get(0).map_or(0, |x| x.start())));
            }
        }
        for m in ABBR_EXPLAINED.captures_iter(s) {
            let m = m.map_err(slow)?;
            let inner = &m[2];
            if is_abbreviation(&m[1]) && (py_strip(inner).contains(' ') || md::has_cjk(inner)) {
                defined.entry(m[1].to_string()).or_insert((i, m.get(0).map_or(0, |x| x.start())));
            }
        }
    }
    let mut out = Vec::new();
    let mut told: HashSet<String> = HashSet::new();
    for (i, (u, line, s)) in seq.iter().enumerate() {
        for m in ABBR_ALONE.captures_iter(s) {
            let m = m.map_err(slow)?;
            let a = &m[1];
            let Some(&at) = defined.get(a).filter(|_| !told.contains(a) && is_abbreviation(a)) else {
                continue;
            };
            if (i, m.get(0).map_or(0, |x| x.start())) < at {
                told.insert(a.to_string());
                let (du, dline, _) = seq[at.0];
                let rule = "octavo/abbreviation";
                out.push(Finding {
                    found: a.to_string(),
                    text: excerpt(s, a),
                    note: say(
                        "{abbr} is defined later, at {file}:{line}",
                        lang,
                        [("abbr", a.into()), ("file", du.file.clone().into()), ("line", dline.into())],
                    ),
                    ..finding("octavo", rule, &builtin(rule, lang), u, *line)
                });
            }
        }
    }
    Ok(out)
}

/// The terms of `notes/writing/terms.csv` and how each must not be written.
fn read_terms(root: &Path, lang: &str) -> Res<Vec<(String, Vec<String>)>> {
    static BETWEEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[;|／]|\s/\s").unwrap());
    let p = root.join("notes").join("writing").join("terms.csv");
    if !p.is_file() {
        return Ok(Vec::new());
    }
    let text = read_text_universal(&p)?;
    let rows = handmade::py_csv_read(text.strip_prefix('\u{feff}').unwrap_or(&text))?;
    let Some((head, rows)) = rows.split_first() else {
        return Ok(Vec::new());
    };
    let head: Vec<String> = head.iter().map(|h| py_strip(h).to_lowercase()).collect();
    let Some(vcol) = head.iter().position(|h| ["variants", "avoid", "別表記", "ゆれ"].contains(&h.as_str())) else {
        return Ok(Vec::new());
    };
    let lcol = head.iter().position(|h| h == lang).unwrap_or(0);
    let mut out = Vec::new();
    for r in rows {
        if r.len() <= vcol.max(lcol) || py_strip(&r[lcol]).is_empty() {
            continue;
        }
        let term = py_strip(&r[lcol]);
        let variants: Vec<String> = BETWEEN
            .split(&r[vcol])
            .map(py_strip)
            .filter(|v| !v.is_empty() && *v != term)
            .map(str::to_string)
            .collect();
        if !variants.is_empty() {
            out.push((term.to_string(), variants));
        }
    }
    Ok(out)
}

fn term_variants(us: &[Unit], terms: &[(String, Vec<String>)], lang: &str) -> Res<Vec<Finding>> {
    let mut pats: Vec<(&str, PyRe)> = Vec::new();
    for (term, variants) in terms {
        for v in variants {
            let src = pyre::escape(v);
            let made = if v.is_ascii() {
                PyRe::new(&format!(r"(?<![\w]){src}(?![\w])"), true)
            } else {
                PyRe::new(&src, false)
            };
            pats.push((term, made.map_err(|_| "a term this octavo cannot look for")?));
        }
    }
    let mut out = Vec::new();
    for u in us {
        for (line, s) in &u.sentences {
            for (term, re) in &pats {
                let Some((a, b)) = re.search(s)? else {
                    continue;
                };
                // the variant inside the term itself is no variant
                let wide = chars(term);
                let before = s[..a].char_indices().rev().take(wide).last().map_or(a, |(i, _)| i);
                let after = s[b..].char_indices().nth(wide).map_or(s.len(), |(i, _)| b + i);
                if s[before..after].to_lowercase().contains(&term.to_lowercase()) {
                    continue;
                }
                let rule = "octavo/term-variant";
                out.push(Finding {
                    found: s[a..b].to_string(),
                    text: excerpt(s, &s[a..b]),
                    note: say("terms.csv writes {term}", lang, [("term", (*term).into())]),
                    ..finding("octavo", rule, &builtin(rule, lang), u, *line)
                });
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- what the other modules found

/// What the plan of the paragraphs, `<!-- ask: … -->`, lint and the other language have to say.
fn others(cfg: &Config, doc: &Document, us: &[Unit], sel: &Selection, lang: &str) -> Res<Vec<Finding>> {
    let mut out = Vec::new();
    let mut put = |check: &'static str, rule: String, title: &str, file: &str, line: usize, text: String, note: String| {
        let mut f = Finding {
            check,
            rule,
            title: title.to_string(),
            file: file.to_string(),
            line,
            para: String::new(),
            found: String::new(),
            text,
            note,
            section: None,
            key: String::new(),
            state: "",
        };
        match us.iter().find(|u| u.file == file && u.line <= line && line <= u.end) {
            Some(u) => (f.para, f.section) = (u.fp.clone(), u.section.clone()),
            None => f.para = sha(&format!("{file}:{}", f.text), 16),
        }
        out.push(f);
    };
    let index = writing::kind_index(&sel.files, true);
    let every = writing::kind_index(&sel.files, false);
    let unplanned = writing::sentence_sections(&sel.files);
    let mut files: Vec<(String, PathBuf, bool)> = Vec::new();
    for (name, src, appendix) in cfg.sources() {
        if name == doc.name {
            files.push((cfg.rel(&src), src, appendix));
        }
    }
    for (rel, src, appendix) in &files {
        let text = read_text_universal(src)?;
        let got = paragraphs::review(&text, &index, &every, &sel.sections, *appendix, &unplanned)?;
        // a manuscript without a single mark has no plan to hold it against
        if paragraphs::parse(&text).iter().any(|p| p.kind.is_some()) {
            for r in &got.rows {
                let claim = r.para.claim.clone().unwrap_or_default();
                for p in &r.problems {
                    let text = if r.first_sentence.is_empty() { &claim } else { &r.first_sentence };
                    let title = paragraphs::problem_text(p, lang);
                    put("outline", format!("outline/{p}"), title, rel, r.para.at(), text.clone(), claim.clone());
                }
            }
            for rp in &got.repeats {
                let (last, before) = rp.lines.split_last().ok_or("a repeat without lines")?;
                let before: Vec<String> = before.iter().map(usize::to_string).collect();
                let note = say("also at line {lines}", lang, [("lines", before.join(", ").into())]);
                let title = tr("the same phrase-bank line twice", lang);
                put("outline", "outline/repeated-frame".to_string(), title, rel, *last, rp.text.clone(), note);
            }
        }
        for (line, text) in got.asks {
            put("ask", "ask".to_string(), tr("a question for the author", lang), rel, line, text, String::new());
        }
    }
    for f in lint::collect(cfg)? {
        if files.iter().any(|(rel, _, _)| *rel == f.file) {
            let title = lint::kind_label(f.kind, lang);
            put("lint", format!("lint/{}", f.kind), &title, &f.file, f.line, f.excerpt, String::new());
        }
    }
    for (rel, src, _) in &files {
        for (line, text) in lint::wrapped(&read_text_universal(src)?) {
            let title = tr("a line broken in the middle of a sentence", lang);
            put("lint", "lint/wrapped".to_string(), title, rel, line, text, String::new());
        }
    }
    if let Some(main) = &doc.translation_of {
        let main = cfg.documents.iter().find(|d| d.name == *main).ok_or("a main manuscript that is not there")?;
        let rel = cfg.rel(&doc.src);
        for r in translation::status(cfg, main, doc, lang)? {
            let behind =
                matches!(r.state, State::MainChanged | State::BothChanged | State::Unsynced | State::OnlyMain);
            if !behind && r.differs.is_empty() {
                continue;
            }
            let line = r.other.as_ref().map_or(1, |s| s.line);
            let title = r.other.as_ref().or(r.main.as_ref()).map_or("", |s| &s.title);
            let text = format!("{} ({title})", r.key);
            let note = translation::differs_text(&r.differs, lang).join("; ");
            let rule = format!("translation/{}", r.state.name());
            put("translation", rule, r.state.text(lang), &rel, line, text, note);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- all together

/// The lines of `title`, `subtitle` and `abstract` at the top of the manuscript, and whether an abstract is
/// among them. They are no paragraphs, but the rules on titles and abstracts are checked against them.
pub(crate) fn front_lines(text: &str) -> (Vec<(usize, String)>, bool) {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A([A-Za-z][\w-]*)[ \t]*:").unwrap());
    let mut lines = text.split('\n');
    if lines.next().is_none_or(|l| l.trim_end_matches(is_py_ws) != "---") {
        return (Vec::new(), false);
    }
    let (mut out, mut take, mut has_abstract): (Vec<(usize, String)>, _, _) = (Vec::new(), false, false);
    for (n, raw) in (2..).zip(lines) {
        if matches!(raw.trim_end_matches(is_py_ws), "---" | "...") {
            while out.last().is_some_and(|(_, l)| py_strip(l).is_empty()) {
                out.pop();
            }
            return (out, has_abstract);
        }
        if let Some(m) = KEY.captures(raw) {
            take = matches!(&m[1], "title" | "subtitle" | "abstract");
            has_abstract |= &m[1] == "abstract";
        }
        if take {
            out.push((n, raw.to_string()));
        }
    }
    (Vec::new(), false)
}

/// For `octavo check`: when the manuscript was last read against the rules, and how much of it was written or
/// changed since. None: no rule applies, or there is nothing written.
pub(crate) struct Status {
    pub at: Option<String>,
    pub changed: usize,
    pub of: usize,
}

pub(crate) fn status(cfg: &Config, doc: &Document, lang: &str) -> Res<Option<Status>> {
    let sel = writing::select_every(cfg, doc, lang)?;
    if !sel.files.iter().any(|f| f.kind == "rules" && f.excluded.is_none() && !f.items.is_empty()) {
        return Ok(None);
    }
    let known = writing::packs(Some(&cfg.root), None, &Vec::new(), lang)?.sections();
    let us = units(cfg, doc, &known)?;
    let now: BTreeSet<&str> = us.iter().map(|u| u.fp.as_str()).collect();
    if now.is_empty() {
        return Ok(None);
    }
    let (_, record) = load_record(doc)?;
    let last = record.get("passes").and_then(Value::as_array).and_then(|p| p.last());
    let before = last.map(paragraphs_of).unwrap_or_default();
    Ok(Some(Status {
        at: last.and_then(|p| p["at"].as_str()).map(str::to_string),
        changed: now.difference(&before).count(),
        of: now.len(),
    }))
}

fn record_path(doc: &Document) -> PathBuf {
    doc.src.with_file_name("revise.json")
}

/// The whole file (`{document: record}`), and this document's record. What is no JSON counts as nothing.
fn load_record(doc: &Document) -> Res<(Map<String, Value>, Map<String, Value>)> {
    const ODD: &str = "a revise.json of another shape";
    let every = match std::fs::read(record_path(doc)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
        None => Map::new(),
        Some(Value::Object(m)) => m,
        Some(_) => return Err(ODD.to_string()),
    };
    let own = match every.get(&doc.name) {
        None => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return Err(ODD.to_string()),
    };
    for (key, what) in [("passes", "array"), ("verdicts", "object"), ("tally", "object")] {
        let fine = own.get(key).is_none_or(|v| if what == "array" { v.is_array() } else { v.is_object() });
        if !fine {
            return Err(ODD.to_string());
        }
    }
    let whole = |p: &Value| p["paragraphs"].is_array() && p["findings"].is_object() && p["at"].is_string();
    if own.get("passes").and_then(Value::as_array).is_some_and(|ps| !ps.iter().all(whole)) {
        return Err(ODD.to_string());
    }
    Ok((every, own))
}

fn keys(found: &mut [Finding]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for f in found {
        // not the paragraph's fingerprint: after another sentence of it changed, this is still the same finding
        let base = [f.check, &f.rule, &f.text, &f.found, &f.note].join("|");
        let n = seen.entry(base.clone()).or_insert(0);
        *n += 1;
        f.key = sha(&format!("{base}|{n}"), 10);
    }
}

fn paragraphs_of(pass: &Value) -> BTreeSet<&str> {
    pass["paragraphs"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

struct Got {
    doc: Document,
    front: (Vec<(usize, String)>, bool),
    /// The manuscript as shown, with its title at the top.
    file: String,
    sel: Selection,
    units: Vec<Unit>,
    findings: Vec<Finding>,
    warnings: Vec<String>,
    /// The other documents' records in the same file.
    every: Map<String, Value>,
    record: Map<String, Value>,
    /// Fingerprints of the paragraphs changed since the pass at `base`.
    changed: HashSet<String>,
    base: Option<String>,
}

fn limit(cfg: &Config, key: &str) -> Res<i64> {
    match cfg.values.get(key) {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(n)) => {
            n.as_i64().ok_or_else(|| format!("a {key} that is no whole number"))
        }
        Some(_) => Err(format!("a {key} that is no number")),
    }
}

fn collect(cfg: &Config, doc: Document, lang: &str) -> Res<Got> {
    let view = cfg.for_document(&doc).map_err(|_| "config::for_document refused")?;
    let known = writing::packs(Some(&cfg.root), None, &Vec::new(), lang)?.sections();
    let sel = writing::select_every(cfg, &doc, lang)?;
    let (rules, warnings) = writing::flags(&sel.files, lang)?;
    let us = units(cfg, &doc, &known)?;
    let doc_lang = view.values.get("lang").and_then(Value::as_str).unwrap_or("");
    let mut found = rule_findings(&rules, &us, lang)?;
    let (words, characters) = (limit(&view, "revise_sentence_words")?, limit(&view, "revise_sentence_chars")?);
    found.extend(long_sentences(&us, words, characters, lang));
    found.extend(repeats(&us, lang));
    found.extend(abbreviations(&us, lang)?);
    found.extend(term_variants(&us, &read_terms(&cfg.root, doc_lang)?, lang)?);
    found.extend(others(cfg, &doc, &us, &sel, lang)?);
    for (_, src, _) in cfg.sources().into_iter().filter(|s| s.0 == doc.name) {
        let (file, locked) = (cfg.rel(&src), locks::locked_lines(&read_text_universal(&src)?));
        found.retain(|f| f.file != file || !locked.contains(&f.line));
    }
    let rank = |f: &Finding| CHECKS.iter().position(|c| *c == f.check);
    found.sort_by(|a, b| {
        (&a.file, a.line, rank(a), &a.rule).cmp(&(&b.file, b.line, rank(b), &b.rule))
    });
    keys(&mut found);

    let (every, record) = load_record(&doc)?;
    let now: BTreeSet<&str> = us.iter().map(|u| u.fp.as_str()).collect();
    let none = Vec::new();
    let passes = record.get("passes").and_then(Value::as_array).unwrap_or(&none);
    let last = passes.last();
    // a pass over this very text says nothing of what changed: the one before it does
    let base = match last {
        Some(p) if paragraphs_of(p) == now => passes.len().checked_sub(2).map(|i| &passes[i]),
        other => other,
    };
    let fine = |key: &str| {
        record.get("verdicts").is_some_and(|v| v[key]["verdict"] == "fine")
    };
    for f in &mut found {
        f.state = if fine(&f.key) {
            "fine"
        } else if last.is_none_or(|p| p["findings"].get(&f.key).is_none()) {
            "new"
        } else {
            "seen"
        };
    }
    let before = base.map(paragraphs_of).unwrap_or_default();
    let changed = now.iter().filter(|fp| !before.contains(*fp)).map(|fp| fp.to_string()).collect();
    let base = base.and_then(|p| p["at"].as_str()).map(str::to_string);
    let front = if doc.src.is_file() { front_lines(&read_text_universal(&doc.src)?) } else { Default::default() };
    let file = cfg.rel(&doc.src);
    Ok(Got { doc, front, file, sel, units: us, findings: found, warnings, every, record, changed, base })
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn save(got: &Got) -> Result<(), String> {
    let mut every = got.every.clone();
    every.insert(got.doc.name.clone(), Value::Object(got.record.clone()));
    let path = record_path(&got.doc);
    translation::write_record(&path, &every.into()).map_err(|e| format!("{}: {e}", path.display()))
}

/// One more for a rule in the record's tally.
fn tally(record: &mut Map<String, Value>, rule: &str, what: &str) {
    let all = record.entry("tally").or_insert_with(|| json!({}));
    let row = &mut all[rule];
    if !row.is_object() {
        *row = json!({"found": 0, "fixed": 0, "fine": 0});
    }
    let n = row[what].as_i64().unwrap_or(0) + 1;
    row[what] = n.into();
}

/// Record this pass: a new finding counts as found, one gone with its paragraph changed as fixed.
fn record_pass(got: &mut Got) -> Result<(), String> {
    let fps: BTreeSet<&str> = got.units.iter().map(|u| u.fp.as_str()).collect();
    let findings: Map<String, Value> = got
        .findings
        .iter()
        .map(|f| (f.key.clone(), json!({"rule": f.rule, "check": f.check, "para": f.para})))
        .collect();
    let record = &mut got.record;
    let mut passes = record.get("passes").and_then(Value::as_array).cloned().unwrap_or_default();
    let before = passes.last().and_then(|p| p["findings"].as_object()).cloned().unwrap_or_default();
    record.entry("tally").or_insert_with(|| json!({}));
    for (k, f) in &findings {
        if !before.contains_key(k) {
            tally(record, f["rule"].as_str().unwrap_or(""), "found");
        }
    }
    for (k, f) in &before {
        if !findings.contains_key(k) && !f["para"].as_str().is_some_and(|p| fps.contains(p)) {
            tally(record, f["rule"].as_str().unwrap_or(""), "fixed");
        }
    }
    let kept: Map<String, Value> = record
        .get("verdicts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(k, v)| {
            findings.contains_key(*k)
                || (v["check"] == "ai" && v["para"].as_str().is_some_and(|p| fps.contains(p)))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if passes.last().is_some_and(|p| paragraphs_of(p) == fps) {
        passes.pop();
    }
    passes.push(json!({"at": now(), "paragraphs": fps, "findings": findings}));
    let from = passes.len().saturating_sub(KEEP_PASSES);
    record.insert("passes".to_string(), passes.split_off(from).into());
    record.insert("verdicts".to_string(), kept.into());
    save(got)
}

/// Record a decision on finding `key`, and return it.
fn judge(got: &mut Got, key: &str, verdict: &str, row: Judged) -> Result<Value, String> {
    let v = json!({
        "rule": row.rule, "verdict": verdict, "line": row.line, "file": row.file, "para": row.para,
        "check": row.check, "note": row.note, "at": now(),
    });
    let all = got.record.entry("verdicts").or_insert_with(|| json!({}));
    all[key] = v.clone();
    tally(&mut got.record, &row.rule, verdict);
    save(got)?;
    Ok(v)
}

struct Judged {
    rule: String,
    line: usize,
    file: String,
    para: String,
    check: &'static str,
    note: String,
}

// ---------------------------------------------------------------- a part of it

/// What was asked for: a file, lines, a section.
struct Range<'a> {
    file: Option<&'a str>,
    lines: Option<(usize, Option<usize>)>,
    section: Option<&'a str>,
}

impl Range<'_> {
    fn has(&self, file: &str, line: usize, end: usize, section: Option<&str>) -> bool {
        self.file.is_none_or(|f| f == file)
            && self.lines.is_none_or(|(a, b)| end >= a && b.is_none_or(|b| line <= b))
            && self.section.is_none_or(|s| section == Some(s))
    }

    fn unit(&self, u: &Unit) -> bool {
        self.has(&u.file, u.line, u.end, u.section.as_deref())
    }

    fn finding(&self, f: &Finding) -> bool {
        self.has(&f.file, f.line, f.line, f.section.as_deref())
    }
}

// ---------------------------------------------------------------- for the AI

struct Pass {
    title: String,
    scope: &'static str,
    rules: Vec<String>,
    text: String,
}

/// The title and the abstract, where the range takes them in, and whether the rules on abstracts apply. The rules
/// on titles stand with the introduction and the abstract, so those sections bring them too.
fn front<'a>(got: &'a Got, range: &Range<'_>) -> (&'a [(usize, String)], bool) {
    let (rows, has_abstract) = &got.front;
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else { return (&[], false) };
    let section = matches!(range.section, None | Some("abstract" | "introduction"));
    if !section || !range.file.is_none_or(|f| f == got.file) || !range.lines.is_none_or(|(a, b)| last.0 >= a && b.is_none_or(|b| first.0 <= b)) {
        return (&[], false);
    }
    (rows, *has_abstract || range.section == Some("abstract"))
}

/// The rules to check the text against, those for writing too; a lookup rule only where its word stands.
fn revise_rules<'a>(got: &'a Got, us: &[&Unit], found: &[&Finding], abstract_too: bool) -> Vec<&'a Item> {
    let triggered: HashSet<&str> =
        found.iter().filter(|f| f.check == "lookup").map(|f| f.rule.as_str()).collect();
    let covers = |it: &Item| {
        it.sections.iter().any(|s| s == "all" || (abstract_too && s == "abstract") || us.iter().any(|u| u.section.as_deref() == Some(s)))
    };
    got.sel
        .files
        .iter()
        .filter(|f| f.kind == "rules" && f.excluded.is_none())
        .flat_map(|f| &f.items)
        .filter(|it| !it.off && it.replaced_by.is_none())
        .filter(|it| it.stage != "lookup" || triggered.contains(it.id.as_str()))
        .filter(|it| covers(it))
        .collect()
}

fn passes(got: &Got, range: &Range<'_>, every: bool, lang: &str) -> Vec<Pass> {
    let us: Vec<&Unit> = got.units.iter().filter(|u| range.unit(u)).collect();
    let fs: Vec<&Finding> = got.findings.iter().filter(|f| range.finding(f)).collect();
    let todo: Vec<&Unit> = us.iter().copied().filter(|u| !u.locked && (every || got.changed.contains(&u.fp))).collect();
    let (front, abstract_too) = front(got, range);
    let rules = revise_rules(got, &us, &fs, abstract_too);
    let mut groups: Vec<(&'static str, Vec<&Item>)> = Vec::new();
    for scope in ["text", "section", "document"] {
        let of = |it: &&&Item| match it.scope.as_str() {
            "section" | "document" => it.scope == scope,
            _ => scope == "text",
        };
        let mine: Vec<&Item> = rules.iter().filter(of).copied().collect();
        groups.extend(mine.chunks(RULES_PER_PASS).map(|c| (scope, c.to_vec())));
    }
    if groups.is_empty() {
        groups.push(("text", Vec::new()));
    }
    let n = groups.len();
    let mut out = Vec::new();
    for (i, (scope, items)) in groups.into_iter().enumerate() {
        let units: Vec<&Unit> = match scope {
            "text" => todo.clone(),
            "section" => us
                .iter()
                .copied()
                .filter(|u| todo.iter().any(|t| t.file == u.file && t.heading_line == u.heading_line))
                .collect(),
            _ => us.clone(),
        };
        let what = match scope {
            "text" => "sentences and paragraphs",
            "section" => "sections",
            _ => "the whole manuscript",
        };
        let title = say(
            "pass {i} of {n}: {what}",
            lang,
            [("i", (i + 1).into()), ("n", n.into()), ("what", tr(what, lang).into())],
        );
        let places: &[&Finding] = if i == 0 { &fs } else { &[] };
        out.push(Pass {
            text: pass_text(got, &title, scope, &items, front, &units, places, &us, lang),
            title,
            scope,
            rules: items.iter().map(|it| it.id.clone()).collect(),
        });
    }
    out
}

/// What `octavo ai` sends of a manuscript with its writing rules.
pub(crate) enum ForAi {
    /// `writing: rules`: the rules, to go before the text ("" without any).
    Rules(String),
    /// `writing: revise`: one question a pass, (its title, its text).
    Passes(Vec<(String, String)>),
}

pub(crate) fn for_ai(
    cfg: &Config,
    doc: Document,
    file: &str,
    lines: Option<(usize, usize)>,
    in_passes: bool,
    lang: &str,
) -> Res<ForAi> {
    let got = collect(cfg, doc, lang)?;
    let range = Range { file: Some(file), lines: lines.map(|(a, b)| (a, Some(b))), section: None };
    if in_passes {
        return Ok(ForAi::Passes(passes(&got, &range, true, lang).into_iter().map(|p| (p.title, p.text)).collect()));
    }
    let us: Vec<&Unit> = got.units.iter().filter(|u| range.unit(u)).collect();
    let fs: Vec<&Finding> = got.findings.iter().filter(|f| range.finding(f)).collect();
    let rules = revise_rules(&got, &us, &fs, front(&got, &range).1);
    if rules.is_empty() {
        return Ok(ForAi::Rules(String::new()));
    }
    let mut out = vec![format!("# {}", tr("Rules to check", lang)), String::new()];
    out.extend(rules.iter().map(|it| writing::entry_text(&it.block, Some(&it.id)) + "\n"));
    Ok(ForAi::Rules(out.join("\n").trim_end_matches(is_py_ws).to_string() + "\n"))
}

#[allow(clippy::too_many_arguments)]
fn pass_text(
    got: &Got,
    title: &str,
    scope: &str,
    items: &[&Item],
    front: &[(usize, String)],
    units: &[&Unit],
    places: &[&Finding],
    us: &[&Unit],
    lang: &str,
) -> String {
    let mut out = vec![
        format!("<!-- octavo revise: {} — {title} -->", got.doc.name),
        format!(
            "<!-- {} -->",
            tr(
                "List each problem with its line, the rule id, the words quoted and a proposed wording. Do not rewrite the text, and do not ask for new analysis.",
                lang
            )
        ),
        String::new(),
    ];
    if !items.is_empty() {
        out.push(format!("# {}\n", tr("Rules to check", lang)));
        out.extend(items.iter().map(|it| writing::entry_text(&it.block, Some(&it.id)) + "\n"));
    }
    out.push(format!("# {}\n", tr("Text", lang)));
    let some = |x: &Option<String>| x.clone().unwrap_or_default();
    if let Some((line, _)) = front.first() {
        out.push(format!("## {}  ({}:{line})\n", tr("The title and the abstract", lang), got.file));
        out.extend(front.iter().map(|(n, raw)| format!("{n:>5}| {raw}")));
        out.push(String::new());
    }
    if units.is_empty() && us.is_empty() && !front.is_empty() {
        // only the abstract was asked for, and it stands at the top
    } else if units.is_empty() {
        let none = "(no paragraph changed since the last pass; --all for every paragraph)";
        out.push(format!("{}\n", tr(none, lang)));
    } else if scope == "document" {
        let mut last = None;
        for u in units {
            if last != Some(u.heading_line) {
                last = Some(u.heading_line);
                out.push(match (&u.heading, u.heading_line) {
                    (Some(h), Some(line)) if !h.is_empty() => format!("## {h}  ({}:{line})", u.file),
                    _ => format!("## ({})", u.file),
                });
            }
            let (kind, claim) = (some(&u.kind), some(&u.claim));
            let body: Vec<&str> = u.lines.iter().map(|(_, x)| x.as_str()).collect();
            out.push(format!(
                "- {}: {}{}{}{}",
                u.line,
                if u.locked { format!("({}) ", tr("locked: propose nothing for it", lang)) } else { String::new() },
                if kind.is_empty() { String::new() } else { format!("[{kind}] ") },
                if claim.is_empty() { String::new() } else { format!("{claim} — ") },
                paragraphs::first_sentence(&body.join("\n"))
            ));
        }
        out.push(String::new());
    } else {
        let mut last = None;
        for u in units {
            if last != Some((&u.file, u.heading_line)) {
                last = Some((&u.file, u.heading_line));
                out.push(format!("## {}  ({}:{})\n", some(&u.heading), u.file, u.heading_line.unwrap_or(1)));
            }
            if u.locked {
                out.push(format!("<!-- {} -->", tr("locked: propose nothing for it", lang)));
            }
            let (kind, claim) = (some(&u.kind), some(&u.claim));
            if !kind.is_empty() || !claim.is_empty() {
                let slots = [("kind", kind.into()), ("claim", claim.into())];
                out.push(format!("<!-- {} -->", say("planned: {kind} | {claim}", lang, slots)));
            }
            out.extend(u.lines.iter().map(|(n, raw)| format!("{n:>5}| {raw}")));
            out.push(String::new());
        }
    }
    let after = |sep: &str, s: &str| if s.is_empty() { String::new() } else { format!("{sep}{s}") };
    if !places.is_empty() {
        out.push(format!("# {}\n", tr("Places Octavo found (read each; most may be fine)", lang)));
        for f in places.iter().filter(|f| f.state != "fine") {
            out.push(format!(
                "- {}:{}  [{}] {}{}{}",
                f.file,
                f.line,
                f.rule,
                f.title,
                after(" — ", &f.note),
                after(": ", &f.text)
            ));
        }
        out.push(String::new());
    }
    let judged: Vec<&Value> = got
        .record
        .get("verdicts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(_, v)| v)
        .filter(|v| v["verdict"] == "fine" && us.iter().any(|u| v["para"] == u.fp.as_str()))
        .collect();
    if !judged.is_empty() {
        out.push(format!("# {}\n", tr("Already judged fine (do not raise again)", lang)));
        for v in judged {
            let text = |k: &str| v[k].as_str().unwrap_or("");
            out.push(format!("- {}:{}  [{}]{}", text("file"), v["line"], text("rule"), after(" ", text("note"))));
        }
    }
    let mut out = out.join("\n");
    out.truncate(out.trim_end_matches(is_py_ws).len());
    out + "\n"
}

// ---------------------------------------------------------------- how often each rule was found

pub(crate) struct RuleCount {
    pub rule: String,
    /// Found, fixed, judged fine.
    pub counts: [i64; 3],
    pub docs: Vec<String>,
}

pub(crate) struct Stats {
    pub rules: Vec<RuleCount>,
    /// The rules with a Flag or a Count that never matched: (id, title).
    pub never: Vec<(String, String)>,
}

/// From the records of every manuscript, or of `only`. The inner `Err` is a message.
pub(crate) fn stats(cfg: &Config, only: Option<&str>, lang: &str) -> Res<Result<Stats, String>> {
    let docs = match only {
        None => cfg.documents.clone(),
        Some(name) => match document(cfg, name, lang) {
            Ok(d) => vec![d],
            Err(message) => return Ok(Err(message)),
        },
    };
    let mut rules: Vec<RuleCount> = Vec::new();
    let mut checkable: Vec<(String, String)> = Vec::new();
    for doc in docs {
        let (_, record) = load_record(&doc)?;
        for (rule, n) in record.get("tally").and_then(Value::as_object).into_iter().flatten() {
            let i = rules.iter().position(|r| r.rule == *rule).unwrap_or_else(|| {
                rules.push(RuleCount { rule: rule.clone(), counts: [0; 3], docs: Vec::new() });
                rules.len() - 1
            });
            for (slot, k) in rules[i].counts.iter_mut().zip(["found", "fixed", "fine"]) {
                *slot += match n.get(k) {
                    None => 0,
                    Some(v) => v.as_i64().ok_or("a revise.json of another shape")?,
                };
            }
            rules[i].docs.push(doc.name.clone());
        }
        if !record.is_empty() {
            let sel = writing::select_every(cfg, &doc, lang)?;
            for r in writing::flags(&sel.files, lang)?.0 {
                if !checkable.iter().any(|(id, _)| *id == r.id) {
                    checkable.push((r.id, r.title));
                }
            }
        }
    }
    rules.sort_by(|a, b| a.rule.cmp(&b.rule));
    checkable.retain(|(id, _)| !rules.iter().any(|r| r.rule == *id && r.counts != [0; 3]));
    Ok(Ok(Stats { rules, never: checkable }))
}

// ---------------------------------------------------------------- the command

/// `octavo revise DOC [--file F] [--section S] [--lines A-B] [--all] [--print [--pass N]] [--fine KEY …]
/// [--verdict RULE LINE fixed|fine [--note TEXT]] [--no-record] [--json]`.
pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let args = argparse::given(args)?;
    let [name] = args.positional.as_slice() else {
        return Err("arguments this octavo does not read".to_string());
    };
    let pass = args.number("--pass")?;
    let lang = crate::i18n::language();
    let cfg = args.load_config()?;
    let doc = match document(&cfg, name, lang) {
        Ok(d) => d,
        Err(message) => return Ok(refuse(message, 2)),
    };
    let lines = match args.one("--lines").map(|s| paragraphs::line_range(s, lang)).transpose()? {
        Some(Err(message)) => return Ok(refuse(message, 2)),
        Some(Ok(r)) => Some(r),
        None => None,
    };
    let file = args.one("--file").map(from_here).transpose()?.map(|f| cfg.rel(&f));
    let section = args.one("--section");
    if let Some(s) = section {
        let known = writing::packs(Some(&cfg.root), None, &Vec::new(), lang)?.sections();
        if !known.iter().any(|k| k == s) {
            return Ok(refuse(writing::unknown_section(s, &known, lang), 2));
        }
    }
    let range = Range { file: file.as_deref(), lines, section };
    let mut got = collect(&cfg, doc, lang)?;
    if args.has("--fine") || args.has("--verdict") {
        return decide(&mut got, &args, file.as_deref(), lang);
    }
    let every = args.has("--all");
    let mut said = Said::default();
    let mut code = 0;
    if args.has("--print") {
        let mut ps = passes(&got, &range, every, lang);
        if let Some(n) = pass {
            if n < 1 || n > ps.len() {
                return Ok(refuse(say("there {n|is|are} {n} {n|pass|passes}", lang, [("n", ps.len().into())]), 2));
            }
            ps = vec![ps.swap_remove(n - 1)];
        }
        if args.has("--json") {
            let rows: Vec<Value> = ps
                .iter()
                .map(|p| json!({"title": p.title, "scope": p.scope, "rules": p.rules, "text": p.text}))
                .collect();
            said.json(&json!({"doc": got.doc.name, "passes": rows}));
        } else {
            said.out = ps.into_iter().map(|p| p.text).collect::<Vec<_>>().join("\n");
        }
    } else {
        list(&mut said, &got, &range, every, args.has("--json"), lang);
        if args.has("--json") {
            return Ok(said.done(0));
        }
    }
    if !args.has("--no-record")
        && let Err(e) = record_pass(&mut got)
    {
        said.warn(e);
        code = 1;
    }
    Ok(said.done(code))
}

fn decide(got: &mut Got, args: &Given, file: Option<&str>, lang: &str) -> Result<ExitCode, String> {
    let fine = args.many("--fine").unwrap_or(&[]);
    let verdict = args.many("--verdict").unwrap_or(&[]);
    // before anything is written
    if fine.iter().any(String::is_empty) || verdict.get(1).is_some_and(|n| !n.is_ascii()) {
        return Err("arguments this octavo does not read".to_string());
    }
    let mut done = Vec::new();
    for key in fine {
        let mut hits = got.findings.iter().filter(|f| f.key.starts_with(key.as_str()));
        let (first, more) = (hits.next().cloned(), hits.next().is_some());
        let slots = [("key", key.clone().into())];
        let Some(f) = first else {
            return Ok(refuse(say("no finding {key}", lang, slots), 2));
        };
        if more {
            return Ok(refuse(say("{key} matches several findings; give more of it", lang, slots), 2));
        }
        let row = Judged { rule: f.rule, line: f.line, file: f.file, para: f.para, check: f.check, note: String::new() };
        match judge(got, &f.key, "fine", row) {
            Ok(v) => done.push(v),
            Err(e) => return Ok(refuse(e, 1)),
        }
    }
    if let [rule, line, verdict] = verdict {
        let number = line.parse::<usize>().ok().filter(|_| line.bytes().all(|b| b.is_ascii_digit()));
        let (Some(line), true) = (number, verdict == "fixed" || verdict == "fine") else {
            return Ok(refuse(tr("--verdict takes RULE LINE fixed|fine", lang), 2));
        };
        let here = |u: &&Unit| file.is_none_or(|f| f == u.file) && u.line <= line && line <= u.end;
        let Some(u) = got.units.iter().find(here) else {
            let slots = [("line", line.into()), ("doc", got.doc.name.clone().into())];
            return Ok(refuse(say("line {line} is not in a paragraph of {doc}", lang, slots), 2));
        };
        let note = args.one("--note").unwrap_or("").to_string();
        let key = format!("ai-{}", sha(&format!("{rule}|{}|{note}|{line}", u.fp), 8));
        let row = Judged { rule: rule.clone(), line, file: u.file.clone(), para: u.fp.clone(), check: "ai", note };
        match judge(got, &key, verdict, row) {
            Ok(v) => done.push(v),
            Err(e) => return Ok(refuse(e, 1)),
        }
    }
    let mut said = Said::default();
    if args.has("--json") {
        said.json(&json!({"recorded": done}));
    } else {
        for v in &done {
            said.line(say(
                "recorded: {rule} at line {line} — {verdict}",
                lang,
                [("rule", v["rule"].clone()), ("line", v["line"].clone()), ("verdict", v["verdict"].clone())],
            ));
        }
    }
    Ok(said.done(0))
}

fn list(said: &mut Said, got: &Got, range: &Range<'_>, every: bool, as_json: bool, lang: &str) {
    let inside: Vec<&Finding> = got.findings.iter().filter(|f| range.finding(f)).collect();
    let fine = inside.iter().filter(|f| f.state == "fine").count();
    let shown: Vec<&Finding> = inside.into_iter().filter(|f| every || f.state != "fine").collect();
    let us: Vec<&Unit> = got.units.iter().filter(|u| range.unit(u)).collect();
    let changed = us.iter().filter(|u| got.changed.contains(&u.fp)).count();
    if as_json {
        said.json(&json!({
            "doc": got.doc.name, "base": got.base, "findings": shown.iter().map(|f| f.json()).collect::<Vec<_>>(),
            "paragraphs": us.len(), "changed": changed, "warnings": got.warnings, "fine": fine,
        }));
        return;
    }
    for w in &got.warnings {
        said.warn(format!("{} {w}", tag_for("warning", lang)));
    }
    let since = got.base.as_ref().map_or(String::new(), |at| {
        say(" since the last pass ({when})", lang, [("when", at.clone().into())])
    });
    let name = || Value::from(got.doc.name.clone());
    said.line(say(
        "{doc}: {n} {n|place|places} to reread in {p} {p|paragraph|paragraphs} ({c} changed{since})",
        lang,
        [
            ("doc", name()),
            ("n", shown.len().into()),
            ("p", us.len().into()),
            ("c", changed.into()),
            ("since", since.into()),
        ],
    ));
    if fine > 0 && !every {
        let slots = [("n", fine.into())];
        said.line(format!("  {}", say("{n} judged fine are not shown (--all shows them)", lang, slots)));
    }
    let mut last = "";
    for f in &shown {
        if f.file != last {
            last = &f.file;
            said.line(format!("\n  {last}"));
        }
        let state = match f.state {
            "new" => " *".to_string(),
            "fine" => format!(" {}", tr("(fine)", lang)),
            _ => String::new(),
        };
        let note = if f.note.is_empty() { String::new() } else { format!(" — {}", f.note) };
        said.line(format!("  {:>5}  {}  [{}] {}{note}{state}", f.line, &f.key[..6], f.rule, f.title));
        if !f.text.is_empty() {
            said.line(format!("               {}", f.text));
        }
    }
    if !shown.is_empty() {
        let en = "* new since the last pass. Mark one that needs no change with octavo revise {doc} --fine KEY";
        said.line(format!("\n  {}", say(en, lang, [("doc", name())])));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_keep_the_line_they_begin_on() {
        let lines = [(3, "One is here. Two".to_string()), (4, "goes on `code. X`. ".to_string()), (5, "三つ。四つ".to_string())];
        let got = sentences(&lines);
        assert_eq!(got.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [3, 3, 5]);
        assert_eq!(got[0].1, "One is here.");
    }

    #[test]
    fn endings_and_openings_are_told_apart() {
        assert_eq!(ending("そう言える。）"), "える");
        assert_eq!(ending("分析を示した。」"), "した");
        assert_eq!(ending("It is so."), "");
        assert_eq!(opener("また、これは"), "また、");
        assert_eq!(opener("“However, it"), "however");
        assert!(is_abbreviation("RDDs") && !is_abbreviation("As") && !is_abbreviation("Has"));
    }
}
