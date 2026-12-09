//! Field text (the LaTeX-ish subset BibLaTeX files use) to pandoc-shaped inlines, and the
//! title-case to sentence-case change pandoc makes to English titles.

use serde_json::{Value, json};

use super::Refused;
use super::accents;

#[derive(Debug, Clone, PartialEq)]
pub enum Inl {
    Str(String),
    Space,
    /// a paragraph break (blank line); never leaves the parser
    Break,
    Span {
        nocase: bool,
        kids: Vec<Inl>,
    },
    Quoted {
        double: bool,
        kids: Vec<Inl>,
    },
    Emph(Vec<Inl>),
    Strong(Vec<Inl>),
}

fn refuse<T>(why: &str) -> Result<T, Refused> {
    Err(Refused::new(why))
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    Eof,
    Brace,
    DoubleLatex,
    SingleLatex,
    DoubleU,
    SingleU,
}

struct P {
    c: Vec<char>,
    i: usize,
}

fn push_char(out: &mut Vec<Inl>, ch: char) {
    if let Some(Inl::Str(s)) = out.last_mut() {
        s.push(ch);
    } else {
        out.push(Inl::Str(ch.to_string()));
    }
}

fn push_space(out: &mut Vec<Inl>) {
    if !matches!(out.last(), Some(Inl::Space)) {
        out.push(Inl::Space);
    }
}

