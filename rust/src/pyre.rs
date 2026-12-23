//! Regular expressions written for Python's `re` (the `Flag:` and `Count:` lines of the writing
//! packs), read as Python 3.12 reads them and turned into what `fancy_regex` means the same by.
//!
//! The pattern is parsed, not passed on: `\w`, `\s` and `\b` cover other characters in Rust, `\Z` and
//! `{,3}` are written differently, and what Python refuses (a look-behind of varying width, `\p`) must be
//! refused in Python's words. What this module is not sure to read the same is `Unsure`; the caller then
//! leaves the whole command to Python.

use std::fmt::Write as _;
use std::sync::{LazyLock, OnceLock};

use fancy_regex::{Regex as FancyRegex, RegexBuilder};
use regex::Regex;

/// Python's `\w` (`str.isalnum()` or `_`), as the inside of a class.
pub(crate) const PY_WORD: &str = r"\p{L}\p{N}_";
const PY_SPACE: &str = r"\s\x1c-\x1f";
const MAX: u64 = u32::MAX as u64;
const ENDLESS: &str = "a regular expression in a writing pack took too long";

/// Characters that Python's and Rust's `\w` disagree on (combining marks, `①`, `²`, …).
static OTHER_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\w&&[^\p{L}\p{N}_]]|[\p{N}&&[^\w]]").unwrap());

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PyReError {
    /// Not a regular expression in Python either: `str(e)` of its `re.error`.
    Invalid(String),
    Unsure(&'static str),
}

type Parsed<T> = Result<T, PyReError>;

/// A compiled pattern. `exact` is used for a text with characters the two `\w` disagree on; for every other
/// text the quick form gives the same answer.
#[derive(Debug)]
pub(crate) struct PyRe {
    quick: FancyRegex,
    exact: Option<(String, OnceLock<Option<FancyRegex>>)>,
    min: u64,
}

impl PyRe {
    pub(crate) fn new(src: &str, ignore_case: bool) -> Parsed<Self> {
        let (quick, min) = translate(src, ignore_case, false)?;
        let (exact, _) = translate(src, ignore_case, true)?;
        Ok(PyRe {
            quick: compile(&quick).ok_or(PyReError::Unsure("a regular expression this octavo cannot compile"))?,
            exact: (exact != quick).then(|| (exact, OnceLock::new())),
            min,
        })
    }

    fn for_text(&self, text: &str) -> Result<&FancyRegex, &'static str> {
        match &self.exact {
            Some((src, cell)) if !text.is_ascii() && OTHER_WORD.is_match(text) => cell
                .get_or_init(|| compile(src))
                .as_ref()
                .ok_or("a regular expression this octavo cannot compile"),
            _ => Ok(&self.quick),
        }
    }

    /// `re.search`: the byte range of the first match (it may be empty).
    pub(crate) fn search(&self, text: &str) -> Result<Option<(usize, usize)>, &'static str> {
        let found = self.for_text(text)?.find(text).map_err(|_| ENDLESS)?;
        Ok(found.map(|m| (m.start(), m.end())))
    }

    /// How many matches of `re.finditer` are not empty.
    pub(crate) fn count(&self, text: &str) -> Result<usize, &'static str> {
        if self.min == 0 {
            // Python looks for a longer match where an empty one was; the regex crate goes on
            return Err("a Count pattern that can match nothing");
        }
        let mut n = 0;
        for m in self.for_text(text)?.find_iter(text) {
            m.map_err(|_| ENDLESS)?;
            n += 1;
        }
        Ok(n)
    }
}

fn compile(src: &str) -> Option<FancyRegex> {
    RegexBuilder::new(src).delegate_size_limit(100 << 20).build().ok()
}

/// One token as Python's tokenizer gives it: a character, or a backslash with the next one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Tok(char, Option<char>);

impl Tok {
    fn len(self) -> usize {
        1 + usize::from(self.1.is_some())
    }

    fn text(self) -> String {
        std::iter::once(self.0).chain(self.1).collect()
    }
}

struct Source {
    chars: Vec<char>,
    index: usize,
    next: Option<Tok>,
}

impl Source {
    fn new(src: &str) -> Parsed<Self> {
        let mut s = Source { chars: src.chars().collect(), index: 0, next: None };
        s.advance()?;
        Ok(s)
    }

