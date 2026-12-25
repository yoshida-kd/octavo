//! Slides that run over, split into "title (cont.)" slides (ported from
//! `octavo/backends/typst_slides.py`: `continue_overflow`, `apply_remembered_cuts` and what they
//! call). The deck is measured with the embedded Typst, its text laid out in memory in place of
//! the file (Python writes a `.octavo-measure.typ` and runs `typst eval` each time).
//!
//! The cuts found are remembered in `<deck>.octavo-cuts.json` under the same keys as Python's
//! (SHA-256 of the rules' version, the deck's preamble, the slide's text and the files it names),
//! so either side reads what the other wrote.
//!
//! Asked through `octavo typst-server` (`{"cuts": {…}}`, `{"precut": {…}}` — the preview's kept
//! documents) or once through the internal `octavo slide-cuts` (one such request on stdin).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use typst_kit::fonts::FontStore;

use crate::typeset::{Doc, Key, Request};

/// The version of how cut candidates are chosen (cuts are remembered as "the k-th candidate";
/// change it with Python's CUT_RULES).
const CUT_RULES: &str = "2";

#[derive(Deserialize, Debug, Clone)]
pub struct CutRequest {
    pub typ: PathBuf,
    pub root: PathBuf,
    pub cont: String,
    /// What prepare_source already put in: (keys used, titles split).
    #[serde(default)]
    pub pre: Option<(Vec<String>, Vec<String>)>,
    /// Typeset the deck again (its PDF) after rewriting it.
    #[serde(default)]
    pub compile_after: bool,
}

#[derive(Deserialize, Debug, Clone)]
pub struct PrecutRequest {
    pub typ: PathBuf,
    pub root: PathBuf,
    pub cont: String,
    pub text: String,
}

static LIST_ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([-+/] |\d+\. )").unwrap());
static HEAD_EQ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(=+) (.*?)\s*$").unwrap());
static HEAD_FN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#heading\(level: (\d+)[^)]*\)\[(.*)\]\s*$").unwrap());
static BOUND_EQ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(=+) ").unwrap());
static BOUND_FN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#heading\(level: (\d+)").unwrap());
static FILE_REF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""([^"\n]+\.(?:png|jpe?g|gif|svg|webp|pdf|typ|csv|json|yaml|toml|txt|bib))""#).unwrap()
});
static SLIDE_LEVEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"slide-level: (\d+)").unwrap());
static UNESCAPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\(.)").unwrap());
static CALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#[a-z-]+\([^)]*\)").unwrap());

fn is_py_ws(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\x1c'..='\x1f')
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_ws)
}

/// Brackets left open by the line (escapes and strings not counted, but `\(` counted as an
/// opening: pandoc escapes only the `(` of `\(Un)principled`).
fn depth_change(line: &str) -> i64 {
    // Exact equivalent of:
    //   s = ESC_PAREN.replace_all(line, "(")
    //   s = ESCAPED.replace_all(&s, "")
    //   s = STRING.replace_all(&s, "")
    //   count("([{") - count(")]}")
    // Note: in `ESCAPED = \\.`, `\.` does NOT match `\n`, and lines never contain `\n`.
    // Note: after `ESC_PAREN` turns `\(` into `(`, `ESCAPED` strips `\\` and `\"` BEFORE `STRING`,
    // so `\"` is removed before string matching (turning `"a\"b"` into `"ab"`, and `\\"` into `"`).
    // Fast path when there are no backslashes or quotes (the vast majority of lines):
    let bytes = line.as_bytes();
    if !bytes.contains(&b'\\') && !bytes.contains(&b'"') {
        let mut d = 0i64;
        for &b in bytes {
            match b {
                b'(' | b'[' | b'{' => d += 1,
                b')' | b']' | b'}' => d -= 1,
                _ => {}
            }
        }
        return d;
    }
    // Step 1: apply `\(` -> `(` first so `\\(` matches original `ESC_PAREN` -> `ESCAPED` order.
    let owned;
    let work: &str = if line.contains("\\(") {
        owned = line.replace("\\(", "(");
        &owned
    } else {
        line
    };
    let wbytes = work.as_bytes();
    // Step 2: strip `\x` (matching `\\.`).
    let mut after_esc = Vec::with_capacity(wbytes.len());
    let mut i = 0;
    while i < wbytes.len() {
        if wbytes[i] == b'\\' && i + 1 < wbytes.len() {
            let ch_len = work[i + 1..].chars().next().map_or(1, char::len_utf8);
            i += 1 + ch_len;
        } else {
            after_esc.push(wbytes[i]);
            i += 1;
        }
    }
    // Step 3: strip `"..."` (no unescaped backslashes remain except possibly a trailing `\`) and count.
    let mut d = 0i64;
    let mut j = 0;
    while j < after_esc.len() {
        if after_esc[j] == b'"' {
            // Find matching closing `"` (respecting `\"` if a trailing `\` wasn't possible before it).
            let mut k = j + 1;
            let mut closed = false;
            while k < after_esc.len() {
                if after_esc[k] == b'\\' && k + 1 < after_esc.len() {
                    k += 2;
                } else if after_esc[k] == b'"' {
                    closed = true;
                    break;
                } else {
                    k += 1;
                }
            }
            if closed {
                j = k + 1;
                continue;
            }
        }
        match after_esc[j] {
            b'(' | b'[' | b'{' => d += 1,
            b')' | b']' | b'}' => d -= 1,
            _ => {}
        }
        j += 1;
    }
    d
}