impl P {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn at(&self, k: usize) -> Option<char> {
        self.c.get(self.i + k).copied()
    }
    /// Spaces (not line ends) after a control word are skipped.
    fn skip_ws(&mut self) -> Result<(), Refused> {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.i += 1;
        }
        Ok(())
    }

    /// Is the closing character at `self.i` really a closer for the given quote kind?
    fn closes(&self, end: End) -> bool {
        match end {
            End::DoubleLatex => self.peek() == Some('\'') && self.at(1) == Some('\''),
            End::SingleLatex => {
                self.peek() == Some('\'') && !self.at(1).is_some_and(char::is_alphanumeric)
            }
            End::DoubleU => self.peek() == Some('”'),
            End::SingleU => {
                self.peek() == Some('’') && !self.at(1).is_some_and(char::is_alphanumeric)
            }
            _ => false,
        }
    }

    fn group_arg(&mut self) -> Result<Vec<Inl>, Refused> {
        self.skip_ws()?;
        if self.peek() != Some('{') {
            return refuse("text: command without braces");
        }
        self.i += 1;
        self.seq(End::Brace)
    }

    fn command(&mut self, out: &mut Vec<Inl>) -> Result<(), Refused> {
        // self.i is just after the backslash
        let Some(ch) = self.peek() else {
            return refuse("text: trailing backslash");
        };
        if "&%$#_".contains(ch) {
            self.i += 1;
            push_char(out, ch);
            return Ok(());
        }
        if "`'^\"~=.".contains(ch) {
            self.i += 1;
            return self.accent(ch, out);
        }
        if !ch.is_ascii_alphabetic() {
            return refuse("text: unknown escape");
        }
        let mut name = String::new();
        while let Some(l) = self.peek().filter(char::is_ascii_alphabetic) {
            name.push(l);
            self.i += 1;
        }
        let lit = match name.as_str() {
            "textless" => Some('<'),
            "textgreater" => Some('>'),
            "ae" => Some('æ'),
            "AE" => Some('Æ'),
            "oe" => Some('œ'),
            "OE" => Some('Œ'),
            "o" => Some('ø'),
            "O" => Some('Ø'),
            "l" => Some('ł'),
            "L" => Some('Ł'),
            "ss" => Some('ß'),
            "aa" => Some('å'),
            "AA" => Some('Å'),
            _ => None,
        };
        if let Some(l) = lit {
            self.skip_ws()?;
            push_char(out, l);
            return Ok(());
        }
        match name.as_str() {
            "u" | "v" | "c" | "H" | "k" | "r" => self.accent(name.chars().next().unwrap(), out),
            "emph" | "textit" => {
                let k = self.group_arg()?;
                out.push(Inl::Emph(k));
                Ok(())
            }
            "textbf" => {
                let k = self.group_arg()?;
                out.push(Inl::Strong(k));
                Ok(())
            }
            _ => refuse("text: unknown command"),
        }
    }

    fn accent(&mut self, cmd: char, out: &mut Vec<Inl>) -> Result<(), Refused> {
        if cmd.is_ascii_alphabetic() {
            self.skip_ws()?;
        }
        let base = if self.peek() == Some('{') {
            if self.at(2) != Some('}') {
                return refuse("text: accent argument");
            }
            let b = self.at(1).unwrap();
            self.i += 3;
            b
        } else {
            let Some(b) = self.peek() else {
                return refuse("text: accent without letter");
            };
            self.i += 1;
            b
        };
        match accents::compose(cmd, base) {
            Some(c) => {
                push_char(out, c);
                Ok(())
            }
            None => refuse("text: accent not in table"),
        }
    }

    fn seq(&mut self, end: End) -> Result<Vec<Inl>, Refused> {
        let mut v = self.seq_raw(end)?;
        if end != End::Eof && v.iter().any(|x| matches!(x, Inl::Break)) {
            return refuse("text: paragraph break inside a group or quotation");
        }
        v.retain(|x| !matches!(x, Inl::Break));
        Ok(v)
    }

    fn seq_raw(&mut self, end: End) -> Result<Vec<Inl>, Refused> {
        let mut out: Vec<Inl> = Vec::new();
        loop {
            let Some(ch) = self.peek() else {
                return if end == End::Eof {
                    Ok(out)
                } else {
                    refuse("text: unclosed group or quote")
                };
            };
            if end != End::Eof && end != End::Brace && self.closes(end) {
                self.i += if end == End::DoubleLatex { 2 } else { 1 };
                return Ok(out);
            }
            match ch {
                '}' => {
                    if end == End::Brace {
                        self.i += 1;
                        return Ok(out);
                    }
                    return refuse("text: stray closing brace");
                }
                '{' => {
                    self.i += 1;
                    let kids = self.seq(End::Brace)?;
                    match kids.as_slice() {
                        [] => {}
                        [Inl::Span { .. }] => out.extend(kids),
                        _ => out.push(Inl::Span {
                            nocase: false,
                            kids,
                        }),
                    }
                }
                '\\' => {
                    self.i += 1;
                    self.command(&mut out)?;
                }
                '$' | '%' | '#' => return refuse("text: math or comment character"),
                ' ' | '\t' | '\n' | '\r' => {
                    // a blank line is a paragraph break: it leaves neither space nor join
                    let mut newlines = 0;
                    while let Some(w @ (' ' | '\t' | '\n' | '\r')) = self.peek() {
                        if w == '\n' {
                            newlines += 1;
                        }
                        self.i += 1;
                    }
                    if newlines >= 2 {
                        if !matches!(out.last(), Some(Inl::Break)) {
                            out.push(Inl::Break);
                        }
                    } else {
                        push_space(&mut out);
                    }
                }
                c if c.is_control() => return refuse("text: control character"),
                '~' => {
                    self.i += 1;
                    push_char(&mut out, '\u{a0}');
                }
                '-' => {
                    let mut n = 0;
                    while self.peek() == Some('-') {
                        n += 1;
                        self.i += 1;
                    }
                    match n {
                        1 => push_char(&mut out, '-'),
                        2 => push_char(&mut out, '–'),
                        3 => push_char(&mut out, '—'),
                        _ => return refuse("text: many hyphens"),
                    }
                }
                '`' => {
                    if self.at(1) == Some('`') {
                        self.i += 2;
                        let kids = self.seq(End::DoubleLatex)?;
                        out.push(Inl::Quoted { double: true, kids });
                    } else {
                        self.i += 1;
                        let kids = self.seq(End::SingleLatex)?;
                        out.push(Inl::Quoted {
                            double: false,
                            kids,
                        });
                    }
                }
                '\'' => {
                    if self.at(1) == Some('\'') {
                        return refuse("text: stray closing quote");
                    }
                    self.i += 1;
                    push_char(&mut out, '’');
                }
                '“' => {
                    self.i += 1;
                    let kids = self.seq(End::DoubleU)?;
                    out.push(Inl::Quoted { double: true, kids });
                }
                '”' => return refuse("text: stray closing quote"),
                '‘' => {
                    // opens only if a closer follows; else plain
                    if self.has_single_closer() {
                        self.i += 1;
                        let kids = self.seq(End::SingleU)?;
                        out.push(Inl::Quoted {
                            double: false,
                            kids,
                        });
                    } else {
                        self.i += 1;
                        push_char(&mut out, '‘');
                    }
                }
                _ => {
                    self.i += 1;
                    push_char(&mut out, ch);
                }
            }
        }
    }

    fn has_single_closer(&self) -> bool {
        let mut j = self.i + 1;
        while j < self.c.len() {
            if self.c[j] == '’' && !self.c.get(j + 1).is_some_and(|c| c.is_alphanumeric()) {
                return true;
            }
            if self.c[j] == '‘' {
                return false;
            }
            j += 1;
        }
        false
    }
}