    fn advance(&mut self) -> Parsed<()> {
        self.next = match self.chars.get(self.index) {
            None => None,
            Some('\\') => {
                let Some(&c) = self.chars.get(self.index + 1) else {
                    return Err(invalid("bad escape (end of pattern)", self.chars.len() - 1));
                };
                self.index += 2;
                Some(Tok('\\', Some(c)))
            }
            Some(&c) => {
                self.index += 1;
                Some(Tok(c, None))
            }
        };
        Ok(())
    }

    fn tell(&self) -> usize {
        self.index - self.next.map_or(0, Tok::len)
    }

    fn seek(&mut self, index: usize) -> Parsed<()> {
        self.index = index;
        self.advance()
    }

    fn get(&mut self) -> Parsed<Option<Tok>> {
        let this = self.next;
        self.advance()?;
        Ok(this)
    }

    fn take(&mut self, c: char) -> Parsed<bool> {
        if self.next == Some(Tok(c, None)) {
            self.advance()?;
            return Ok(true);
        }
        Ok(false)
    }

    fn while_in(&mut self, n: usize, ok: fn(char) -> bool) -> Parsed<String> {
        let mut out = String::new();
        while out.len() < n {
            match self.next {
                Some(Tok(c, None)) if ok(c) => out.push(c),
                _ => break,
            }
            self.advance()?;
        }
        Ok(out)
    }

    fn error(&self, msg: impl AsRef<str>, back: usize) -> PyReError {
        invalid(msg.as_ref(), self.tell() - back)
    }

    /// The name of a group up to `end`. Python's words about a bad name quote it with `repr`: left to it.
    fn name(&mut self, end: char) -> Parsed<String> {
        let mut out = String::new();
        loop {
            match self.get()? {
                Some(Tok(c, None)) if c == end => break,
                Some(Tok(c, None)) if c == '_' || c.is_ascii_alphanumeric() => out.push(c),
                _ => return Err(PyReError::Unsure("a group name this octavo does not read")),
            }
        }
        if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(PyReError::Unsure("a group name this octavo does not read"));
        }
        Ok(out)
    }
}

