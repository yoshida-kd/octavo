//! `octavo lock`: text that is settled. A mark in the manuscript (`<!-- lock: k3f9 -->` above a
//! paragraph, `<!-- lock section: k3f9 -->` above a heading, `<!-- lock document: k3f9 -->` at the top)
//! says so to whoever edits it, an AI assistant above all; `locks.json` beside the manuscript keeps the
//! text as it was, so that a change is noticed, can be looked at, and can be undone.
//!
//! Nothing here can stop an edit. What counts as a change is in `normal`: not where the lines break,
//! nor comments, nor the numbers behind `{{…}}` (the manuscript does not hold them).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::argparse;
use crate::cli_json::{hex_sha256, read_text_universal, tr};
use crate::cmdkit::{Said, document, refuse, say};
use crate::config::Config;
use crate::paragraphs::is_cjk;
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_strip};
use crate::translation::{self, State as Matched};

const RECORD: &str = "locks.json";
/// The parts of the front matter that are text; a locked document's other settings may change.
const FRONT: [&str; 4] = ["title", "subtitle", "abstract", "keywords"];

static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})[ \t]").unwrap());
static SESSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\\session\{|^:::.*\.session\b").unwrap());
/// A line that begins something of its own: the break before it is no mere line break.
static STARTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]\s|\d+[.)]\s|\||#|:::|>|\$\$|:\s|!\[|\[\^[^\]]*\]:|\\)").unwrap());
static OWN_COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?ms)^[ \t]*<!--.*?-->[ \t]*\n").unwrap());
static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d+[.)])\s").unwrap());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Paragraph,
    Section,
    Document,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Scope::Paragraph => "paragraph",
            Scope::Section => "section",
            Scope::Document => "document",
        }
    }

    fn of(name: &str) -> Scope {
        match name.to_ascii_lowercase().as_str() {
            "section" => Scope::Section,
            "document" => Scope::Document,
            _ => Scope::Paragraph,
        }
    }

    fn mark(self, id: &str) -> String {
        match self {
            Scope::Paragraph => format!("<!-- lock: {id} -->"),
            _ => format!("<!-- lock {}: {id} -->", self.name()),
        }
    }
}

/// How a lock stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// As it was when locked.
    Same,
    Changed,
    /// The mark is gone, the text is as it was.
    Unmarked,
    /// Neither the mark nor the text is found.
    Gone,
    /// A mark with no text on record (written by hand, or copied with its paragraph).
    New,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Same => "same",
            State::Changed => "changed",
            State::Unmarked => "unmarked",
            State::Gone => "gone",
            State::New => "new",
        }
    }

    fn text(self, lang: &str) -> &'static str {
        let en = match self {
            State::Same => "as it was locked",
            State::Changed => "changed since it was locked",
            State::Unmarked => "the lock's mark was removed (the text is as it was)",
            State::Gone => "removed or rewritten, with its mark",
            State::New => "marked, but its text is not recorded yet",
        };
        tr(en, lang)
    }
}

// ---------------------------------------------------------------- the manuscript's lines

/// The fence a line opens or closes.
fn fence(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then_some((c, n))
}

/// For each line, whether it is code.
fn code_lines(lines: &[&str]) -> Vec<bool> {
    let mut open: Option<(char, usize)> = None;
    lines
        .iter()
        .map(|l| {
            let f = fence(l);
            match (open, f) {
                (None, Some(f)) => {
                    open = Some(f);
                    true
                }
                (Some((c, n)), Some((d, m))) if c == d && m >= n => {
                    open = None;
                    true
                }
                (o, _) => o.is_some(),
            }
        })
        .collect()
}

fn blank(line: &str) -> bool {
    line.chars().all(is_py_ws)
}

/// The end of a comment that begins on line `i` and holds nothing else, if one does.
fn comment_end(lines: &[&str], i: usize) -> Option<usize> {
    if !lines[i].trim_start().starts_with("<!--") {
        return None;
    }
    let end = (i..lines.len()).find(|&j| lines[j].contains("-->"))?;
    lines[end].trim_end().ends_with("-->").then_some(end + 1)
}

/// Where the body starts: after the front matter.
fn body_start(text: &str) -> usize {
    md::front_matter_end(text).map_or(0, |end| text[..end].matches('\n').count())
}

