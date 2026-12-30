//! `octavo migrate --toml`: the old settings file `octavo.config.py` into `octavo.toml`. Ported from
//! `octavo/configmove.py` and the writing half of `octavo/tomlio.py`.
//!
//! The old file is Python, and nothing here runs it: only `CONFIG = {…}` written as plain values
//! (strings, numbers, True / False / None, lists, tuples, dicts) is read. Anything else — a computed
//! value, an import — is refused.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::cli_json::{read_text_universal, tr, tr_pairs};
use crate::config::{self, Config};
use crate::prepare::preprocess::{is_py_ws, py_strip};

pub const OLD: &str = "octavo.config.py";
const NEW: &str = "octavo.toml";

// ---------------------------------------------------------------- reading Python's plain values

/// Why a text is not read: `Bad` is what Python would not take as a plain value either; `Unsure` is
/// something Python may well read, which this does not.
#[derive(Debug, PartialEq)]
enum Stop {
    Bad,
    Unsure,
}

type Read<T> = Result<T, Stop>;

#[derive(Debug, Clone)]
enum Kind {
    Plain(Value),
    List(Vec<Node>),
    Dict(Vec<(Key, usize, Node)>),
}

#[derive(Debug, Clone, PartialEq)]
enum Key {
    Name(String),
    /// `('smith2020', 'no publisher')`, the older `bib_accepted`.
    Pair(String, String),
}

/// A value and the lines it starts and ends on (as Python's `lineno` / `end_lineno`).
#[derive(Debug, Clone)]
struct Node {
    kind: Kind,
    line: usize,
    end: usize,
}

struct Reader {
    s: Vec<char>,
    i: usize,
    line: usize,
    col: usize,
    /// line -> (column, the comment with its `#`)
    comments: BTreeMap<usize, (usize, String)>,
}