fn invalid(msg: &str, at: usize) -> PyReError {
    PyReError::Invalid(format!("{msg} at position {at}"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    At,
    Repeat,
    Other,
}

/// One piece of a pattern in Rust's writing, with the widths it can match.
struct Item {
    kind: Kind,
    text: String,
    min: u64,
    max: u64,
}

impl Item {
    fn one(text: String) -> Self {
        Item { kind: Kind::Other, text, min: 1, max: 1 }
    }

    fn at(text: &str) -> Self {
        Item { kind: Kind::At, text: text.to_string(), min: 0, max: 0 }
    }
}

struct Seq {
    text: String,
    min: u64,
    max: u64,
}

struct Parser {
    src: Source,
    exact: bool,
    ignore_case: bool,
    /// Letters of the global flags at the start.
    flags: String,
    /// The width of every group opened so far; `None` while it is open.
    groups: Vec<Option<(u64, u64)>>,
    names: Vec<(String, usize)>,
    /// Python says this only when it compiles, after the whole pattern was read.
    varying_look_behind: bool,
    look_behind: usize,
}

fn translate(src: &str, ignore_case: bool, exact: bool) -> Parsed<(String, u64)> {
    let mut p = Parser {
        src: Source::new(src)?,
        exact,
        ignore_case,
        flags: String::new(),
        groups: Vec::new(),
        names: Vec::new(),
        varying_look_behind: false,
        look_behind: 0,
    };
    let body = p.alternatives(true)?;
    if p.src.next.is_some() {
        return Err(p.src.error("unbalanced parenthesis", 0));
    }
    if p.varying_look_behind {
        return Err(PyReError::Invalid("look-behind requires fixed-width pattern".to_string()));
    }
    if ignore_case && !p.flags.contains('i') {
        p.flags.push('i');
    }
    let head = if p.flags.is_empty() { String::new() } else { format!("(?{})", p.flags) };
    Ok((format!("{head}(?:{})", body.text), body.min))
}

/// A character standing for itself, in or out of a class.
fn literal(c: char) -> String {
    if c.is_ascii_alphanumeric() || (!c.is_ascii() && !c.is_whitespace()) {
        c.to_string()
    } else {
        format!("\\x{{{:X}}}", c as u32)
    }
}

/// `\n`, `\t` and the like.
fn control(c: char) -> Option<char> {
    Some(match c {
        'a' => '\x07',
        'f' => '\x0c',
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'v' => '\x0b',
        '\\' => '\\',
        _ => return None,
    })
}

fn is_octal(c: char) -> bool {
    ('0'..='7').contains(&c)
}

fn is_hex(c: char) -> bool {
    c.is_ascii_hexdigit()
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit()
}

impl Parser {
    fn alternatives(&mut self, top: bool) -> Parsed<Seq> {
        let mut parts: Vec<Seq> = Vec::new();
        loop {
            let part = self.sequence(top && parts.is_empty())?;
            parts.push(part);
            if !self.src.take('|')? {
                break;
            }
        }
        Ok(Seq {
            min: parts.iter().map(|p| p.min).min().unwrap_or(0),
            max: parts.iter().map(|p| p.max).max().unwrap_or(0),
            text: parts.into_iter().map(|p| p.text).collect::<Vec<_>>().join("|"),
        })
    }

    fn sequence(&mut self, first: bool) -> Parsed<Seq> {
        let mut items: Vec<Item> = Vec::new();
        while let Some(this) = self.src.next {
            if this == Tok('|', None) || this == Tok(')', None) {
                break;
            }
            self.src.advance()?;
            match this {
                Tok('\\', Some(c)) => {
                    let item = self.escape(c)?;
                    items.push(item);
                }
                Tok('[', _) => {
                    let text = self.class()?;
                    items.push(Item::one(text));
                }
                Tok('?' | '*' | '+' | '{', _) => self.repeat(this.0, &mut items)?,
                Tok('.', _) => items.push(Item::one(".".to_string())),
                Tok('^', _) => items.push(Item::at("^")),
                Tok('$', _) => items.push(Item::at("$")),
                Tok('(', _) => {
                    if let Some(item) = self.group(first && items.is_empty())? {
                        items.push(item);
                    }
                }
                Tok(c, _) => items.push(Item::one(literal(c))),
            }
        }
        Ok(Seq {
            min: items.iter().fold(0u64, |n, i| n.saturating_add(i.min)).min(MAX),
            max: items.iter().fold(0u64, |n, i| n.saturating_add(i.max)).min(MAX),
            text: items.into_iter().map(|i| i.text).collect(),
        })
    }

    fn repeat(&mut self, op: char, items: &mut Vec<Item>) -> Parsed<()> {
        let here = self.src.tell();
        let (lo, hi) = match op {
            '?' => (0, Some(1)),
            '*' => (0, None),
            '+' => (1, None),
            _ => {
                if self.src.next == Some(Tok('}', None)) {
                    items.push(Item::one(literal('{')));
                    return Ok(());
                }
                let lo = self.src.while_in(usize::MAX, is_digit)?;
                let hi = if self.src.take(',')? { self.src.while_in(usize::MAX, is_digit)? } else { lo.clone() };
                if !self.src.take('}')? {
                    items.push(Item::one(literal('{')));
                    return self.src.seek(here);
                }
                let number = |s: &str| -> Parsed<Option<u64>> {
                    if s.is_empty() {
                        return Ok(None);
                    }
                    s.parse::<u64>()
                        .ok()
                        .filter(|&n| n < MAX)
                        .map(Some)
                        .ok_or(PyReError::Unsure("a repetition number that is too large"))
                };
                let (lo, hi) = (number(&lo)?.unwrap_or(0), number(&hi)?);
                if hi.is_some_and(|h| h < lo) {
                    return Err(self.src.error("min repeat greater than max repeat", self.src.tell() - here));
                }
                (lo, hi)
            }
        };
        let back = self.src.tell() - here + 1;
        let item = match items.pop() {
            None => return Err(self.src.error("nothing to repeat", back)),
            Some(i) if i.kind == Kind::At => return Err(self.src.error("nothing to repeat", back)),
            Some(i) if i.kind == Kind::Repeat => return Err(self.src.error("multiple repeat", back)),
            // an empty round ends the repeat in Python, not always in Rust
            Some(i) if i.min == 0 && hi != Some(1) => {
                return Err(PyReError::Unsure("a repeat of what can match nothing"));
            }
            Some(i) => i,
        };
        let times = match (lo, hi) {
            (0, Some(1)) => "?".to_string(),
            (0, None) => "*".to_string(),
            (1, None) => "+".to_string(),
            (n, None) => format!("{{{n},}}"),
            (n, Some(m)) => format!("{{{n},{m}}}"),
        };
        let body = format!("(?:{}){times}", item.text);
        let text = if self.src.take('?')? {
            body + "?"
        } else if self.src.take('+')? {
            format!("(?>{body})")
        } else {
            body
        };
        items.push(Item {
            kind: Kind::Repeat,
            text,
            min: item.min.saturating_mul(lo).min(MAX),
            max: item.max.saturating_mul(hi.unwrap_or(MAX)).min(MAX),
        });
        Ok(())
    }

    fn word(&self) -> String {
        if self.exact { PY_WORD.to_string() } else { r"\w".to_string() }
    }

    /// `\d`, `\S` … as the inside of a class.
    fn category(&self, c: char) -> Option<String> {
        Some(match c {
            'd' => r"\d".to_string(),
            'D' => r"\D".to_string(),
            's' => PY_SPACE.to_string(),
            'S' => format!("[^{PY_SPACE}]"),
            'w' => self.word(),
            'W' => format!("[^{}]", self.word()),
            _ => return None,
        })
    }

    /// `\x41`, `あ`, `\U0001F600`: the character, or `None` when `c` begins none of these.
    fn coded(&mut self, c: char) -> Parsed<Option<char>> {
        let n = match c {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            'N' => return Err(PyReError::Unsure("a character given by its name")),
            _ => return Ok(None),
        };
        let digits = self.src.while_in(n, is_hex)?;
        let whole = format!("\\{c}{digits}");
        if digits.len() != n {
            return Err(self.src.error(format!("incomplete escape {whole}"), whole.len()));
        }
        let code = u32::from_str_radix(&digits, 16).unwrap_or(u32::MAX);
        if code > 0x10_FFFF {
            return Err(self.src.error(format!("bad escape {whole}"), whole.len()));
        }
        char::from_u32(code).map(Some).ok_or(PyReError::Unsure("half of a character"))
    }

    fn octal(&self, digits: &str) -> Parsed<char> {
        let code = u32::from_str_radix(digits, 8).unwrap_or(u32::MAX);
        if code > 0o377 {
            return Err(self.src.error(
                format!("octal escape value \\{digits} outside of range 0-0o377"),
                digits.len() + 1,
            ));
        }
        char::from_u32(code).ok_or(PyReError::Unsure("half of a character"))
    }

    fn escape(&mut self, c: char) -> Parsed<Item> {
        if let Some(inside) = self.category(c) {
            return Ok(Item::one(format!("[{inside}]")));
        }
        match c {
            'A' => return Ok(Item::at(r"\A")),
            'Z' => return Ok(Item::at(r"\z")),
            'b' | 'B' if !self.exact => return Ok(Item::at(if c == 'b' { r"\b" } else { r"\B" })),
            'b' => {
                let w = self.word();
                return Ok(Item::at(&format!("(?:(?<=[{w}])(?![{w}])|(?<![{w}])(?=[{w}]))")));
            }
            'B' => {
                let w = self.word();
                return Ok(Item::at(&format!("(?:(?<=[{w}])(?=[{w}])|(?<![{w}])(?![{w}]))")));
            }
            _ => {}
        }
        if let Some(c) = control(c) {
            return Ok(Item::one(literal(c)));
        }
        if let Some(c) = self.coded(c)? {
            return Ok(Item::one(literal(c)));
        }
        if c == '0' {
            let more = self.src.while_in(2, is_octal)?;
            return Ok(Item::one(literal(self.octal(&format!("0{more}"))?)));
        }
        if c.is_ascii_digit() {
            let mut digits = c.to_string();
            if let Some(Tok(d, None)) = self.src.next
                && d.is_ascii_digit()
            {
                self.src.advance()?;
                digits.push(d);
                if is_octal(c)
                    && is_octal(d)
                    && let Some(Tok(e, None)) = self.src.next
                    && is_octal(e)
                {
                    self.src.advance()?;
                    digits.push(e);
                    return Ok(Item::one(literal(self.octal(&digits)?)));
                }
            }
            let n: usize = digits.parse().unwrap_or(usize::MAX);
            if n > self.groups.len() {
                return Err(self.src.error(format!("invalid group reference {n}"), digits.len()));
            }
            return self.back_reference(n, digits.len() + 1);
        }
        if c.is_ascii_alphabetic() {
            return Err(self.src.error(format!("bad escape \\{c}"), 2));
        }
        Ok(Item::one(literal(c)))
    }

    fn back_reference(&mut self, n: usize, back: usize) -> Parsed<Item> {
        let Some((min, max)) = self.groups[n - 1] else {
            return Err(self.src.error("cannot refer to an open group", back));
        };
        if self.look_behind > 0 || self.ignore_case || self.flags.contains('i') {
            return Err(PyReError::Unsure("a back reference in a look-behind or without case"));
        }
        Ok(Item { kind: Kind::Other, text: format!("(?:\\{n})"), min, max })
    }

    /// One member of a class: a character, or a category (the inside of a class).
    fn member(&mut self, t: Tok) -> Parsed<Result<char, String>> {
        let Tok('\\', Some(c)) = t else {
            return Ok(Ok(t.0));
        };
        if c == 'b' {
            return Ok(Ok('\x08'));
        }
        if let Some(c) = control(c) {
            return Ok(Ok(c));
        }
        if let Some(inside) = self.category(c) {
            return Ok(Err(inside));
        }
        if let Some(c) = self.coded(c)? {
            return Ok(Ok(c));
        }
        if is_octal(c) {
            let more = self.src.while_in(2, is_octal)?;
            return Ok(Ok(self.octal(&format!("{c}{more}"))?));
        }
        if c.is_ascii_alphanumeric() {
            return Err(self.src.error(format!("bad escape \\{c}"), 2));
        }
        Ok(Ok(c))
    }

    fn class(&mut self) -> Parsed<String> {
        // Python warns on standard error of a set that a later version may read otherwise
        const WARNS: PyReError = PyReError::Unsure("a set Python warns of");
        let here = self.src.tell() - 1;
        if self.src.next == Some(Tok('[', None)) {
            return Err(WARNS);
        }
        let mut out = String::from(if self.src.take('^')? { "[^" } else { "[" });
        let mut any = false;
        loop {
            let Some(this) = self.src.get()? else {
                return Err(self.src.error("unterminated character set", self.src.tell() - here));
            };
            if this == Tok(']', None) && any {
                break;
            }
            if any && this.1.is_none() && "-&~|".contains(this.0) && self.src.next == Some(this) {
                return Err(WARNS);
            }
            let from = self.member(this)?;
            any = true;
            let put = |out: &mut String, m: &Result<char, String>| match m {
                Ok(c) => out.push_str(&literal(*c)),
                Err(inside) => out.push_str(inside),
            };
            if !self.src.take('-')? {
                put(&mut out, &from);
                continue;
            }
            let Some(that) = self.src.get()? else {
                return Err(self.src.error("unterminated character set", self.src.tell() - here));
            };
            if that == Tok(']', None) {
                put(&mut out, &from);
                out.push_str(&literal('-'));
                break;
            }
            let to = self.member(that)?;
            if that == Tok('-', None) {
                return Err(WARNS);
            }
            match (from, to) {
                (Ok(a), Ok(b)) if a <= b => {
                    let _ = write!(out, "{}-{}", literal(a), literal(b));
                }
                _ => {
                    return Err(self.src.error(
                        format!("bad character range {}-{}", this.text(), that.text()),
                        this.len() + 1 + that.len(),
                    ));
                }
            }
        }
        out.push(']');
        Ok(out)
    }

    fn close(&mut self, start: usize) -> Parsed<()> {
        if self.src.take(')')? {
            return Ok(());
        }
        Err(self.src.error("missing ), unterminated subpattern", self.src.tell() - start))
    }

    /// What follows `(`; `None` for what leaves nothing in the pattern (a comment, global flags).
    fn group(&mut self, first: bool) -> Parsed<Option<Item>> {
        let start = self.src.tell() - 1;
        let mut open = "(".to_string();
        let mut captures = true;
        let mut name = None;
        if self.src.take('?')? {
            let Some(t) = self.src.get()? else {
                return Err(self.src.error("unexpected end of pattern", 0));
            };
            match t {
                Tok('P', _) => {
                    if self.src.take('<')? {
                        name = Some(self.src.name('>')?);
                    } else if self.src.take('=')? {
                        let wanted = self.src.name(')')?;
                        let Some(&(_, n)) = self.names.iter().find(|(x, _)| *x == wanted) else {
                            return Err(self
                                .src
                                .error(format!("unknown group name '{wanted}'"), wanted.len() + 1));
                        };
                        return self.back_reference(n, wanted.len() + 1).map(Some);
                    } else {
                        let Some(c) = self.src.get()? else {
                            return Err(self.src.error("unexpected end of pattern", 0));
                        };
                        return Err(self.src.error(format!("unknown extension ?P{}", c.text()), c.len() + 2));
                    }
                }
                Tok(':', _) => {
                    captures = false;
                    open = "(?:".to_string();
                }
                Tok('>', _) => {
                    captures = false;
                    open = "(?>".to_string();
                }
                Tok('#', _) => loop {
                    if self.src.next.is_none() {
                        return Err(self.src.error("missing ), unterminated comment", self.src.tell() - start));
                    }
                    if self.src.get()? == Some(Tok(')', None)) {
                        return Ok(None);
                    }
                },
                Tok('=' | '!' | '<', _) => {
                    let mut sign = t;
                    let behind = t.0 == '<';
                    if behind {
                        let Some(c) = self.src.get()? else {
                            return Err(self.src.error("unexpected end of pattern", 0));
                        };
                        if !matches!(c, Tok('=' | '!', None)) {
                            return Err(self.src.error(format!("unknown extension ?<{}", c.text()), c.len() + 2));
                        }
                        sign = c;
                    }
                    self.look_behind += usize::from(behind);
                    let body = self.alternatives(false)?;
                    self.look_behind -= usize::from(behind);
                    self.close(start)?;
                    if behind && body.min != body.max {
                        self.varying_look_behind = true;
                    }
                    let text = format!("(?{}{}{})", if behind { "<" } else { "" }, sign.0, body.text);
                    return Ok(Some(Item { kind: Kind::Other, text, min: 0, max: 0 }));
                }
                Tok('(', _) => return Err(PyReError::Unsure("a conditional group")),
                Tok(c, None) if "aiLmsux-".contains(c) => match self.group_flags(c)? {
                    None => {
                        if !first {
                            return Err(self.src.error(
                                "global flags not at the start of the expression",
                                self.src.tell() - start,
                            ));
                        }
                        return Ok(None);
                    }
                    Some(flags) => {
                        captures = false;
                        open = format!("(?{flags}:");
                    }
                },
                _ => return Err(self.src.error(format!("unknown extension ?{}", t.text()), t.len() + 1)),
            }
        }
        let number = self.groups.len();
        if captures {
            self.groups.push(None);
            if let Some(name) = name {
                if self.names.iter().any(|(x, _)| *x == name) {
                    return Err(PyReError::Unsure("a group name used twice"));
                }
                self.names.push((name, number + 1));
            }
        }
        let body = self.alternatives(false)?;
        self.close(start)?;
        if captures {
            self.groups[number] = Some((body.min, body.max));
        }
        Ok(Some(Item {
            kind: Kind::Other,
            text: format!("{open}{})", body.text),
            min: body.min,
            max: body.max,
        }))
    }

    /// `(?i)` (`None`: added to the global flags) or `(?i:`, `(?-i:` (the letters). `x` and `a` change how the
    /// rest is read: not here.
    fn group_flags(&mut self, first: char) -> Parsed<Option<String>> {
        const ODD: PyReError = PyReError::Unsure("inline flags this octavo does not read");
        let mut on = String::new();
        let mut off = String::new();
        let mut c = first;
        let mut negative = false;
        if c == '-' {
            negative = true;
            c = match self.src.get()? {
                Some(Tok(c, None)) => c,
                _ => return Err(ODD),
            };
        }
        loop {
            match c {
                'i' | 'm' | 's' => if negative { &mut off } else { &mut on }.push(c),
                'u' if !negative => {}
                _ => return Err(ODD),
            }
            c = match self.src.get()? {
                Some(Tok(c, None)) => c,
                _ => return Err(ODD),
            };
            match c {
                ')' if !negative => {
                    let fresh: Vec<char> = on.chars().filter(|&c| !self.flags.contains(c)).collect();
                    for c in fresh {
                        if !self.flags.contains(c) {
                            self.flags.push(c);
                        }
                    }
                    return Ok(None);
                }
                ':' => break,
                '-' if !negative => {
                    negative = true;
                    c = match self.src.get()? {
                        Some(Tok(c, None)) => c,
                        _ => return Err(ODD),
                    };
                }
                _ => {}
            }
        }
        if on.chars().any(|c| off.contains(c)) {
            return Err(ODD);
        }
        let mut letters: String = on;
        if !off.is_empty() {
            letters.push('-');
            letters.push_str(&off);
        }
        Ok(Some(letters))
    }
}

/// Python's `re.escape`.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\x0b\x0c".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(src: &str, text: &str) -> Option<String> {
        PyRe::new(src, false).unwrap().search(text).unwrap().map(|(a, b)| text[a..b].to_string())
    }

    #[test]
    fn a_word_is_what_python_calls_a_word() {
        assert_eq!(at(r"\w+", "① 仮説").as_deref(), Some("①"));
        assert_eq!(at(r"\bis\b", "①is is").as_deref(), Some("is"));
        assert_eq!(PyRe::new(r"\bis\b", false).unwrap().search("①is is").unwrap(), Some((6, 8)));
        assert_eq!(at(r"[^\W\d]+", "12²ab").as_deref(), Some("²ab"));
    }

    #[test]
    fn what_python_refuses_is_refused_in_its_words() {
        let why = |s: &str| match PyRe::new(s, false) {
            Err(PyReError::Invalid(w)) => w,
            other => panic!("{s}: {other:?}"),
        };
        assert_eq!(why("(a"), "missing ), unterminated subpattern at position 0");
        assert_eq!(why("a[b"), "unterminated character set at position 1");
        assert_eq!(why("*a"), "nothing to repeat at position 0");
        assert_eq!(why("a**"), "multiple repeat at position 2");
        assert_eq!(why("a)"), "unbalanced parenthesis at position 1");
        assert_eq!(why(r"\p{L}"), r"bad escape \p at position 0");
        assert_eq!(why("(?<=a|bc)d"), "look-behind requires fixed-width pattern");
        assert_eq!(why("a(?i)b"), "global flags not at the start of the expression at position 1");
        assert_eq!(why("a\\"), "bad escape (end of pattern) at position 1");
    }

    #[test]
    fn what_is_written_differently_means_the_same() {
        assert_eq!(at(r"(?i)MAY\Z", "it may").as_deref(), Some("may"));
        assert_eq!(at("a{,2}b", "aaab").as_deref(), Some("aab"));
        assert_eq!(at("x{a}", "x{a}").as_deref(), Some("x{a}"));
        assert_eq!(at(r"(?P<w>\w)(?P=w)", "abccd").as_deref(), Some("cc"));
        assert_eq!(at("(?<!not )(?:very|really) ", "not very, really good").as_deref(), Some("really "));
        assert_eq!(PyRe::new(r"\b\w+ly\b", false).unwrap().count("really very nearly").unwrap(), 2);
        assert!(PyRe::new("a*", false).unwrap().count("aa").is_err());
    }

    /// What Python answered (`tools/rust-compare/gen_pyre.py`). A pattern left to Python is no failure, but
    /// they must be few.
    #[test]
    fn recorded_cases_are_answered_as_python_did() {
        let Ok(path) = std::env::var("OCTAVO_PYRE_CASES") else {
            return;
        };
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let (mut wrong, mut left) = (Vec::new(), std::collections::BTreeMap::<String, usize>::new());
        for c in &cases {
            let src = c["pattern"].as_str().unwrap();
            let error = c["error"].as_str();
            match PyRe::new(src, c["ignore_case"] == true) {
                Err(PyReError::Unsure(why)) => {
                    let kind = if error.is_some() { "invalid" } else { "valid" };
                    *left.entry(format!("{kind}: {why}")).or_default() += 1;
                }
                Err(PyReError::Invalid(why)) if Some(why.as_str()) == error => {}
                Err(PyReError::Invalid(why)) => wrong.push(format!("{src:?}: {error:?}, not {why:?}")),
                Ok(_) if error.is_some() => wrong.push(format!("{src:?}: {error:?}, but it compiles")),
                Ok(re) => {
                    for t in c["texts"].as_array().unwrap() {
                        let text = t[0].as_str().unwrap();
                        let at = |b: usize| text[..b].chars().count();
                        let found = re.search(text).unwrap().map(|(a, b)| vec![at(a), at(b)]);
                        if serde_json::json!(found) != t[1] {
                            wrong.push(format!("{src:?} in {text:?}: {}, not {found:?}", t[1]));
                        }
                        if let Ok(n) = re.count(text)
                            && serde_json::json!(n) != t[2]
                        {
                            wrong.push(format!("{src:?} in {text:?}: {} matches, not {n}", t[2]));
                        }
                    }
                }
            }
        }
        eprintln!("{} cases; left to Python: {left:#?}", cases.len());
        assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong[..wrong.len().min(40)].join("\n"));
    }
}