/// The block (a paragraph, a list, a table, a figure, a `:::` block …) that starts on line `i`: its end.
fn block_end(lines: &[&str], code: &[bool], i: usize) -> usize {
    let n = lines.len();
    if code[i] {
        return (i + 1..n).find(|&j| !code[j] || (fence(lines[j]).is_some() && j + 1 < n && !code[j + 1])).map_or(n, |j| {
            if code[j] { j + 1 } else { j }
        });
    }
    let t = lines[i].trim_start();
    if t.starts_with(":::") {
        let mut depth = 0;
        for j in i..n {
            let l = lines[j].trim();
            if code[j] || !l.starts_with(":::") {
                continue;
            }
            if l.trim_start_matches(':').is_empty() { depth -= 1 } else { depth += 1 }
            if depth <= 0 {
                return j + 1;
            }
        }
        return n;
    }
    if t.starts_with("$$") && !t[2..].contains("$$") {
        return (i + 1..n).find(|&j| lines[j].contains("$$")).map_or(n, |j| j + 1);
    }
    if HEADING.is_match(lines[i]) {
        return i + 1;
    }
    let list = ITEM.is_match(lines[i]);
    let mut j = i + 1;
    while j < n {
        if !blank(lines[j]) {
            if !code[j] && (HEADING.is_match(lines[j]) || md::is_lock(lines[j])) {
                break;
            }
            j += 1;
            continue;
        }
        // a list goes on over blank lines; a table's caption stands under it
        let next = (j..n).find(|&k| !blank(lines[k]));
        let goes_on = next.is_some_and(|k| {
            let l = lines[k];
            (list && (ITEM.is_match(l) || l.starts_with("  ") || l.starts_with('\t')))
                || (t.starts_with('|') && l.starts_with(": "))
        });
        match next {
            Some(k) if goes_on => j = k,
            _ => break,
        }
    }
    j
}

/// The blocks of the body, each with the comments right above it: (start, first line of its own, end).
fn blocks(text: &str, lines: &[&str]) -> Vec<(usize, usize, usize)> {
    let code = code_lines(lines);
    let mut out = Vec::new();
    let mut i = body_start(text);
    let mut start = None;
    while i < lines.len() {
        if blank(lines[i]) {
            i += 1;
            start = None;
            continue;
        }
        if !code[i]
            && let Some(end) = comment_end(lines, i)
        {
            if !md::is_lock(lines[i]) {
                start.get_or_insert(i);
            }
            i = end;
            continue;
        }
        let end = block_end(lines, &code, i);
        out.push((start.take().unwrap_or(i), i, end));
        i = end;
    }
    out
}

/// The section under the heading on line `at`: where it ends.
fn section_end(lines: &[&str], code: &[bool], at: usize) -> usize {
    let depth = |l: &str| HEADING.captures(l).map(|m| m[1].len());
    let own = depth(lines[at]).unwrap_or(6);
    let next = (at + 1..lines.len())
        .find(|&j| !code[j] && (SESSION.is_match(lines[j]) || depth(lines[j]).is_some_and(|d| d <= own)));
    let mut end = next.unwrap_or(lines.len());
    // what stands right above the next heading (blank lines, its lock) is not this section's
    while end > at + 1 && (blank(lines[end - 1]) || md::is_lock(lines[end - 1])) {
        end -= 1;
    }
    end
}

/// The first line after a mark that is neither blank nor a comment.
fn first_line(lines: &[&str], mut i: usize) -> Option<usize> {
    while i < lines.len() {
        if blank(lines[i]) {
            i += 1;
        } else if let Some(end) = comment_end(lines, i) {
            i = end;
        } else {
            return Some(i);
        }
    }
    None
}

/// What a lock on `scope` holds when its mark is on line `mark` (`None`: no mark; from the top).
fn region(text: &str, lines: &[&str], mark: usize, scope: Scope) -> Option<(usize, usize)> {
    let code = code_lines(lines);
    match scope {
        Scope::Document => {
            let from = body_start(text);
            let first = (from..lines.len()).find(|&i| !blank(lines[i]) && !md::is_lock(lines[i]))?;
            let last = (first..lines.len()).rev().find(|&i| !blank(lines[i]))?;
            Some((first, last + 1))
        }
        Scope::Section => {
            let at = first_line(lines, mark + 1).filter(|&i| HEADING.is_match(lines[i]))?;
            Some((at, section_end(lines, &code, at)))
        }
        Scope::Paragraph => {
            let at = first_line(lines, mark + 1)?;
            Some((at, block_end(lines, &code, at)))
        }
    }
}

/// The front matter's text (`FRONT`): each key with its lines.
fn front(text: &str) -> Vec<(String, Vec<String>)> {
    let Some(range) = md::front_matter_block(text) else { return Vec::new() };
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for l in text[range].split('\n') {
        match l.split_once(':').filter(|(k, _)| !l.starts_with(is_py_ws) && !k.is_empty() && !l.starts_with(['#', '-'])) {
            Some((k, _)) => out.push((k.trim().to_string(), vec![l.to_string()])),
            None => {
                if let Some((_, v)) = out.last_mut() {
                    v.push(l.to_string());
                }
            }
        }
    }
    out.retain(|(k, _)| FRONT.contains(&k.as_str()));
    out
}

// ---------------------------------------------------------------- when two texts are the same