/// Haskell's `isSpace`: what pandoc trims from the ends of a field.
fn hs_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t'
            | '\n'
            | '\r'
            | '\x0b'
            | '\x0c'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    ) || ('\u{2000}'..='\u{200a}').contains(&c)
}

fn trim(v: &mut Vec<Inl>) {
    while matches!(v.first(), Some(Inl::Space)) {
        v.remove(0);
    }
    while matches!(v.last(), Some(Inl::Space)) {
        v.pop();
    }
}

/// Parse raw field text. Refuses what it does not know.
pub fn parse(raw: &str) -> Result<Vec<Inl>, Refused> {
    Ok(parse_ex(raw)?.0)
}

/// Like `parse`; the flag says the text had a paragraph break (a blank line).
pub fn parse_ex(raw: &str) -> Result<(Vec<Inl>, bool), Refused> {
    if raw.trim_matches(hs_space) != raw.trim_matches([' ', '\t', '\n', '\r']) {
        return refuse("text: unusual space at an end of a field");
    }
    let mut p = P {
        c: raw.chars().collect(),
        i: 0,
    };
    let mut v = p.seq_raw(End::Eof)?;
    while matches!(v.first(), Some(Inl::Space)) || matches!(v.first(), Some(Inl::Break)) {
        v.remove(0);
    }
    while matches!(v.last(), Some(Inl::Space)) || matches!(v.last(), Some(Inl::Break)) {
        v.pop();
    }
    let multi = v.iter().any(|x| matches!(x, Inl::Break));
    v.retain(|x| !matches!(x, Inl::Break));
    if v.is_empty() {
        return refuse("text: empty field");
    }
    if multi {
        v = with_copies(&v)?;
    }
    Ok((v, multi))
}

/// In text with a paragraph break, pandoc follows every brace group with a copy of its content.
fn with_copies(v: &[Inl]) -> Result<Vec<Inl>, Refused> {
    let mut out = Vec::new();
    for x in v {
        match x {
            Inl::Span { kids, .. } | Inl::Quoted { kids, .. } => {
                out.push(x.clone());
                out.extend(with_copies(kids)?);
            }
            Inl::Str(_) | Inl::Space => out.push(x.clone()),
            _ => return refuse("text: markup in text with a paragraph break"),
        }
    }
    Ok(out)
}

/// Plain text of inlines (spaces as one space), for names and the like.
pub fn plain(v: &[Inl]) -> Result<String, Refused> {
    let mut s = String::new();
    for x in v {
        match x {
            Inl::Str(t) => s.push_str(t),
            Inl::Space => s.push(' '),
            Inl::Break => return refuse("text: paragraph break in plain text"),
            Inl::Span { kids, .. } => s.push_str(&plain(kids)?),
            _ => return refuse("text: markup where plain text is needed"),
        }
    }
    Ok(s)
}

pub fn to_json(v: &[Inl]) -> Value {
    Value::Array(v.iter().map(one).collect())
}