/// The title (Typst markup) if the line is a slide's heading.
fn slide_heading(line: &str, level: usize) -> Option<String> {
    if let Some(c) = HEAD_EQ.captures(line)
        && c[1].len() == level
    {
        return Some(c[2].to_string());
    }
    if let Some(c) = HEAD_FN.captures(line)
        && c[1].parse::<usize>().ok() == Some(level)
    {
        return Some(c[2].to_string());
    }
    None
}

fn boundary(line: &str, level: usize) -> bool {
    if line.starts_with("#octavo-untitled-slide()") {
        return true;
    }
    if let Some(c) = BOUND_EQ.captures(line) {
        return c[1].len() <= level;
    }
    BOUND_FN.captures(line).and_then(|c| c[1].parse::<usize>().ok()).is_some_and(|n| n <= level)
}

/// A titled slide: its heading's line, its title, the lines where its blocks start.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub line: usize,
    pub title: String,
    pub heads: Vec<usize>,
}

pub fn slide_groups(lines: &[String], level: usize, start: usize) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut cur = false;
    let mut depth = 0i64;
    let mut prev_blank = true;
    for (i, line) in lines.iter().enumerate().skip(start) {
        if depth == 0 && boundary(line, level) {
            cur = false;
            if let Some(title) = slide_heading(line, level) {
                groups.push(Group { line: i, title, heads: Vec::new() });
                cur = true;
            }
            prev_blank = true;
            depth += depth_change(line);
            continue;
        }
        if cur
            && depth == 0
            && !py_strip(line).is_empty()
            && !line.starts_with('<')
            && (prev_blank || LIST_ITEM.is_match(line) || line.starts_with('#'))
            && !line.starts_with("#metadata")
        {
            groups.last_mut().unwrap().heads.push(i);
        }
        depth = (depth + depth_change(line)).max(0);
        prev_blank = py_strip(line).is_empty()
            || (line.starts_with('<') && line.trim_end_matches(is_py_ws).ends_with('>'));
    }
    groups
}

fn with_marks(lines: &[String], groups: &[Group]) -> String {
    let mut out = lines.to_vec();
    for (g, group) in groups.iter().enumerate() {
        for (k, &i) in group.heads.iter().enumerate() {
            let mark = format!("#metadata(\"{g}:{k}\")<octavo-at>");
            out[i] = match LIST_ITEM.find(&out[i]) {
                Some(m) => format!("{}{mark}{}", m.as_str(), &out[i][m.end()..]),
                None => format!("{mark}{}", out[i]),
            };
        }
    }
    out.join("\n")
}

fn group_spans(groups: &[Group], end: usize) -> Vec<(usize, usize)> {
    (0..groups.len())
        .map(|g| (groups[g].line, groups.get(g + 1).map_or(end, |n| n.line)))
        .collect()
}

fn cut(lines: &[String], at: usize, level: usize, base: &str, cont: &str) -> Vec<String> {
    let mut cand = lines.to_vec();
    cand.splice(
        at..at,
        [String::new(), format!("#heading(level: {level}, numbering: none)[{base}{cont}]"), String::new()],
    );
    cand
}