/// The text without what may change in locked text: line breaks inside a paragraph, spaces beside
/// Japanese, comments. Code is kept as it is.
fn normal(lines: &[String]) -> String {
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let code = code_lines(&refs);
    // comments go first, by whole runs of lines outside code
    let mut out = String::new();
    let mut run: Vec<&str> = Vec::new();
    let flush = |run: &mut Vec<&str>, out: &mut String| {
        // a comment on lines of its own goes with its line breaks
        let joined = run.join("\n") + "\n";
        let text = md::strip_comments(&OWN_COMMENT.replace_all(&joined, ""));
        run.clear();
        let mut gap = true;
        for l in text.split('\n') {
            let words: Vec<&str> = l.split(is_py_ws).filter(|w| !w.is_empty()).collect();
            if words.is_empty() {
                gap = true;
                continue;
            }
            if gap && !out.is_empty() {
                out.push_str("\n\n");
            } else if !out.is_empty() && STARTS.is_match(l) {
                out.push('\n');
            }
            gap = false;
            for w in words {
                let beside = |c: Option<char>| c.is_none_or(|c| c == '\n' || is_cjk(c) || ('\u{ff00}'..='\u{ffef}').contains(&c));
                if !beside(out.chars().last()) && !beside(w.chars().next()) {
                    out.push(' ');
                }
                out.push_str(w);
            }
        }
    };
    for (l, is_code) in refs.iter().zip(&code) {
        if *is_code {
            flush(&mut run, &mut out);
            out.push('\n');
            out.push_str(l.trim_end());
        } else {
            run.push(l);
        }
    }
    flush(&mut run, &mut out);
    out
}

fn normal_front(f: &[(String, Vec<String>)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = f.iter().map(|(k, v)| (k.clone(), normal(v))).collect();
    out.sort();
    out
}

// ---------------------------------------------------------------- the record

/// The text of a lock as recorded.
#[derive(Debug, Clone)]
struct Kept {
    file: String,
    scope: Scope,
    text: Vec<String>,
    front: Vec<(String, Vec<String>)>,
    /// The heading above it, and the blocks before and after (as `normal`), to find its place again.
    heading: String,
    before: String,
    after: String,
    at: String,
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

type Record = HashMap<String, Kept>;

fn read_record(dir: &Path) -> Result<Record, String> {
    let path = dir.join(RECORD);
    let Ok(bytes) = fs::read(&path) else { return Ok(Record::new()) };
    let odd = || format!("{}: not a record of locks", path.display());
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| odd())?;
    let locks = v["locks"].as_object().ok_or_else(odd)?;
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    Ok(locks
        .iter()
        .map(|(id, k)| {
            let front = k["front"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), strings(v))).collect();
            let kept = Kept {
                file: text(&k["file"]),
                scope: Scope::of(k["scope"].as_str().unwrap_or_default()),
                text: strings(&k["text"]),
                front,
                heading: text(&k["heading"]),
                before: text(&k["before"]),
                after: text(&k["after"]),
                at: text(&k["at"]),
            };
            (id.clone(), kept)
        })
        .collect())
}

fn write_record(dir: &Path, record: &Record) -> std::io::Result<()> {
    let path = dir.join(RECORD);
    if record.is_empty() {
        return if path.is_file() { fs::remove_file(path) } else { Ok(()) };
    }
    let locks: Map<String, Value> = record
        .iter()
        .map(|(id, k)| {
            let mut v = json!({
                "file": k.file, "scope": k.scope.name(), "text": k.text, "heading": k.heading,
                "before": k.before, "after": k.after, "at": k.at,
            });
            if !k.front.is_empty() {
                v["front"] = k.front.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<Map<_, _>>().into();
            }
            (id.clone(), v)
        })
        .collect();
    translation::write_record(&path, &json!({"format": 1, "locks": locks}))
}

/// The first characters of a block, to know it again.
fn trace(lines: &[&str]) -> String {
    normal(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>()).chars().take(120).collect()
}

/// What is recorded of the region `from..to`.
fn keep(text: &str, lines: &[&str], file: &str, scope: Scope, (from, to): (usize, usize)) -> Kept {
    let all = blocks(text, lines);
    let before = all.iter().rev().find(|b| b.2 <= from).map_or(String::new(), |b| trace(&lines[b.1..b.2]));
    let after = all.iter().find(|b| b.1 >= to).map_or(String::new(), |b| trace(&lines[b.1..b.2]));
    let code = code_lines(lines);
    let heading = (body_start(text)..from).rev().find(|&i| !code[i] && HEADING.is_match(lines[i]));
    Kept {
        file: file.to_string(),
        scope,
        text: lines[from..to].iter().filter(|l| !md::is_lock(l)).map(|l| l.to_string()).collect(),
        front: if scope == Scope::Document { front(text) } else { Vec::new() },
        heading: heading.map_or(String::new(), |i| py_strip(lines[i]).to_string()),
        before,
        after,
        at: chrono::Local::now().format("%Y-%m-%d").to_string(),
    }
}

// ---------------------------------------------------------------- how the locks stand

struct Lock {
    doc: String,
    path: PathBuf,
    id: String,
    scope: Scope,
    state: State,
    /// The mark's line, and the lines it holds (from 0; the end is not in it).
    mark: Option<usize>,
    region: Option<(usize, usize)>,
    current: Vec<String>,
    kept: Option<Kept>,
    /// The same section in the other language changed since the two were matched.
    other_changed: bool,
}