impl Reader {
    fn new(text: &str) -> Self {
        Reader { s: text.chars().collect(), i: 0, line: 1, col: 0, comments: BTreeMap::new() }
    }

    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 0;
        } else {
            self.col += 1;
        }
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.peek() == Some(c);
        if is {
            self.next();
        }
        is
    }

    /// Spaces and comments, and line ends too inside brackets and between statements.
    fn skip(&mut self, lines: bool) {
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\x0c' => {
                    self.next();
                }
                '\n' if lines => {
                    self.next();
                }
                '#' => {
                    let (line, col, from) = (self.line, self.col, self.i);
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.next();
                    }
                    self.comments.insert(line, (col, self.s[from..self.i].iter().collect()));
                }
                _ => break,
            }
        }
    }

    fn word(&mut self) -> String {
        let from = self.i;
        while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            self.next();
        }
        self.s[from..self.i].iter().collect()
    }

    fn value(&mut self) -> Read<Node> {
        let line = self.line;
        let kind = match self.peek().ok_or(Stop::Bad)? {
            '\'' | '"' => return self.strings(),
            '{' => self.dict()?,
            '[' => {
                self.next();
                Kind::List(self.items(']')?.0)
            }
            '(' => {
                self.next();
                let (mut items, comma) = self.items(')')?;
                if items.len() == 1 && !comma {
                    return Ok(items.remove(0)); // brackets around one value
                }
                Kind::List(items)
            }
            '-' => {
                self.next();
                self.skip(true);
                match self.number()? {
                    Value::Number(n) if n.is_i64() => {
                        Kind::Plain(n.as_i64().unwrap_or_default().checked_neg().ok_or(Stop::Unsure)?.into())
                    }
                    n => Kind::Plain((-n.as_f64().ok_or(Stop::Unsure)?).into()),
                }
            }
            c if c.is_ascii_digit() || c == '.' => Kind::Plain(self.number()?),
            c if c.is_alphabetic() || c == '_' => {
                let word = self.word();
                match word.as_str() {
                    "True" => Kind::Plain(true.into()),
                    "False" => Kind::Plain(false.into()),
                    "None" => Kind::Plain(Value::Null),
                    // r'…', b'…', '…' with a prefix
                    _ if matches!(self.peek(), Some('\'' | '"')) => return Err(Stop::Unsure),
                    _ => return Err(Stop::Bad),
                }
            }
            _ => return Err(Stop::Bad),
        };
        Ok(Node { kind, line, end: self.line })
    }

    /// The items up to `close`, and whether a comma came after the last one.
    fn items(&mut self, close: char) -> Read<(Vec<Node>, bool)> {
        let mut out = Vec::new();
        let mut comma = false;
        loop {
            self.skip(true);
            if self.eat(close) {
                return Ok((out, comma));
            }
            if !out.is_empty() && !comma {
                return Err(Stop::Bad);
            }
            out.push(self.value()?);
            self.skip(true);
            comma = self.eat(',');
        }
    }

    fn dict(&mut self) -> Read<Kind> {
        self.next();
        let mut out: Vec<(Key, usize, Node)> = Vec::new();
        let mut comma = true;
        loop {
            self.skip(true);
            if self.eat('}') {
                return Ok(Kind::Dict(out));
            }
            if !comma {
                return Err(Stop::Bad);
            }
            let k = self.value()?;
            self.skip(true);
            if !self.eat(':') {
                return Err(if matches!(self.peek(), Some(',' | '}')) { Stop::Unsure } else { Stop::Bad });
            }
            let name = match &k.kind {
                Kind::Plain(Value::String(s)) => Key::Name(s.clone()),
                Kind::List(v) => match v.iter().map(|n| &n.kind).collect::<Vec<_>>()[..] {
                    [Kind::Plain(Value::String(a)), Kind::Plain(Value::String(b))] => Key::Pair(a.clone(), b.clone()),
                    _ => return Err(Stop::Unsure),
                },
                _ => return Err(Stop::Unsure),
            };
            if out.iter().any(|(k, ..)| *k == name) {
                return Err(Stop::Unsure);
            }
            self.skip(true);
            let v = self.value()?;
            out.push((name, k.line, v));
            self.skip(true);
            comma = self.eat(',');
        }
    }

    fn number(&mut self) -> Read<Value> {
        let from = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') {
            self.next();
        }
        let s: String = self.s[from..self.i].iter().collect();
        if s.is_empty() {
            return Err(Stop::Bad);
        }
        let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        if digits(&s) && (s == "0" || !s.starts_with('0')) {
            return s.parse::<i64>().map(Value::from).map_err(|_| Stop::Unsure);
        }
        if let Some((a, b)) = s.split_once('.')
            && digits(a)
            && digits(b)
        {
            let f: f64 = s.parse().map_err(|_| Stop::Unsure)?;
            // where Python writes the number without an exponent
            if f == 0.0 || (1e-4..1e16).contains(&f) {
                return Ok(f.into());
            }
        }
        Err(Stop::Unsure)
    }

    /// One string, or several side by side.
    fn strings(&mut self) -> Read<Node> {
        let line = self.line;
        let mut text = String::new();
        loop {
            self.string(&mut text)?;
            let end = self.line;
            let back = (self.i, self.line, self.col);
            self.skip(true);
            if !matches!(self.peek(), Some('\'' | '"')) {
                (self.i, self.line, self.col) = back;
                return Ok(Node { kind: Kind::Plain(text.into()), line, end });
            }
        }
    }

    fn string(&mut self, out: &mut String) -> Read<()> {
        let q = self.next().ok_or(Stop::Bad)?;
        let long = self.s[self.i..].starts_with(&[q, q]);
        if long {
            self.next();
            self.next();
        }
        loop {
            let c = self.next().ok_or(Stop::Bad)?;
            if c == q {
                if !long {
                    return Ok(());
                }
                if self.s[self.i..].starts_with(&[q, q]) {
                    self.next();
                    self.next();
                    return Ok(());
                }
            } else if c == '\n' && !long {
                return Err(Stop::Bad);
            } else if c == '\\' {
                self.escape(out)?;
                continue;
            }
            out.push(c);
        }
    }

    fn escape(&mut self, out: &mut String) -> Read<()> {
        let hex = match self.next().ok_or(Stop::Bad)? {
            '\n' => return Ok(()),
            'n' => return done(out, '\n'),
            't' => return done(out, '\t'),
            'r' => return done(out, '\r'),
            c @ ('\\' | '\'' | '"') => return done(out, c),
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => return Err(Stop::Unsure),
        };
        let mut n = 0u32;
        for _ in 0..hex {
            let d = self.next().and_then(|c| c.to_digit(16)).ok_or(Stop::Bad)?;
            n = n.checked_mul(16).ok_or(Stop::Bad)? + d;
        }
        done(out, char::from_u32(n).ok_or(Stop::Unsure)?)
    }
}