fn one(x: &Inl) -> Value {
    match x {
        Inl::Str(s) => json!({"t": "Str", "c": s}),
        Inl::Space => json!({"t": "Space"}),
        Inl::Break => json!({"t": "Space"}),
        Inl::Span { nocase, kids } => {
            let classes: Vec<&str> = if *nocase { vec!["nocase"] } else { vec![] };
            json!({"t": "Span", "c": [["", classes, []], to_json(kids)]})
        }
        Inl::Quoted { double, kids } => json!({"t": "Quoted", "c": [
            {"t": if *double { "DoubleQuote" } else { "SingleQuote" }}, to_json(kids)]}),
        Inl::Emph(k) => json!({"t": "Emph", "c": to_json(k)}),
        Inl::Strong(k) => json!({"t": "Strong", "c": to_json(k)}),
    }
}

// ---- sentence case ------------------------------------------------------------------------

/// Does some word directly inside the group start with a lower-case letter?
fn starts_lower(kids: &[Inl]) -> bool {
    kids.iter().any(|x| match x {
        Inl::Str(s) => {
            let mut prev_word = false;
            let mut found = false;
            for c in s.chars() {
                let w = c.is_alphanumeric();
                if w && !prev_word && c.is_lowercase() {
                    found = true;
                }
                prev_word = w;
            }
            found
        }
        _ => false,
    })
}

/// Pandoc marks a brace group `nocase` where case changes would otherwise touch it: when one of
/// its words starts with a lower-case letter. In titles (`word_initial`) only a group that starts
/// a word is marked; in journal names every group is.
pub fn mark_nocase(v: &mut [Inl], word_initial: bool) -> Result<(), Refused> {
    for idx in 0..v.len() {
        let initial = match idx.checked_sub(1).map(|p| &v[p]) {
            None | Some(Inl::Space) => true,
            Some(Inl::Str(s)) => {
                let run: Vec<char> = s
                    .chars()
                    .rev()
                    .take_while(|c| !matches!(c, '-' | '–' | '—' | '/' | '\u{a0}'))
                    .collect();
                run.first().is_none_or(|c| ".!?:".contains(*c))
                    || !run.iter().any(|c| c.is_alphanumeric())
            }
            Some(_) => false,
        };
        match &mut v[idx] {
            Inl::Span { nocase, kids } => {
                if kids
                    .iter()
                    .any(|k| matches!(k, Inl::Quoted { .. } | Inl::Emph(_) | Inl::Strong(_)))
                {
                    return refuse("text: markup inside a group in a title");
                }
                *nocase = starts_lower(kids) && (initial || !word_initial);
                mark_nocase(kids, word_initial)?;
            }
            Inl::Quoted { kids, .. } => mark_nocase(kids, word_initial)?,
            _ => {}
        }
    }
    Ok(())
}

fn text_starts_or_ends_with_paren(kids: &[Inl]) -> bool {
    let first = kids.first().and_then(|k| {
        if let Inl::Str(s) = k {
            s.chars().next()
        } else {
            None
        }
    });
    let last = kids.last().and_then(last_char);
    first.is_some_and(|c| "([{".contains(c)) || last.is_some_and(|c| ")]}".contains(c))
}

fn last_char(x: &Inl) -> Option<char> {
    match x {
        Inl::Str(s) => s.chars().last(),
        Inl::Span { kids, .. } => kids.last().and_then(last_char),
        _ => None,
    }
}

struct Case {
    cap_next: bool,
    initial: bool,
}

/// Title case to sentence case, as pandoc does it for English titles.
pub fn sentence_case(v: &mut [Inl]) -> Result<(), Refused> {
    let mut st = Case {
        cap_next: true,
        initial: true,
    };
    let n = v.len();
    walk(v, true, &mut st, n)?;
    Ok(())
}