/// The locks of one file, by its text and the record of its folder.
fn locks_of(doc: &str, path: &Path, text: &str, record: &Record) -> Vec<Lock> {
    let lines: Vec<&str> = text.split('\n').collect();
    let code = code_lines(&lines);
    let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let own = |(a, b): (usize, usize)| -> Vec<String> {
        lines[a..b].iter().filter(|l| !md::is_lock(l)).map(|l| l.to_string()).collect()
    };
    for (i, line) in lines.iter().enumerate() {
        let Some((scope, id)) = md::lock_mark(line).filter(|_| !code[i]) else { continue };
        let scope = Scope::of(scope);
        let region = region(text, &lines, i, scope);
        let current = region.map(own).unwrap_or_default();
        let kept = record.get(id).filter(|k| k.file == file && k.scope == scope && !seen.contains(id)).cloned();
        let state = match &kept {
            None => State::New,
            Some(k) if normal(&k.text) == normal(&current) && normal_front(&k.front) == normal_front(&fronts(k, text)) => {
                State::Same
            }
            Some(_) => State::Changed,
        };
        if kept.is_some() {
            seen.insert(id.to_string());
        }
        let (doc, path) = (doc.to_string(), path.to_path_buf());
        out.push(Lock { doc, path, id: id.to_string(), scope, state, mark: Some(i), region, current, kept, other_changed: false });
    }
    let mut lost: Vec<(&String, &Kept)> = record.iter().filter(|(id, k)| k.file == file && !seen.contains(*id)).collect();
    lost.sort_by_key(|(id, _)| *id);
    for (id, k) in lost {
        let want = normal(&k.text);
        let held: HashSet<usize> = out.iter().filter_map(|l| l.region.map(|r| r.0)).collect();
        let spots: Vec<(usize, usize)> = match k.scope {
            Scope::Paragraph => blocks(text, &lines).into_iter().map(|(_, a, b)| (a, b)).collect(),
            Scope::Section => (body_start(text)..lines.len())
                .filter(|&i| !code[i] && HEADING.is_match(lines[i]))
                .map(|i| (i, section_end(&lines, &code, i)))
                .collect(),
            Scope::Document => region(text, &lines, 0, Scope::Document).into_iter().collect(),
        };
        let found = spots.into_iter().find(|r| !held.contains(&r.0) && normal(&own(*r)) == want);
        out.push(Lock {
            doc: doc.to_string(),
            path: path.to_path_buf(),
            id: id.clone(),
            scope: k.scope,
            state: if found.is_some() { State::Unmarked } else { State::Gone },
            mark: None,
            region: found,
            current: found.map(own).unwrap_or_default(),
            kept: Some(k.clone()),
            other_changed: false,
        });
    }
    out
}

/// The front matter's text now, for a lock that holds it.
fn fronts(k: &Kept, text: &str) -> Vec<(String, Vec<String>)> {
    if k.scope == Scope::Document { front(text) } else { Vec::new() }
}

/// Every lock of the project, or of one document.
fn status(cfg: &Config, only: Option<&str>, lang: &str) -> Result<Vec<Lock>, String> {
    let mut records: HashMap<PathBuf, Record> = HashMap::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut out = Vec::new();
    for (doc, path, _) in cfg.sources() {
        if only.is_some_and(|o| o != doc) || !seen.insert(path.clone()) {
            continue;
        }
        let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        if !records.contains_key(&dir) {
            records.insert(dir.clone(), read_record(&dir)?);
        }
        out.extend(locks_of(&doc, &path, &read_text_universal(&path)?, &records[&dir]));
    }
    if !out.is_empty() {
        for (main, other) in translation::pairs(cfg) {
            let Ok(rows) = translation::status(cfg, main, other, lang) else { continue };
            for l in &mut out {
                let is_main = l.doc == main.name;
                if (!is_main && l.doc != other.name) || l.region.is_none() {
                    continue;
                }
                let line = l.region.map_or(0, |r| r.0) + 1;
                let appendix = [main, other].iter().any(|d| d.appendix.as_deref() == Some(&l.path));
                let row = rows
                    .iter()
                    .filter_map(|r| Some((if is_main { &r.main } else { &r.other }.as_ref()?, r.state)))
                    .filter(|(s, _)| s.key.starts_with("appendix:") == appendix && s.line <= line)
                    .max_by_key(|(s, _)| s.line);
                l.other_changed |= match row.map(|r| r.1) {
                    Some(Matched::BothChanged) => true,
                    Some(Matched::MainChanged) => !is_main,
                    Some(Matched::OtherChanged) => is_main,
                    _ => false,
                };
            }
        }
    }
    Ok(out)
}