fn done(out: &mut String, c: char) -> Read<()> {
    out.push(c);
    Ok(())
}

/// The old settings file: what is said at its top, its comments, and `CONFIG`.
struct OldFile {
    docstring: Option<String>,
    comments: BTreeMap<usize, (usize, String)>,
    lines: Vec<String>,
    entries: Vec<(Key, usize, Node)>,
    line: usize,
    end: usize,
}

fn read_old(text: &str) -> Read<OldFile> {
    let mut r = Reader::new(text);
    let mut docstring = None;
    r.skip(true);
    if matches!(r.peek(), Some('\'' | '"')) {
        if r.col != 0 {
            return Err(Stop::Bad);
        }
        let mut s = String::new();
        r.string(&mut s)?;
        r.skip(false);
        if !matches!(r.peek(), None | Some('\n')) || s.contains('\t') {
            return Err(Stop::Unsure);
        }
        docstring = Some(clean_doc(&s)).filter(|d| !d.is_empty());
        r.skip(true);
    }
    if r.col != 0 || r.word() != "CONFIG" {
        return Err(Stop::Bad);
    }
    r.skip(false);
    if !r.eat('=') {
        return Err(Stop::Bad);
    }
    r.skip(false);
    if r.peek() != Some('{') {
        return Err(Stop::Bad);
    }
    let node = r.value()?;
    r.skip(true);
    let Kind::Dict(entries) = node.kind else { return Err(Stop::Bad) };
    if r.peek().is_some() {
        return Err(Stop::Unsure); // something after the settings, which may change them
    }
    Ok(OldFile {
        docstring,
        comments: r.comments,
        lines: text.split('\n').map(str::to_string).collect(),
        entries,
        line: node.line,
        end: node.end,
    })
}

/// `inspect.cleandoc`, then `strip()`.
fn clean_doc(s: &str) -> String {
    let lines: Vec<&str> = s.split('\n').collect();
    let indent = |l: &str| l.chars().take_while(|c| is_py_ws(*c)).count();
    let margin = lines[1..].iter().filter(|l| !py_strip(l).is_empty()).map(|l| indent(l)).min().unwrap_or(0);
    let mut out = vec![lines[0].trim_start_matches(is_py_ws).to_string()];
    out.extend(lines[1..].iter().map(|l| l.chars().skip(margin).collect::<String>()));
    py_strip(&out.join("\n")).to_string()
}

fn plain(node: &Node) -> Read<Value> {
    Ok(match &node.kind {
        Kind::Plain(v) => v.clone(),
        Kind::List(v) => Value::Array(v.iter().map(plain).collect::<Read<_>>()?),
        Kind::Dict(v) => {
            let mut m = Map::new();
            for (k, _, v) in v {
                let Key::Name(k) = k else { return Err(Stop::Unsure) };
                m.insert(k.clone(), plain(v)?);
            }
            Value::Object(m)
        }
    })
}

/// The settings with `bib_accepted` as TOML can hold it: `{(key, finding): reason}` -> `{key: {finding: reason}}`.
fn settings(entries: &[(Key, usize, Node)]) -> Read<Map<String, Value>> {
    let mut out = Map::new();
    for (k, _, node) in entries {
        let Key::Name(name) = k else { return Err(Stop::Unsure) };
        let value = match &node.kind {
            Kind::Dict(v) if name == "bib_accepted" && v.iter().any(|(k, ..)| matches!(k, Key::Pair(..))) => {
                let mut m = Map::new();
                for (k, _, v) in v {
                    match k {
                        Key::Name(k) => {
                            m.insert(k.clone(), plain(v)?);
                        }
                        Key::Pair(k, finding) => match m.entry(k.clone()).or_insert_with(|| Value::Object(Map::new())) {
                            Value::Object(of) => {
                                of.insert(finding.clone(), plain(v)?);
                            }
                            _ => return Err(Stop::Unsure),
                        },
                    }
                }
                Value::Object(m)
            }
            _ => plain(node)?,
        };
        out.insert(name.clone(), value);
    }
    Ok(out)
}