fn walk(v: &mut [Inl], top: bool, st: &mut Case, n: usize) -> Result<(), Refused> {
    for idx in 0..v.len() {
        let next_is_space = matches!(v.get(idx + 1), Some(Inl::Space));
        let is_last_top = top && idx + 1 == n;
        let boundary_char = last_char(&v[idx]).is_some_and(|c| ".:!?".contains(c));
        match &mut v[idx] {
            Inl::Str(s) => {
                let cap = st.cap_next;
                let final_str = is_last_top && !st.initial;
                convert_str(s, cap, final_str)?;
                st.cap_next = false;
                st.initial = false;
                if boundary_char && next_is_space {
                    st.cap_next = true;
                    st.initial = false;
                }
            }
            Inl::Span { kids, .. } => {
                if text_starts_or_ends_with_paren(kids) {
                    return refuse("case: bracket in a group in a title");
                }
                if boundary_char && !next_is_space && idx + 1 < v.len() {
                    return refuse("case: sentence end in a group, no space after it");
                }
                st.cap_next = false;
                st.initial = false;
                if boundary_char && next_is_space {
                    st.cap_next = true;
                }
            }
            Inl::Space | Inl::Break => {}
            Inl::Quoted { kids, .. } => {
                if is_last_top {
                    return refuse("case: quotation at the end of a title");
                }
                if kids
                    .last()
                    .and_then(last_char)
                    .is_some_and(|c| ".:!?".contains(c))
                {
                    return refuse("case: sentence end inside quotation");
                }
                walk(kids, false, st, 0)?;
                st.initial = false;
            }
            _ => return refuse("case: emphasis in a title"),
        }
    }
    Ok(())
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// `cap`: the first word of this Str starts a sentence. `cap_next` is cleared once a word is seen.
/// `cap`: the first word starts a sentence; `final_str`: this is the last Str of the title and the
/// sentence start does not count for its last word.
fn convert_str(s: &mut String, cap: bool, final_str: bool) -> Result<(), Refused> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut first = true;
    while i < chars.len() {
        if !is_word_char(chars[i]) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && is_word_char(chars[j]) {
            j += 1;
        }
        let tok: Vec<char> = chars[i..j].to_vec();
        let has_digit = tok.iter().any(|c| c.is_numeric());
        let any_upper_rest = tok[1..].iter().any(|c| c.is_uppercase());
        let last_word = !chars[i..]
            .iter()
            .any(|c| matches!(c, '-' | '–' | '—' | '/' | '\u{a0}'));
        if first && cap && !(final_str && last_word) {
            if tok[0].is_lowercase() {
                if has_digit || any_upper_rest {
                    if any_upper_rest && !has_digit {
                        // iPhone-like: kept as it is
                        out.extend(tok.iter());
                    } else {
                        return refuse("case: sentence-initial word with digits");
                    }
                } else {
                    out.extend(tok[0].to_uppercase());
                    out.extend(tok[1..].iter());
                }
            } else {
                out.extend(tok.iter());
            }
        } else if !has_digit && tok[0].is_uppercase() && !any_upper_rest {
            out.extend(tok[0].to_lowercase());
            out.extend(tok[1..].iter());
        } else {
            out.extend(tok.iter());
        }
        first = false;
        i = j;
    }
    *s = out;
    Ok(())
}

/// The part of a title before its first colon, as pandoc takes it for `title-short`.
pub fn before_colon(v: &[Inl]) -> Result<Option<Vec<Inl>>, Refused> {
    for (idx, x) in v.iter().enumerate() {
        if let Inl::Str(s) = x
            && let Some(p) = s.find(':')
        {
            let mut out: Vec<Inl> = v[..idx].to_vec();
            if p > 0 {
                out.push(Inl::Str(s[..p].to_string()));
            }
            if out.is_empty() {
                return refuse("title-short: title starts with a colon");
            }
            return Ok(Some(out));
        }
    }
    Ok(None)
}

/// "A.B." -> "A. B." in a given name: a full stop after a lone capital, before a capital.
pub fn space_initials(s: &str) -> Result<String, Refused> {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    for (i, &c) in cs.iter().enumerate() {
        out.push(c);
        if c == '.'
            && cs.get(i + 1).is_some_and(|n| n.is_uppercase())
            && i > 0
            && cs[i - 1].is_uppercase()
        {
            if i > 1 && cs[i - 2].is_alphabetic() {
                return refuse("names: capitals before a full stop");
            }
            out.push(' ');
        }
    }
    Ok(out)
}