/// The letters of a title in Typst markup (for the report).
pub fn plain_title(markup: &str) -> String {
    let s = UNESCAPE.replace_all(markup, "$1");
    py_strip(&CALL.replace_all(&s, "")).to_string()
}

/// The text of a content value as `typst eval` writes it in JSON.
pub fn plain_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(plain_text).collect(),
        Value::Object(o) => {
            if o.get("func").and_then(Value::as_str) == Some("space") {
                return " ".into();
            }
            if let Some(Value::String(t)) = o.get("text") {
                return t.clone();
            }
            ["body", "children", "child"].iter().filter_map(|k| o.get(*k)).map(plain_text).collect()
        }
        _ => String::new(),
    }
}

/// A deck file: its slide level, the line its body starts at, the remembered cuts and the
/// preamble the keys are made with.
struct Deck {
    level: usize,
    start: usize,
    head: String,
    cuts: Map<String, Value>,
    base: PathBuf,
    root: PathBuf,
}

fn memo_path(typ: &Path) -> PathBuf {
    let stem = typ.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    typ.with_file_name(format!("{stem}.octavo-cuts.json"))
}

impl Deck {
    fn parse(typ: &Path, root: &Path, text: &str) -> Option<Deck> {
        let level = SLIDE_LEVEL.captures(text)?[1].parse().ok()?;
        let body = text.rfind("#show: octavo-crossref-rules")?;
        let start = text[..body].matches('\n').count() + 1;
        let head = text.split('\n').take(start).collect::<Vec<_>>().join("\n");
        let cuts = std::fs::read_to_string(memo_path(typ))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        Some(Deck {
            level,
            start,
            head,
            cuts,
            base: typ.parent().map(Path::to_path_buf).unwrap_or_default(),
            root: root.to_path_buf(),
        })
    }