// ---------------------------------------------------------------- writing TOML

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Step {
    Key(String),
    Item(usize),
}

type Place = Vec<Step>;
/// The comment lines above a line of the TOML, and the one at its end.
type Said = (Vec<String>, Option<String>);

fn at(path: &[Step], more: &[Step]) -> Place {
    [path, more].concat()
}

fn key(k: &str) -> String {
    if !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        k.to_string()
    } else {
        quoted(k)
    }
}

fn quoted(s: &str) -> String {
    Value::from(s).to_string()
}

fn value(v: &Value) -> String {
    match v {
        Value::Null => quoted("none"),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.to_string(),
            None => format!("{:?}", n.as_f64().unwrap_or_default()),
        },
        Value::Array(a) => format!("[{}]", a.iter().map(value).collect::<Vec<_>>().join(", ")),
        Value::Object(m) if m.is_empty() => "{}".into(),
        Value::Object(m) => {
            format!("{{ {} }}", m.iter().map(|(k, v)| format!("{} = {}", key(k), value(v))).collect::<Vec<_>>().join(", "))
        }
        _ => v.to_string(),
    }
}

/// The items of a list of tables (`[[…]]`).
fn tables(v: &Value) -> Option<Vec<&Map<String, Value>>> {
    let a = v.as_array().filter(|a| !a.is_empty())?;
    a.iter().map(Value::as_object).collect()
}

fn one_line(v: &Value) -> bool {
    !v.is_object() && tables(v).is_none()
}

/// A table that holds only tables is written without a heading of its own.
fn has_heading(t: &Map<String, Value>) -> bool {
    t.is_empty() || t.values().any(|v| !v.is_object())
}

fn heading(path: &[Step]) -> String {
    let names: Vec<String> = path.iter().map(|s| if let Step::Key(k) = s { key(k) } else { String::new() }).collect();
    names.join(".")
}

fn block(path: &[Step], table: &Map<String, Value>, out: &mut Vec<String>, said: &HashMap<Place, Said>) {
    let put = |out: &mut Vec<String>, place: &Place, line: String| {
        let (above, end) = said.get(place).cloned().unwrap_or_default();
        out.extend(above);
        out.push(line + &tail(end.as_deref()));
    };
    for (k, v) in table.iter().filter(|(_, v)| one_line(v)) {
        put(out, &at(path, &[Step::Key(k.clone())]), format!("{} = {}", key(k), value(v)));
    }
    for (k, v) in table {
        let here = at(path, &[Step::Key(k.clone())]);
        if let Some(t) = v.as_object() {
            if has_heading(t) {
                out.push(String::new());
                put(out, &here, format!("[{}]", heading(&here)));
            }
            block(&here, t, out, said);
        } else if let Some(items) = tables(v) {
            for (n, item) in items.into_iter().enumerate() {
                out.push(String::new());
                put(out, &at(&here, &[Step::Item(n)]), format!("[[{}]]", heading(&here)));
                for (k, v) in item {
                    put(out, &at(&here, &[Step::Item(n), Step::Key(k.clone())]), format!("{} = {}", key(k), value(v)));
                }
            }
        }
    }
}

/// The places `block` writes a line for: whether the line holds the whole value, or is a heading.
fn places(path: &[Step], table: &Map<String, Value>, got: &mut HashMap<Place, bool>) {
    for (k, v) in table {
        let here = at(path, &[Step::Key(k.clone())]);
        if let Some(t) = v.as_object() {
            if has_heading(t) {
                got.insert(here.clone(), false);
            }
            places(&here, t, got);
        } else if let Some(items) = tables(v) {
            for (n, item) in items.into_iter().enumerate() {
                got.insert(at(&here, &[Step::Item(n)]), false);
                got.extend(item.keys().map(|k| (at(&here, &[Step::Item(n), Step::Key(k.clone())]), true)));
            }
        } else {
            got.insert(here, true);
        }
    }
}