/// The lines of a manuscript that are locked (from 1) with their marks, recorded or not.
pub(crate) fn locked_lines(text: &str) -> BTreeSet<usize> {
    let lines: Vec<&str> = text.split('\n').collect();
    let code = code_lines(&lines);
    let mut out = BTreeSet::new();
    for (i, l) in lines.iter().enumerate() {
        if !code[i]
            && let Some((scope, _)) = md::lock_mark(l)
            && let Some((a, b)) = region(text, &lines, i, Scope::of(scope))
        {
            debug_assert!(i < a);
            out.extend(i + 1..=b);
        }
    }
    out
}

/// For `octavo check`: how many locks there are, and what became of those that are not as they were.
pub(crate) fn collect(cfg: &Config, lang: &str) -> Result<Option<Value>, String> {
    let locks = status(cfg, None, lang)?;
    Ok((!locks.is_empty()).then(|| check_item(cfg, &locks, lang)))
}

/// `octavo check`'s item (the Python CLI reads it from `octavo lock --json`).
fn check_item(cfg: &Config, locks: &[Lock], lang: &str) -> Value {
    let odd: Vec<String> = locks.iter().filter(|l| l.state != State::Same).map(|l| place(cfg, l, lang)).collect();
    let detail = if odd.is_empty() {
        say("{n} {n|lock|locks}, all as locked", lang, [("n", locks.len().into())])
    } else {
        say("{n} not as locked", lang, [("n", odd.len().into())])
    };
    let hint = tr("octavo lock <document> shows them; --restore puts the text back, --accept keeps it", lang);
    json!({"label": tr("locked text", lang), "detail": detail, "lines": odd, "hint": hint})
}

/// `paper.md:12  the text begins … — what became of it`
fn place(cfg: &Config, l: &Lock, lang: &str) -> String {
    let line = l.region.or(l.mark.map(|m| (m, m))).map_or(String::new(), |r| format!(":{}", r.0 + 1));
    format!("{}{line}  {} — {}", cfg.rel(&l.path), excerpt(l), l.state.text(lang))
}

fn excerpt(l: &Lock) -> String {
    let text = l.kept.as_ref().map_or(&l.current, |k| &k.text);
    let s = md::strip_comments(&text.join(" ")).split(is_py_ws).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let short: String = s.chars().take(40).collect();
    if short.len() < s.len() { format!("{short}…") } else { short }
}

// ---------------------------------------------------------------- Octavo's own rewriting

/// The locks that are as they were, before a command that may rewrite manuscripts (renamed citation
/// keys, the older notation): what it changes there is no change to the text.
pub(crate) struct Held(Vec<(PathBuf, String)>);

pub(crate) fn hold(cfg: &Config) -> Held {
    let same = status(cfg, None, "en").unwrap_or_default().into_iter().filter(|l| l.state == State::Same);
    Held(same.map(|l| (l.path, l.id)).collect())
}

impl Held {
    /// Records them as they are now.
    pub(crate) fn release(self) {
        let mut files: HashMap<PathBuf, Vec<String>> = HashMap::new();
        for (path, id) in self.0 {
            files.entry(path).or_default().push(id);
        }
        for (path, ids) in files {
            let dir = path.parent().unwrap_or(Path::new("."));
            let (Ok(text), Ok(mut record)) = (read_text_universal(&path), read_record(dir)) else { continue };
            let mut any = false;
            for l in locks_of("", &path, &text, &record).into_iter().filter(|l| ids.contains(&l.id)) {
                if l.state == State::Changed {
                    any |= accept(&mut record, &l, &text);
                }
            }
            if any {
                let _ = write_record(dir, &record);
            }
        }
    }
}

/// The locks of a file that is about to be moved, each with whether it is as it was.
pub(crate) fn before_move(path: &Path) -> Vec<(String, bool)> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let (Ok(text), Ok(record)) = (read_text_universal(path), read_record(dir)) else { return Vec::new() };
    locks_of("", path, &text, &record).into_iter().filter(|l| l.kept.is_some()).map(|l| (l.id, l.state == State::Same)).collect()
}

/// They follow the file to its new name and folder.
pub(crate) fn after_move(from: &Path, to: &Path, locks: Vec<(String, bool)>) -> std::io::Result<()> {
    if locks.is_empty() {
        return Ok(());
    }
    let dir = |p: &Path| p.parent().unwrap_or(Path::new(".")).to_path_buf();
    let read = |p: &Path| read_record(&dir(p)).map_err(std::io::Error::other);
    // the record may have moved already, with everything in the folder
    let (mut old, mut new) = (read(from)?, read(to)?);
    let moving: Vec<(String, Kept)> =
        locks.iter().filter_map(|(id, _)| Some((id.clone(), old.remove(id).or_else(|| new.remove(id))?))).collect();
    if dir(from).join(RECORD).is_file() {
        write_record(&dir(from), &old)?;
    }
    for (id, mut k) in moving {
        k.file = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
        new.insert(id, k);
    }
    write_record(&dir(to), &new)?;
    // links to figures were written anew for the new folder
    Held(locks.into_iter().filter(|l| l.1).map(|(id, _)| (to.to_path_buf(), id)).collect()).release();
    Ok(())
}

// ---------------------------------------------------------------- the command