    /// The key a slide's cut is remembered under (`_cut_key`).
    fn key_of(&self, chunk: &[String]) -> String {
        let mut h = Sha256::new();
        h.update(CUT_RULES.as_bytes());
        h.update(b"\0");
        h.update(self.head.as_bytes());
        h.update(b"\0");
        let text = chunk.join("\n");
        h.update(text.as_bytes());
        let mut refs: Vec<&str> = FILE_REF.captures_iter(&text).map(|c| c.get(1).unwrap().as_str()).collect();
        refs.sort();
        refs.dedup();
        for r in refs {
            let p = match r.strip_prefix('/') {
                Some(_) => self.root.join(r.trim_start_matches('/')),
                None => self.base.join(r),
            };
            let stamp = std::fs::metadata(&p).ok().and_then(|m| {
                let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
                Some(format!("\0{r}\0{}\0{}", m.len(), t.as_nanos()))
            });
            h.update(stamp.unwrap_or_else(|| format!("\0{r}\0-")).as_bytes());
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    fn cut_at(&self, key: &str) -> Option<i64> {
        // Python checks isinstance(k, int), which a JSON true also passes
        match self.cuts.get(key)? {
            Value::Number(n) => n.as_i64(),
            Value::Bool(b) => Some(i64::from(*b)),
            _ => None,
        }
    }

    /// The remembered cuts put in (`_apply_cuts`): (lines, keys used, titles split, inserted_at).
    fn apply(&self, mut lines: Vec<String>, cont: &str) -> (Vec<String>, Vec<String>, Vec<String>, Vec<usize>) {
        let (mut used, mut done, mut ats): (Vec<String>, Vec<String>, Vec<usize>) =
            (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..200 {
            let groups = slide_groups(&lines, self.level, self.start);
            let spans = group_spans(&groups, lines.len());
            let mut hit = None;
            for (g, group) in groups.iter().enumerate() {
                let key = self.key_of(&lines[spans[g].0..spans[g].1]);
                let Some(k) = self.cut_at(&key) else { continue };
                if used.contains(&key) || k < 1 || k as usize >= group.heads.len() {
                    continue;
                }
                hit = Some((key, group.title.clone(), group.heads[k as usize]));
                break;
            }
            let Some((key, title, at)) = hit else { break };
            used.push(key);
            ats.push(at);
            let base = title.strip_suffix(cont).unwrap_or(&title).to_string();
            lines = cut(&lines, at, self.level, &base, cont);
            let plain = plain_title(&base);
            if !done.contains(&plain) {
                done.push(plain);
            }
        }
        (lines, used, done, ats)
    }
}

/// How a deck's text is laid out: the marks Typst gives for some labels, None if it fails.
pub trait Measure {
    fn marks(&mut self, text: &str, labels: &[&str]) -> Option<Map<String, Value>>;
}

struct InDoc<'a> {
    doc: &'a mut Doc,
    req: Request,
}

impl Measure for InDoc<'_> {
    fn marks(&mut self, text: &str, labels: &[&str]) -> Option<Map<String, Value>> {
        self.doc.measure(&self.req, text, labels)
    }
}

/// (title, first page, pages) of each slide running over two pages or more (`overflowing_slides`).
pub type Over = (String, i64, i64);

pub fn overflowing(m: &mut dyn Measure, text: &str) -> Vec<Over> {
    let Some(got) = m.marks(text, &["octavo-slide-start", "octavo-deck-end"]) else {
        return Vec::new();
    };
    let list = |l: &str| got.get(l).and_then(Value::as_array).cloned().unwrap_or_default();
    let starts = list("octavo-slide-start");
    let last = list("octavo-deck-end").last().and_then(|m| m["page"].as_i64()).unwrap_or(0);
    let page = |v: &Value| v["page"].as_i64().unwrap_or(0);
    let mut out = Vec::new();
    for (i, s) in starts.iter().enumerate() {
        let end = starts.get(i + 1).map_or(last, |n| page(n) - 1);
        if end > page(s) {
            out.push((py_strip(&plain_text(&s["value"])).to_string(), page(s), end - page(s) + 1));
        }
    }
    out
}

fn measure_heads(m: &mut dyn Measure, text: &str) -> HashMap<(usize, usize), i64> {
    let mut pages = HashMap::new();
    let Some(got) = m.marks(text, &["octavo-at"]) else { return pages };
    for it in got.get("octavo-at").and_then(Value::as_array).into_iter().flatten() {
        let v = match &it["value"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if let Some((g, k)) = v.split_once(':')
            && let (Ok(g), Ok(k)) = (g.parse(), k.parse())
        {
            pages.insert((g, k), it["page"].as_i64().unwrap_or(0));
        }
    }
    pages
}

/// What `continue_overflow` gives: titles split, the slides still running over (None = the last
/// form not measured), and the text if it changed.
pub struct Outcome {
    pub done: Vec<String>,
    pub left: Option<Vec<Over>>,
    pub text: Option<String>,
    pub memo: Vec<(String, i64)>,
    /// 0-based line indices where 3-line continuation headings were spliced in, in order.
    pub inserted_at: Vec<usize>,
}

/// `continue_overflow` on the deck's text, measured with `m`; the memo is read from beside `typ`
/// but neither it nor the deck is written here.
pub fn continue_overflow(m: &mut dyn Measure, typ: &Path, root: &Path, text: &str, cont: &str,
                         pre: Option<&(Vec<String>, Vec<String>)>, rounds: usize) -> Outcome {
    let Some(deck) = Deck::parse(typ, root, text) else {
        return Outcome { done: Vec::new(), left: None, text: None, memo: Vec::new(), inserted_at: Vec::new() };
    };
    let (level, start) = (deck.level, deck.start);
    let mut text = text.to_string();
    let (used, mut done, mut changed, mut inserted_at) = match pre {
        Some((used, done)) => (used.clone(), done.clone(), false, Vec::new()),
        None => {
            let (lines, used, done, ats) = deck.apply(text.split('\n').map(str::to_string).collect(), cont);
            text = lines.join("\n");
            let changed = !used.is_empty();
            (used, done, changed, ats)
        }
    };
    let mut keep: Vec<(String, i64)> = Vec::new();
    let set = |keep: &mut Vec<(String, i64)>, k: String, v: i64| match keep.iter_mut().find(|e| e.0 == k) {
        Some(e) => e.1 = v,
        None => keep.push((k, v)),
    };
    for k in &used {
        if let Some(v) = deck.cut_at(k) {
            set(&mut keep, k.clone(), v);
        }
    }
    let mut given_up: HashSet<i64> = HashSet::new();
    let mut left = None;
    for _ in 0..rounds {
        let now = overflowing(m, &text);
        left = Some(now.clone());
        let over: HashSet<i64> =
            now.iter().filter(|o| !o.0.is_empty()).map(|o| o.1).filter(|p| !given_up.contains(p)).collect();
        if over.is_empty() {
            break;
        }
        left = None;
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let groups = slide_groups(&lines, level, start);
        let pages = measure_heads(m, &with_marks(&lines, &groups));
        if pages.is_empty() {
            break;
        }
        let spans = group_spans(&groups, lines.len());
        let mut target = None;
        for (g, group) in groups.iter().enumerate() {
            let Some(p) = pages.get(&(g, 0)) else { continue };
            if group.heads.len() >= 2 && over.contains(p) {
                let key = deck.key_of(&lines[spans[g].0..spans[g].1]);
                if deck.cut_at(&key) == Some(0) {
                    set(&mut keep, key, 0);
                    given_up.insert(*p);
                    continue;
                }
                target = Some(g);
                break;
            }
        }
        let Some(g) = target else {
            left = Some(now);
            break;
        };
        let group = &groups[g];
        let p0 = pages[&(g, 0)];
        let n = group.heads.len();
        let mut k = (1..n).find(|&k| *pages.get(&(g, k)).unwrap_or(&p0) > p0).unwrap_or(n - 1);
        let base = group.title.strip_suffix(cont).unwrap_or(&group.title).to_string();
        let mut found = None;
        while k >= 1 {
            let at = group.heads[k];
            let cand = cut(&lines, at, level, &base, cont).join("\n");
            if !overflowing(m, &cand).iter().any(|o| o.1 == p0) {
                found = Some((cand, at));
                break;
            }
            k -= 1;
        }
        let key = deck.key_of(&lines[spans[g].0..spans[g].1]);
        let Some((cand, at)) = found else {
            given_up.insert(p0);
            set(&mut keep, key, 0);
            continue;
        };
        set(&mut keep, key, k as i64);
        text = cand;
        inserted_at.push(at);
        changed = true;
        let plain = plain_title(&base);
        if !done.contains(&plain) {
            done.push(plain);
        }
    }
    Outcome { done, left, text: changed.then_some(text), memo: keep, inserted_at }
}

/// `json.dumps(keep, indent=0, sort_keys=True)`.
fn memo_json(keep: &[(String, i64)]) -> String {
    let mut keep = keep.to_vec();
    keep.sort();
    let items: Vec<String> =
        keep.iter().map(|(k, v)| format!("{}: {v}", Value::String(k.clone()))).collect();
    format!("{{\n{}\n}}", items.join(",\n"))
}

/// Write `text` whole, only if it differs (as build.put_text). True if written.
fn put_text(path: &Path, text: &str) -> std::io::Result<bool> {
    if read_text(path).is_ok_and(|t| t == text) {
        return Ok(false);
    }
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(true)
}

/// A text file read as Python's `read_text` reads it: CRLF (Python writes it on Windows) as LF.
fn read_text(path: &Path) -> std::io::Result<String> {
    let t = std::fs::read_to_string(path)?;
    Ok(if t.contains('\r') { t.replace("\r\n", "\n").replace('\r', "\n") } else { t })
}

fn cuts(doc: &mut Doc, base: &Request, r: &CutRequest) -> Value {
    let text = match read_text(&r.typ) {
        Ok(t) => t,
        Err(e) => return json!({"id": base.id, "ok": false, "error": format!("{}: {e}", r.typ.display())}),
    };
    let mut m = InDoc { doc, req: Request { root: r.root.clone(), main: r.typ.clone(), ..Default::default() } };
    let out = continue_overflow(&mut m, &r.typ, &r.root, &text, &r.cont, r.pre.as_ref(), 30);
    let memo = memo_path(&r.typ);
    if Deck::parse(&r.typ, &r.root, &text).is_some() {
        let _ = if out.memo.is_empty() {
            std::fs::remove_file(&memo).or(Ok(()))
        } else {
            std::fs::write(&memo, memo_json(&out.memo))
        };
    }
    let mut written = false;
    if let Some(t) = &out.text {
        written = put_text(&r.typ, t).unwrap_or(false);
        crate::linemap::shift_sidecar(&r.typ, &text, t, &out.inserted_at);
        if r.compile_after {
            let req = Request { root: r.root.clone(), main: r.typ.clone(), pdf: Some(r.typ.with_extension("pdf")),
                                force: true, ..Default::default() };
            m.doc.compile(&req);
        }
    }
    json!({"id": base.id, "ok": true, "done": out.done, "left": out.left, "written": written})
}

fn precut(r: &PrecutRequest) -> Value {
    let (text, used, done) = precut_text(&r.typ, &r.root, &r.cont, &r.text);
    json!({"ok": true, "text": text, "used": used, "done": done})
}

/// Apply remembered slide cuts to `text` in-process (same as `apply_remembered_cuts`),
/// also returning the 0-based line indices where 3-line continuation headings were inserted.
pub fn precut_text_with_ats(
    typ: &Path,
    root: &Path,
    cont: &str,
    text: &str,
) -> (String, Vec<String>, Vec<String>, Vec<usize>) {
    let Some(deck) = Deck::parse(typ, root, text) else {
        return (text.to_string(), Vec::new(), Vec::new(), Vec::new());
    };
    if deck.cuts.is_empty() {
        return (text.to_string(), Vec::new(), Vec::new(), Vec::new());
    }
    let (lines, used, done, ats) = deck.apply(text.split('\n').map(str::to_string).collect(), cont);
    (lines.join("\n"), used, done, ats)
}

/// Apply remembered slide cuts to `text` in-process (same as `apply_remembered_cuts`).
pub fn precut_text(typ: &Path, root: &Path, cont: &str, text: &str) -> (String, Vec<String>, Vec<String>) {
    let (out, used, done, _) = precut_text_with_ats(typ, root, cont, text);
    (out, used, done)
}

/// Result of running `run_cuts` in-process.
pub struct CutOutcome {
    pub done: Vec<String>,
    pub left: Option<Vec<Over>>,
}

/// Run `continue_overflow` in-process, writing the memo and updated deck (and recompiling if
/// `compile_after` is true), mirroring `cuts`.
pub fn run_cuts(
    r: &CutRequest,
    fonts: &Arc<FontStore>,
    docs: &mut HashMap<Key, Doc>,
) -> Result<CutOutcome, String> {
    let text = read_text(&r.typ).map_err(|e| format!("{}: {e}", r.typ.display()))?;
    let doc_req = Request { root: r.root.clone(), main: r.typ.clone(), ..Default::default() };
    let doc = crate::typeset::doc_for(docs, &doc_req, fonts)?;
    let mut m = InDoc { doc, req: doc_req };
    let out = continue_overflow(&mut m, &r.typ, &r.root, &text, &r.cont, r.pre.as_ref(), 30);
    let memo = memo_path(&r.typ);
    if Deck::parse(&r.typ, &r.root, &text).is_some() {
        let _ = if out.memo.is_empty() {
            std::fs::remove_file(&memo).or(Ok(()))
        } else {
            std::fs::write(&memo, memo_json(&out.memo))
        };
    }
    if let Some(t) = &out.text {
        let _ = put_text(&r.typ, t);
        crate::linemap::shift_sidecar(&r.typ, &text, t, &out.inserted_at);
        if r.compile_after {
            let req = Request {
                root: r.root.clone(),
                main: r.typ.clone(),
                pdf: Some(r.typ.with_extension("pdf")),
                force: true,
                ..Default::default()
            };
            m.doc.compile(&req);
        }
    }
    Ok(CutOutcome { done: out.done, left: out.left })
}

/// Read overflowing slides from a compiled document's marks (`overflowing_slides`).
pub fn overflowing_from_marks(marks: &Map<String, Value>) -> Vec<Over> {
    let list = |l: &str| marks.get(l).and_then(Value::as_array).cloned().unwrap_or_default();
    let starts = list("octavo-slide-start");
    let last = list("octavo-deck-end").last().and_then(|m| m["page"].as_i64()).unwrap_or(0);
    let page = |v: &Value| v["page"].as_i64().unwrap_or(0);
    let mut out = Vec::new();
    for (i, s) in starts.iter().enumerate() {
        let end = starts.get(i + 1).map_or(last, |n| page(n) - 1);
        if end > page(s) {
            out.push((py_strip(&plain_text(&s["value"])).to_string(), page(s), end - page(s) + 1));
        }
    }
    out
}

/// The answer to a `cuts` / `precut` request, with the kept documents.
pub fn answer(req: &Request, fonts: &Arc<FontStore>, docs: &mut HashMap<Key, Doc>) -> Value {
    if let Some(r) = &req.precut {
        let mut a = precut(r);
        a["id"] = req.id.clone();
        return a;
    }
    let Some(r) = &req.cuts else { return json!({"id": req.id, "ok": false}) };
    let doc_req = Request { root: r.root.clone(), main: r.typ.clone(), ..Default::default() };
    match crate::typeset::doc_for(docs, &doc_req, fonts) {
        Ok(doc) => cuts(doc, req, r),
        Err(e) => json!({"id": req.id, "ok": false, "error": e}),
    }
}

/// `octavo slide-cuts`: one request on stdin, the answer on stdout.
pub fn command() -> std::process::ExitCode {
    use std::io::{Read, Write};
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return std::process::ExitCode::FAILURE;
    }
    let req: Request = match serde_json::from_str(&input) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("octavo slide-cuts: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    // fonts are scanned only if Typst is needed
    let a = if req.precut.is_some() {
        answer(&req, &Arc::new(FontStore::new()), &mut HashMap::new())
    } else {
        answer(&req, &Arc::new(crate::typeset::fonts()), &mut HashMap::new())
    };
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{a}").is_err() {
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deck_written_with_crlf_reads_as_python_reads_it() {
        // Python writes text with CRLF on Windows and reads it back as LF; the keys must agree
        let d = std::env::temp_dir().join(format!("octavo-crlf-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("deck.typ");
        std::fs::write(&p, "a\r\nb\r\n").unwrap();
        assert_eq!(read_text(&p).unwrap(), "a\nb\n");
        assert!(!put_text(&p, "a\nb\n").unwrap());
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn v(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_cut_inside_the_reference_list() {
        let lines = v(&["=== References", "<bibliography>", "#block[", "#block[",
                        "Schuster. 2020. “\\(Un)principled Principals.”", "", "] <ref-a>",
                        "#block[", "Tanabe. 1993.", "] <ref-b>", "] <refs>", "", "=== Next", "- one"]);
        let groups = slide_groups(&lines, 3, 0);
        let got: Vec<(usize, Vec<usize>)> = groups.iter().map(|g| (g.line, g.heads.clone())).collect();
        assert_eq!(got, vec![(0, vec![2]), (12, vec![13])]);
    }

    #[test]
    fn marks_titles_and_memo() {
        let lines = v(&["== A", "", "- one", "- two", "", "para", "== B", "text"]);
        let groups = slide_groups(&lines, 2, 0);
        assert_eq!(groups[0].heads, vec![2, 3, 5]);
        assert_eq!(with_marks(&lines, &groups[..1]).split('\n').nth(3).unwrap(),
                   "- #metadata(\"0:1\")<octavo-at>two");
        assert_eq!(plain_title("Why \\#1 #emph(x)matters "), "Why #1 matters");
        assert_eq!(plain_text(&json!([{"func": "text", "text": "a"}, {"func": "space"},
                                      {"func": "strong", "body": {"func": "text", "text": "b"}}])), "a b");
        assert_eq!(memo_json(&[("k1".into(), 2), ("k2".into(), 0)]), "{\n\"k1\": 2,\n\"k2\": 0\n}");
    }

    /// A measurer that answers from a table of texts.
    struct Fixed(Vec<(String, Map<String, Value>)>);
    impl Measure for Fixed {
        fn marks(&mut self, text: &str, _labels: &[&str]) -> Option<Map<String, Value>> {
            self.0.iter().find(|(t, _)| t == text).map(|(_, m)| m.clone())
        }
    }

    #[test]
    fn overflowing_reads_the_marks() {
        let m = json!({"octavo-slide-start": [{"value": "A", "page": 2}, {"value": [{"text": "B"}], "page": 3},
                                              {"value": "", "page": 6}],
                       "octavo-deck-end": [{"value": null, "page": 8}]});
        let mut f = Fixed(vec![("t".into(), m.as_object().unwrap().clone())]);
        assert_eq!(overflowing(&mut f, "t"), vec![("B".into(), 3, 3), (String::new(), 6, 3)]);
        assert!(overflowing(&mut f, "other").is_empty());
    }
}