fn tail(comment: Option<&str>) -> String {
    comment.filter(|c| !c.is_empty()).map(|c| format!("  # {c}")).unwrap_or_default()
}

/// The comments of the old file, placed for the new one.
#[derive(Default)]
struct Comments {
    header: Vec<String>,
    /// top-level key -> its comments
    keys: HashMap<String, Said>,
    /// inside a table
    inner: HashMap<Place, Said>,
    /// blocks that belong to no key; before the first table, so that a sample line made real does
    /// not fall into the table above it
    loose: Vec<Vec<String>>,
    footer: Vec<String>,
}

fn dumps(cfg: &Map<String, Value>, c: &Comments) -> String {
    let mut out: Vec<String> = c
        .header
        .iter()
        .map(|l| if l.is_empty() { "#".into() } else { format!("# {l}").trim_end_matches(is_py_ws).to_string() })
        .collect();
    if !out.is_empty() {
        out.push(String::new());
    }
    let gap = |out: &mut Vec<String>| {
        if out.last().is_some_and(|l| !l.is_empty()) {
            out.push(String::new());
        }
    };
    let nothing = Said::default();
    let said = |k: &String| c.keys.get(k).unwrap_or(&nothing);
    for (k, v) in cfg.iter().filter(|(_, v)| one_line(v)) {
        let (above, end) = said(k);
        if !above.is_empty() {
            gap(&mut out);
        }
        out.extend(above.iter().cloned());
        out.push(format!("{} = {}{}", key(k), value(v), tail(end.as_deref())));
    }
    for b in &c.loose {
        gap(&mut out);
        out.extend(b.iter().cloned());
    }
    for (k, v) in cfg.iter().filter(|(_, v)| !one_line(v)) {
        gap(&mut out);
        let (above, end) = said(k);
        out.extend(above.iter().cloned());
        let mut part = Vec::new();
        block(&[], &Map::from_iter([(k.clone(), v.clone())]), &mut part, &c.inner);
        let blank = part.iter().take_while(|l| l.is_empty()).count();
        part.drain(..blank);
        if let Some(first) = part.first_mut() {
            first.push_str(&tail(end.as_deref()));
        }
        out.extend(part);
    }
    out.extend(c.footer.iter().cloned());
    format!("{}\n", out.join("\n").trim_end_matches(is_py_ws))
}

// ---------------------------------------------------------------- the comments

static SAMPLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^['"][\w-]+['"]\s*:"#).unwrap());

/// A sample line in a comment, `'csl': 'apa',  # why`, as `csl = "apa"  # why`; None = words.
fn sample(text: &str) -> Read<Option<String>> {
    let body = py_strip(text);
    if !SAMPLE.is_match(body) {
        return Ok(None);
    }
    let cuts = std::iter::once(None).chain(body.match_indices('#').map(|(i, _)| Some(i)));
    for cut in cuts {
        let (code, rest) = cut.map_or((body, ""), |i| (&body[..i], py_strip(&body[i + 1..])));
        let code = code.trim_end_matches(is_py_ws).trim_end_matches(',');
        let mut r = Reader::new(&format!("{{{code}}}"));
        let entries = match r.dict() {
            Ok(Kind::Dict(d)) if r.peek().is_none() => d,
            Err(Stop::Unsure) => return Err(Stop::Unsure),
            _ => continue,
        };
        if entries.len() != 1 {
            return Ok(None);
        }
        let of = settings(&entries)?;
        let Some((k, v)) = of.iter().next() else { return Ok(None) };
        let why = if rest.is_empty() { String::new() } else { format!("  # {rest}") };
        return Ok(Some(format!("{} = {}{why}", key(k), value(v))));
    }
    Ok(None)
}

fn comment_line(raw: &str) -> Read<String> {
    let text = raw.strip_prefix('#').unwrap_or(raw);
    Ok(match sample(text)? {
        Some(s) => {
            let lead: String = text.chars().take_while(|c| is_py_ws(*c)).collect();
            format!("#{}{s}", if lead.is_empty() { " " } else { &lead })
        }
        None => format!("#{text}"),
    })
}

fn end_comment(raw: &str) -> String {
    py_strip(raw.trim_start_matches('#')).to_string()
}

/// Where the values inside `node` are written: (place, first line, last line), the outer ones first.
fn nodes(path: &[Step], node: &Node, names: &HashMap<Place, bool>, out: &mut Vec<(Place, usize, usize)>) {
    let mut add = |here: Place, line: usize, v: &Node| {
        if names.contains_key(&here) {
            out.push((here.clone(), line, v.end));
        }
        nodes(&here, v, names, out);
    };
    match &node.kind {
        Kind::Dict(d) => {
            for (k, line, v) in d {
                if let Key::Name(k) = k {
                    add(at(path, &[Step::Key(k.clone())]), *line, v);
                }
            }
        }
        Kind::List(l) => {
            for (n, v) in l.iter().enumerate() {
                add(at(path, &[Step::Item(n)]), v.line, v);
            }
        }
        Kind::Plain(_) => {}
    }
}

/// The comments inside a value (`rows`: line, alone on its line, text) given to the lines written for
/// it; returned are those with no such line, for above the top-level key.
fn inner_comments(
    name: &str,
    node: &Node,
    v: &Value,
    rows: &[(usize, bool, &str)],
    got: &mut HashMap<Place, Said>,
) -> Read<Vec<String>> {
    let top = vec![Step::Key(name.to_string())];
    let mut names = HashMap::new();
    places(&[], &Map::from_iter([(name.to_string(), v.clone())]), &mut names);
    let mut spots = Vec::new();
    nodes(&top, node, &names, &mut spots);
    let mut left = Vec::new();
    for &(line, own, raw) in rows {
        if !own && let Some((p, ..)) = spots.iter().find(|s| s.2 == line) {
            let said = got.entry(p.clone()).or_default();
            if said.1.is_none() {
                said.1 = Some(end_comment(raw));
                continue;
            }
        }
        // in the middle of a value written on one line: above it; else above what is written next
        let within = spots.iter().find(|(p, a, b)| names[p] && *a <= line && line <= *b);
        let place = within.or_else(|| spots.iter().find(|(_, a, _)| *a > line || (*a == line && !own)));
        match place {
            Some((p, ..)) => got.entry(p.clone()).or_default().0.push(comment_line(raw)?),
            None => left.push(comment_line(raw)?),
        }
    }
    Ok(left)
}

/// `tomlio.from_python`: the settings written as TOML, with the comments of the old file.
fn document(old: &OldFile, cfg: &Map<String, Value>, rename: &[(String, String)]) -> Read<String> {
    let mut c = Comments::default();
    let raw = |i: usize| old.comments[&i].1.as_str();
    let own = |i: usize| {
        old.comments.get(&i).is_some_and(|(col, _)| old.lines[i - 1].chars().take(*col).all(is_py_ws))
    };
    let mut used: HashSet<usize> = HashSet::new();
    let mut last = old.line;
    for (k, line, v) in &old.entries {
        let Key::Name(k) = k else { return Err(Stop::Unsure) };
        let name = rename.iter().find(|(a, _)| a == k).map_or(k, |(_, b)| b);
        let before = std::mem::replace(&mut last, v.end);
        let mut from = *line;
        while from - 1 > old.line && own(from - 1) && !used.contains(&(from - 1)) {
            from -= 1;
        }
        used.extend(from..*line);
        let mut end = None;
        if old.comments.contains_key(&v.end) && !own(v.end) {
            end = Some(end_comment(raw(v.end)));
            used.insert(v.end);
        }
        let mut above = (from..*line).map(|i| comment_line(raw(i))).collect::<Read<Vec<_>>>()?;
        let mut prev = None;
        for i in before + 1..*line {
            if own(i) && used.insert(i) {
                if prev != Some(i - 1) {
                    c.loose.push(Vec::new());
                }
                c.loose.last_mut().unwrap().push(comment_line(raw(i))?);
                prev = Some(i);
            }
        }
        let rows: Vec<(usize, bool, &str)> = (*line..=v.end)
            .filter(|i| old.comments.contains_key(i) && !used.contains(i))
            .map(|i| (i, own(i), raw(i)))
            .collect();
        used.extend(rows.iter().map(|r| r.0));
        if let Some(value) = cfg.get(name) {
            above.extend(inner_comments(name, v, value, &rows, &mut c.inner)?);
        }
        c.keys.insert(name.clone(), (above, end));
    }
    let last_key = old.entries.iter().map(|e| e.1).max().unwrap_or(0);
    for &i in old.comments.keys() {
        if old.line < i && i <= old.end && !used.contains(&i) && own(i) && i > last_key {
            c.footer.push(comment_line(raw(i))?);
        }
    }
    if !c.footer.is_empty() {
        c.footer.insert(0, String::new());
    }
    if let Some(doc) = &old.docstring {
        c.header.extend(doc.split('\n').map(str::to_string));
    }
    let above: Vec<usize> = old.comments.keys().copied().filter(|&i| i < old.line && own(i)).collect();
    if !above.is_empty() && !c.header.is_empty() {
        c.header.push(String::new());
    }
    for i in above {
        let l = comment_line(raw(i))?;
        c.header.push(l[1..].strip_prefix(' ').unwrap_or(&l[1..]).to_string());
    }
    c.header.push("The settings Octavo reads (TOML; \"none\" means no value).".into());
    Ok(dumps(cfg, &c))
}

// ---------------------------------------------------------------- the command

/// A project whose settings are still in `octavo.config.py`.
pub struct Old {
    pub cfg: Config,
    path: PathBuf,
    file: OldFile,
    values: Map<String, Value>,
    /// keys that are no setting (today): warned about, and carried over
    unknown: Vec<String>,
}

/// The old settings file at `path` (or in that folder), when it is the one Octavo would read and it
/// holds plain values only. None: the settings are not in one.
pub fn load(path: Option<&Path>) -> Result<Option<Old>, String> {
    let path = config::resolve(path).map_err(|_| "no such settings file")?;
    if !path.is_file() || path.file_name().is_none_or(|n| n != OLD) {
        return Ok(None);
    }
    let text = read_text_universal(&path)?;
    let not_plain = |_| {
        let text = "{path} is the old settings file, and it computes its values (or imports them), which this octavo does not do: write the values out, or run `uvx --from octavo-kit==0.8.11 octavo migrate --toml` here, which turns it into octavo.toml";
        crate::refused::hint(tr_pairs(text, crate::i18n::language(), &[("path", &path.to_string_lossy())]));
        format!("{OLD} is more than plain values")
    };
    let file = read_old(&text).map_err(not_plain)?;
    let values = settings(&file.entries).map_err(not_plain)?;
    let root = path.parent().ok_or("no folder")?.to_path_buf();
    let mut known = config::renamed(&values);
    let mut unknown: Vec<String> = known.keys().filter(|k| !config::is_setting(k)).cloned().collect();
    unknown.sort();
    known.retain(|k, _| config::is_setting(k));
    let mut cfg = Config::from_values(root, known).map_err(|_| "config::load refused")?;
    cfg.source = Some(path.clone());
    Ok(Some(Old { cfg, path, file, values, unknown }))
}

impl Old {
    /// What the Python CLI says when it reads such a file.
    pub fn note(&self, lang: &str) {
        let text = "note: {path} is the old settings file; `octavo migrate --toml` turns it into octavo.toml";
        config::warn(&tr_pairs(text, lang, &[("path", &self.path.to_string_lossy())]));
        if !self.unknown.is_empty() {
            let text = "warning: unknown keys in the config (ignored): {keys}";
            config::warn(&tr_pairs(text, lang, &[("keys", &self.unknown.join(", "))]));
        }
    }

    pub fn convert(&self, dry_run: bool, lang: &str) -> Result<ExitCode, String> {
        let has = |k: &str| self.values.contains_key(k);
        let (mut rename, mut dropped) = (Vec::new(), Vec::new());
        for (a, b) in config::key_aliases().filter(|(a, _)| has(a)) {
            if has(b) {
                dropped.push(a.to_string());
            } else {
                rename.push((a.to_string(), b.to_string()));
            }
        }
        let mut cfg = Map::new();
        for (k, v) in self.values.iter().filter(|(k, _)| !dropped.contains(k)) {
            let name = rename.iter().find(|(a, _)| a == k).map_or(k, |(_, b)| b);
            cfg.insert(name.clone(), v.clone());
        }
        let doc = document(&self.file, &cfg, &rename).map_err(|_| format!("a comment of {OLD} is not read"))?;
        let back = config::values_of(&doc).map_err(|_| "the TOML written does not read back")?;

        self.note(lang);
        if !rename.is_empty() {
            let pairs: Vec<String> = rename.iter().map(|(a, b)| format!("{a} -> {b}")).collect();
            println!("  {}", tr_pairs("renamed: {pairs}", lang, &[("pairs", &pairs.join(", "))]));
        }
        if !dropped.is_empty() {
            let text = "dropped (the current name is also written): {keys}";
            println!("  {}", tr_pairs(text, lang, &[("keys", &dropped.join(", "))]));
        }
        let names = [("new", NEW), ("old", OLD)];
        if dry_run {
            println!("({}) {}", tr("dry run", lang), tr_pairs("would write {new} and remove {old}", lang, &names));
            println!("{doc}");
            return Ok(ExitCode::SUCCESS);
        }
        if back != cfg {
            let text = "the converted settings differ from {path}; nothing was changed";
            eprintln!("{}", tr_pairs(text, lang, &[("path", OLD)]));
            return Ok(ExitCode::from(1));
        }
        let new = self.cfg.root.join(NEW);
        if let Err(e) = fs::write(&new, &doc).and_then(|()| fs::remove_file(&self.path)) {
            eprintln!("{}: {e}", new.display());
            return Ok(ExitCode::from(1));
        }
        println!("{}", tr_pairs("wrote {new} (from {old}, now removed)", lang, &names));
        Ok(ExitCode::SUCCESS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn converted(text: &str) -> String {
        let old = read_old(text).unwrap();
        document(&old, &settings(&old.entries).unwrap(), &[]).unwrap()
    }

    #[test]
    fn plain_values_are_read() {
        let doc = converted("CONFIG = {'a': ('x' 'y'), 'b': (1,), 'c': -2.5, 'd': None, 'e': 'q\\u3042\\n', 'f': '''#\n'''}\n");
        assert!(doc.ends_with("a = \"xy\"\nb = [1]\nc = -2.5\nd = \"none\"\ne = \"qあ\\n\"\nf = \"#\\n\"\n"), "{doc}");
    }

    #[test]
    fn what_is_not_plain_is_refused() {
        for text in [
            "import os\nCONFIG = {}\n",
            "CONFIG = {'a': A}\n",
            "CONFIG = {'a': 1 + 1}\n",
            "CONFIG = {'a': f'{x}'}\n",
            "CONFIG = {**OTHER}\n",
            "CONFIG = {'a': 1, 'a': 2}\n",
            "CONFIG = {'a': [1 2]}\n",
            "CONFIG = {}\nCONFIG['a'] = 1\n",
            "CONFIG = dict(a=1)\n",
            "CONFIG = {'a': 1",
        ] {
            assert!(read_old(text).is_err(), "{text}");
        }
    }

    #[test]
    fn none_is_the_string_none() {
        let parsed = config::values_of("a = \"none\"\nb = [\"x\", \"None\"]\n").unwrap();
        assert_eq!(parsed["a"], Value::Null);
        assert_eq!(parsed["b"], json!(["x", null]));
        assert_eq!(value(&Value::Null), "\"none\"");
    }

    #[test]
    fn dumps_reads_back_the_same() {
        let cfg = json!({
            "lang": "ja",
            "n": 3,
            "x": 1.5,
            "on": true,
            "off": null,
            "l": ["a", "b"],
            "meta": {"title": "T", "inner": {"k": "v"}},
            "documents": {"docs": {"src": "docs/*/"}, "old": {"src": "p/*.md", "targets": ["typst"]}},
            "analysis": [{"src": "a.qmd", "deps": ["d/*"]}, {"src": "b.qmd", "manual": true}],
            "odd key": "q\"uote",
        });
        let map = cfg.as_object().unwrap();
        let text = dumps(map, &Comments::default());
        assert_eq!(config::values_of(&text).unwrap(), *map);
    }
}