fn accept(record: &mut Record, l: &Lock, text: &str) -> bool {
    let lines: Vec<&str> = text.split('\n').collect();
    let file = l.path.file_name().unwrap_or_default().to_string_lossy();
    let Some(region) = l.region.filter(|_| l.mark.is_some()) else {
        return record.remove(&l.id).is_some(); // it is gone, and that is fine
    };
    record.insert(l.id.clone(), keep(text, &lines, &file, l.scope, region));
    true
}

/// A new id, not in use in this folder.
fn new_id(record: &Record, text: &str, seed: &str) -> String {
    let mut n = 0;
    loop {
        let id = hex_sha256(format!("{seed}\n{n}").as_bytes())[..4].to_string();
        if !record.contains_key(&id) && !text.contains(&format!("lock: {id} ")) && !text.contains(&format!(": {id} -->")) {
            return id;
        }
        n += 1;
    }
}

fn save(path: &Path, text: &str) -> Result<(), String> {
    let old = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let crlf = old.windows(2).any(|w| w == b"\r\n");
    fs::write(path, if crlf { text.replace('\n', "\r\n") } else { text.to_string() })
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Puts a mark above what is to be locked, and records the text. The inner `Err` is a message.
fn add(path: &Path, scope: Scope, line: usize, lang: &str) -> Result<Result<String, String>, String> {
    let text = read_text_universal(path)?;
    let lines: Vec<&str> = text.split('\n').collect();
    let code = code_lines(&lines);
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut record = read_record(dir)?;
    let none = || Ok(Err(say("nothing to lock on line {line}", lang, [("line", line.into())])));
    let at = line.saturating_sub(1).min(lines.len() - 1);
    // where the mark goes, and the first line of what it holds
    let (above, first) = match scope {
        Scope::Paragraph => match blocks(&text, &lines).into_iter().find(|b| b.0 <= at && at < b.2) {
            Some(b) => (b.0, b.1),
            None => return none(),
        },
        Scope::Section => match (body_start(&text)..=at).rev().find(|&i| !code[i] && HEADING.is_match(lines[i])) {
            Some(i) => (blocks(&text, &lines).into_iter().find(|b| b.1 == i).map_or(i, |b| b.0), i),
            None => return none(),
        },
        Scope::Document => match region(&text, &lines, 0, Scope::Document) {
            Some(r) => (body_start(&text), r.0),
            None => return none(),
        },
    };
    let there = locks_of("", path, &text, &record);
    let marked = there.iter().find(|l| l.mark.is_some() && l.scope == scope && l.region.is_some_and(|r| r.0 == first));
    if let Some(l) = marked.filter(|l| l.state != State::New) {
        return Ok(Ok(l.id.clone()));
    }
    let id = new_id(&record, &text, &format!("{}\n{}", scope.name(), lines[first..].join("\n")));
    let mut new: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    match marked.and_then(|l| l.mark) {
        Some(m) => new[m] = scope.mark(&id), // written by hand, or copied: it gets an id of its own
        None => new.insert(above, scope.mark(&id)),
    }
    let text = new.join("\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let mark = lines.iter().position(|l| md::lock_mark(l).is_some_and(|(_, i)| i == id)).unwrap_or(above);
    let Some(region) = region(&text, &lines, mark, scope) else { return none() };
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    record.insert(id.clone(), keep(&text, &lines, &file, scope, region));
    save(path, &text)?;
    write_record(dir, &record).map_err(|e| format!("{RECORD}: {e}"))?;
    Ok(Ok(id))
}

/// The recorded text back in the manuscript; what to say of where it went, if that was a guess.
fn restore(l: &Lock, text: &str, lang: &str) -> (String, Option<String>) {
    let Some(k) = &l.kept else { return (text.to_string(), None) };
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let mark = l.scope.mark(&l.id);
    let mut note = None;
    match (l.mark, l.region) {
        (Some(_), Some((a, b))) => {
            // locks inside keep their marks where the text still has them
            lines.splice(a..b, inner_marks(&k.text, &lines[a..b]));
        }
        (Some(m), None) => {
            lines.splice(m + 1..m + 1, k.text.iter().cloned());
        }
        (None, Some((a, _))) => {
            lines.insert(if l.scope == Scope::Document { body_start(text) } else { a }, mark);
        }
        (None, None) => {
            let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
            let all = blocks(text, &refs);
            let same = |b: &(usize, usize, usize), t: &str| !t.is_empty() && trace(&refs[b.1..b.2]) == t;
            let before = all.iter().position(|b| same(b, &k.before));
            let after = all.iter().position(|b| same(b, &k.after));
            let mut put = vec![mark];
            put.extend(k.text.iter().cloned());
            if l.scope == Scope::Document {
                let from = body_start(text);
                lines.truncate(from);
                lines.extend(put);
                lines.push(String::new());
            } else if let (Some(a), Some(b)) = (before, after)
                && b == a + 2
            {
                // one block stands where it was: the rewritten one
                lines.splice(all[a + 1].0..all[a + 1].2, put);
            } else {
                let heading = refs.iter().position(|l| !k.heading.is_empty() && py_strip(l) == k.heading);
                let at = before.map(|a| all[a].2).or(after.map(|b| all[b].0)).or(heading.map(|h| h + 1)).unwrap_or(lines.len());
                let mut with = vec![String::new()];
                with.extend(put);
                with.push(String::new());
                lines.splice(at..at, with);
                let where_ = say("{file}: put back on line {line}; if a rewritten version still stands near it, remove that one", lang, [
                    ("file", l.path.file_name().unwrap_or_default().to_string_lossy().into_owned().into()),
                    ("line", (at + 3).into()),
                ]);
                note = Some(where_);
            }
        }
    }
    let mut out = lines.join("\n");
    if l.scope == Scope::Document && normal_front(&k.front) != normal_front(&front(&out)) {
        out = with_front(&out, &k.front);
    }
    (out, note)
}

/// `kept` with the lock marks that `now` has before the same lines.
fn inner_marks(kept: &[String], now: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let marks: Vec<(&String, &String)> = now.windows(2).filter(|w| md::is_lock(&w[0])).map(|w| (&w[0], &w[1])).collect();
    for l in kept {
        if let Some((m, _)) = marks.iter().find(|(m, next)| *next == l && !out.contains(m)) {
            out.push((*m).clone());
        }
        out.push(l.clone());
    }
    out
}

/// The front matter with the recorded title, abstract … in place of the ones there now.
fn with_front(text: &str, kept: &[(String, Vec<String>)]) -> String {
    let Some(range) = md::front_matter_block(text) else { return text.to_string() };
    let now = front(text);
    let mut block: String = text[range.clone()].to_string();
    for (k, v) in &now {
        let new = kept.iter().find(|(x, _)| x == k).map(|(_, v)| v.join("\n"));
        let old = v.join("\n");
        block = match new {
            Some(new) => block.replacen(&old, &new, 1),
            None => block.replacen(&format!("{old}\n"), "", 1),
        };
    }
    for (k, v) in kept.iter().filter(|(k, _)| !now.iter().any(|(x, _)| x == k)) {
        let _ = k;
        block = format!("{}\n{}", v.join("\n"), block);
    }
    format!("{}{block}{}", &text[..range.start], &text[range.end..])
}

fn as_json(cfg: &Config, l: &Lock, lang: &str) -> Value {
    json!({
        "id": l.id, "doc": l.doc, "path": l.path.to_string_lossy(), "file": cfg.rel(&l.path), "scope": l.scope.name(),
        "state": l.state.name(), "what": l.state.text(lang), "excerpt": excerpt(l),
        "mark_line": l.mark.map(|m| m + 1), "line": l.region.map(|r| r.0 + 1), "end_line": l.region.map(|r| r.1),
        "text": l.kept.as_ref().map(|k| k.text.join("\n")), "current": l.current.join("\n"),
        "locked_at": l.kept.as_ref().map(|k| k.at.clone()), "other_changed": l.other_changed,
    })
}

/// `octavo lock [DOC] [--line N [--file F] [--section]] [--document] [--accept|--restore|--unlock ID …]`.
pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let lang = crate::i18n::language();
    let a = argparse::given(args)?;
    let cfg = a.load_config()?;
    let quiet = a.has("--json");
    let doc = match a.positional.first().map(|name| document(&cfg, name, lang)).transpose() {
        Ok(d) => d,
        Err(why) => return Ok(refuse(why, 2)),
    };
    let mut said = Said::default();
    let scope = match (a.has("--document"), a.has("--section")) {
        (true, _) => Scope::Document,
        (_, true) => Scope::Section,
        _ => Scope::Paragraph,
    };
    let line = a.number("--line")?;
    let mut added = Vec::new();
    if line.is_some() || a.has("--document") {
        // `--file` alone names its document too (the editor knows the file)
        let whole = |p: &Path| crate::config::py_resolve(p).unwrap_or_else(|_| p.to_path_buf());
        let given = a.one("--file").map(crate::cmdkit::from_here).transpose()?.map(|f| whole(&f));
        let by_file = || {
            let want = given.as_ref()?;
            cfg.documents.iter().find(|d| [Some(&d.src), d.appendix.as_ref()].into_iter().flatten().any(|p| whole(p) == *want))
        };
        let Some(doc) = doc.as_ref().or_else(by_file) else {
            return Ok(refuse(tr("name the document to lock text in: octavo lock <name> --line N", lang), 2));
        };
        let mut files: Vec<PathBuf> = std::iter::once(doc.src.clone()).chain(doc.appendix.clone()).collect();
        files.retain(|f| f.is_file());
        if let Some(want) = &given {
            files.retain(|p| whole(p) == *want);
        } else if scope != Scope::Document {
            files.truncate(1);
        }
        if files.is_empty() {
            return Ok(refuse(say("{name} has no such file", lang, [("name", doc.name.clone().into())]), 2));
        }
        for f in files {
            match add(&f, scope, line.unwrap_or(1), lang)? {
                Ok(id) => added.push(id),
                Err(why) => return Ok(refuse(why, 1)),
            }
        }
    } else if a.has("--section") {
        return Ok(refuse(tr("name the document to lock text in: octavo lock <name> --line N", lang), 2));
    }

    let only = doc.as_ref().map(|d| d.name.as_str());
    for (option, act) in [("--accept", 'a'), ("--restore", 'r'), ("--unlock", 'u')] {
        for id in a.many(option).unwrap_or_default() {
            // each one is read anew: the one before may have moved the lines
            let Some(l) = status(&cfg, only, lang)?.into_iter().find(|l| l.id == *id && (act != 'r' || l.kept.is_some())) else {
                return Ok(refuse(say("no lock {id}", lang, [("id", id.clone().into())]), 1));
            };
            let dir = l.path.parent().unwrap_or(Path::new("."));
            let mut record = read_record(dir)?;
            let text = read_text_universal(&l.path)?;
            match act {
                'a' => {
                    accept(&mut record, &l, &text);
                }
                'r' if l.state != State::Same => {
                    let (new, note) = restore(&l, &text, lang);
                    save(&l.path, &new)?;
                    if let Some(note) = note {
                        if quiet { said.warn(note) } else { said.line(note) }
                    }
                }
                'u' => {
                    record.remove(id);
                    if let Some(m) = l.mark {
                        let mut lines: Vec<&str> = text.split('\n').collect();
                        lines.remove(m);
                        save(&l.path, &lines.join("\n"))?;
                    }
                }
                _ => {}
            }
            write_record(dir, &record).map_err(|e| format!("{RECORD}: {e}"))?;
        }
    }

    let locks = status(&cfg, only, lang)?;
    let odd = locks.iter().filter(|l| l.state != State::Same).count();
    let code = u8::from(a.has("--check") && odd > 0);
    if quiet {
        let rows: Vec<Value> = locks.iter().map(|l| as_json(&cfg, l, lang)).collect();
        let check = if locks.is_empty() { Value::Null } else { check_item(&cfg, &locks, lang) };
        said.json(&json!({"locks": rows, "changed": odd, "added": added, "check": check}));
        return Ok(said.done(code));
    }
    if locks.is_empty() {
        said.line(tr("nothing is locked. Lock a paragraph with octavo lock <name> --line N (--section, --document)", lang));
        return Ok(said.done(0));
    }
    let mut file = String::new();
    for l in &locks {
        let rel = cfg.rel(&l.path);
        if rel != file {
            said.line(format!("{}{rel}", if file.is_empty() { "" } else { "\n" }));
            file = rel;
        }
        let kind = tr(l.scope.name(), lang);
        let at = l.region.map_or("-".to_string(), |r| (r.0 + 1).to_string());
        let sign = if l.state == State::Same { ' ' } else { '!' };
        said.line(format!(" {sign} {at:>5}  {}  {kind}: {}", l.id, excerpt(l)));
        if l.state != State::Same {
            said.line(format!("          {}", l.state.text(lang)));
        }
        if l.other_changed {
            said.line(format!("          {}", tr("the other language's section changed since the two were matched", lang)));
        }
    }
    if odd > 0 {
        said.line(format!(
            "\n{}",
            say(
                "{n} {n|is|are} not as locked: --restore ID puts the text back, --accept ID keeps it as it is now",
                lang,
                [("n", odd.into())]
            )
        ));
    }
    Ok(said.done(code))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(a: &str, b: &str) -> bool {
        let n = |s: &str| normal(&s.split('\n').map(str::to_string).collect::<Vec<_>>());
        n(a) == n(b)
    }

    #[test]
    fn what_is_no_change() {
        assert!(same("One. Two\nthree.", "One.\nTwo three."));
        assert!(same("一つ。二つ。", "一つ。\n二つ。"));
        assert!(same("図 @fig-a を", "図@fig-aを"));
        assert!(!same("図 @fig-a を", "図 @fig-b を"));
        assert!(same("a\n<!-- para: x -->\nb", "a\nb"));
        assert!(!same("- a\n- b", "- a - b"));
        assert!(!same("One. Two.", "One. Too."));
        assert!(!same("a\n\nb", "a\nb"));
        assert!(!same("```\na\nb\n```", "```\na b\n```"));
    }

    #[test]
    fn blocks_are_what_a_mark_holds() {
        let text = "---\ntitle: T\n---\n\n# A\ntext\nmore\n\n- a\n\n- b\n  c\n\n| x |\n|---|\n\n: cap\n\n::: note\nin\n\nit\n:::\n\n```\n# no\n\nx\n```\n\n<!-- para: | c -->\nlast\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let got: Vec<String> = blocks(text, &lines).iter().map(|b| lines[b.1..b.2].join("/")).collect();
        assert_eq!(got, ["# A", "text/more", "- a//- b/  c", "| x |/|---|//: cap", "::: note/in//it/:::", "```/# no//x/```", "last"]);
    }
}
