//! Markdown inlines: the text of a paragraph or heading read into the document tree.

use super::ast::*;
use super::{attr, entities, macros};
use super::blocks::Defs;

pub struct Ctx<'a> {
    pub defs: &'a Defs,
    /// Headings by their text (lower case), for `[Heading]` links: their identifiers.
    pub headers: &'a std::collections::HashMap<String, String>,
    /// Turns a footnote's blocks into the tree (they are read once their text is needed).
    pub note: &'a dyn Fn(&str) -> Option<Vec<Block>>,
}

/// The format of raw text that stands for something not read as pandoc reads it: the writer
/// refuses the document.
pub const UNSUPPORTED: &str = "octavo-unsupported";

/// East Asian wide characters (between two of them a line break is dropped).
pub fn is_east_asian(c: char) -> bool {
    let u = c as u32;
    matches!(u,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6 | 0x20000..=0x2FFFD | 0x30000..=0x3FFFD)
}

fn is_space(c: char) -> bool {
    c == ' ' || c == '\n' || c == '\t'
}

fn is_ascii_punct(c: char) -> bool {
    c.is_ascii_punctuation()
}

pub fn parse(text: &str, cx: &Ctx) -> Vec<Inline> {
    let chars: Vec<char> = text.chars().collect();
    let mut p = P { c: &chars, cx };
    let out = p.run(0, chars.len());
    normalize(out)
}

struct P<'a, 'b> {
    c: &'a [char],
    cx: &'a Ctx<'b>,
}

/// Abbreviations after which a space does not break (pandoc's list, with its `smart` reading).
const ABBREVIATIONS: &[&str] = &[
    "aet.", "aetat.", "al.", "Apr.", "Aug.", "bk.", "Bros.", "c.", "Capt.", "cf.", "ch.", "chap.",
    "chs.", "Co.", "col.", "Corp.", "cp.", "d.", "Dec.", "Dr.", "e.g.", "ed.", "eds.", "esp.", "f.",
    "fasc.", "Feb.", "ff.", "fig.", "fl.", "fol.", "fols.", "Fr.", "Gen.", "Gov.", "Hon.", "i.e.",
    "ill.", "Inc.", "incl.", "Jan.", "Jr.", "Jul.", "Jun.", "Ltd.", "M.A.", "M.D.", "Mar.", "Mr.",
    "Mrs.", "Ms.", "n.", "n.b.", "nn.", "No.", "Nov.", "Oct.", "p.", "Ph.D.", "pp.", "Pres.", "Prof.",
    "pt.", "q.v.", "Rep.", "Rev.", "s.v.", "s.vv.", "saec.", "sec.", "Sen.", "Sep.", "Sept.", "Sgt.",
    "Sr.", "St.", "univ.", "viz.", "vol.", "vs.",
];

fn ends_with_abbreviation(s: &str) -> bool {
    ABBREVIATIONS.iter().any(|a| {
        s.strip_suffix(a).is_some_and(|before| !before.chars().last().is_some_and(char::is_alphanumeric))
    })
}

/// Drop each line break between two East Asian characters (the text on either side, looked into
/// formatting, links and code; not math, raw text or notes).
pub fn east_asian_breaks(v: &mut Vec<Inline>) {
    for il in v.iter_mut() {
        if let Some(x) = children(il) {
            east_asian_breaks(x);
        }
    }
    let mut k = 1;
    while k + 1 < v.len() {
        if matches!(v[k], Inline::SoftBreak)
            && edge(&v[k - 1], true).is_some_and(is_east_asian)
            && edge(&v[k + 1], false).is_some_and(is_east_asian)
        {
            v.remove(k);
        } else {
            k += 1;
        }
    }
    let merged = merge_with(std::mem::take(v), false);
    *v = merged;
}

fn children(il: &mut Inline) -> Option<&mut Vec<Inline>> {
    match il {
        Inline::Emph(x)
        | Inline::Underline(x)
        | Inline::Strong(x)
        | Inline::Strikeout(x)
        | Inline::Superscript(x)
        | Inline::Subscript(x)
        | Inline::SmallCaps(x)
        | Inline::Quoted(_, x)
        | Inline::Span(_, x)
        | Inline::Link(_, x, _, _)
        | Inline::Cite(_, x) => Some(x),
        _ => None,
    }
}

/// The last (`last`) or first character of an inline's text.
fn edge(il: &Inline, last: bool) -> Option<char> {
    let pick = |t: &str| if last { t.chars().last() } else { t.chars().next() };
    match il {
        Inline::Str(t) | Inline::Code(_, t) => pick(t),
        Inline::Emph(x)
        | Inline::Underline(x)
        | Inline::Strong(x)
        | Inline::Strikeout(x)
        | Inline::Superscript(x)
        | Inline::Subscript(x)
        | Inline::SmallCaps(x)
        | Inline::Span(_, x)
        | Inline::Link(_, x, _, _)
        | Inline::Cite(_, x) => {
            let i = if last { x.last() } else { x.first() };
            i.and_then(|i| edge(i, last))
        }
        _ => None,
    }
}

/// Merge neighbouring Strs, drop spaces at the ends; a space after an abbreviation does not break.
fn normalize(v: Vec<Inline>) -> Vec<Inline> {
    normalize_with(v, true)
}

/// Emphasis keeps spaces at its ends (`*a *`).
fn normalize_kept(v: Vec<Inline>) -> Vec<Inline> {
    normalize_with(v, false)
}

fn normalize_with(v: Vec<Inline>, trim: bool) -> Vec<Inline> {
    let v = merge_with(v, trim);
    let mut out: Vec<Inline> = Vec::with_capacity(v.len());
    for (k, il) in v.iter().enumerate() {
        if matches!(il, Inline::Space)
            && k > 0
            && let Inline::Str(prev) = &v[k - 1]
            && ends_with_abbreviation(prev)
            && v.get(k + 1).is_some_and(|n| !matches!(n, Inline::Cite(..)))
        {
            out.push(Inline::Str("\u{a0}".into()));
            continue;
        }
        out.push(il.clone());
    }
    merge_with(out, trim)
}

fn merge_with(v: Vec<Inline>, trim: bool) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(v.len());
    for il in v {
        match (out.last_mut(), il) {
            (Some(Inline::Str(a)), Inline::Str(b)) => a.push_str(&b),
            (Some(Inline::Space), Inline::Space) => {}
            (Some(Inline::Space), Inline::SoftBreak) => {
                out.pop();
                out.push(Inline::SoftBreak);
            }
            (Some(Inline::SoftBreak | Inline::LineBreak), Inline::Space) => {}
            (_, il) => out.push(il),
        }
    }
    if trim {
        while matches!(out.first(), Some(Inline::Space | Inline::SoftBreak)) {
            out.remove(0);
        }
        while matches!(out.last(), Some(Inline::Space | Inline::SoftBreak)) {
            out.pop();
        }
    }
    out
}

impl P<'_, '_> {
    fn at(&self, i: usize) -> Option<char> {
        self.c.get(i).copied()
    }

    fn sub(&self, from: usize, to: usize) -> String {
        self.c[from..to].iter().collect()
    }

    /// Inlines of c[from..to].
    fn run(&mut self, from: usize, to: usize) -> Vec<Inline> {
        self.seq(from, to, None).0
    }

    /// An underscore inside a word (`a_b`): text, never emphasis.
    fn intraword(&self, i: usize) -> bool {
        self.c[i] == '_'
            && i > 0
            && self.c[i - 1].is_alphanumeric()
            && self.at(i + 1).is_some_and(char::is_alphanumeric)
    }

    /// `n` of `c` closing an emphasis at `i` (an underscore not before a letter or digit).
    fn ender(&self, i: usize, to: usize, c: char, n: usize) -> bool {
        i + n <= to
            && self.c[i..i + n].iter().all(|&x| x == c)
            && (c != '_' || !self.at(i + n).is_some_and(char::is_alphanumeric))
    }

    /// Inlines from `from` until the end of an emphasis begun with `stop` = (its character, its
    /// length) is reached: where they stopped, `to` if never.
    fn seq(&mut self, from: usize, to: usize, stop: Option<(char, usize)>) -> (Vec<Inline>, usize) {
        let mut out: Vec<Inline> = Vec::new();
        let mut buf = String::new();
        let mut i = from;
        macro_rules! flush {
            () => {
                if !buf.is_empty() {
                    out.push(Inline::Str(std::mem::take(&mut buf)));
                }
            };
        }
        while i < to {
            let ch = self.c[i];
            if is_space(ch) {
                let mut j = i;
                let mut newline = false;
                while j < to && is_space(self.c[j]) {
                    newline |= self.c[j] == '\n';
                    j += 1;
                }
                flush!();
                if newline {
                    let spaces_before = self.c[i..j].iter().take_while(|&&c| c == ' ').count();
                    if spaces_before >= 2 && j < to {
                        out.push(Inline::LineBreak);
                    } else {
                        out.push(Inline::SoftBreak);
                    }
                } else {
                    out.push(Inline::Space);
                }
                i = j;
                continue;
            }
            if let Some((c, kind)) = stop
                && ch == c
                && !self.intraword(i)
            {
                match kind {
                    // in `*…*`: a `**` opens a strong emphasis inside; any other `*` ends it
                    1 => {
                        if self.run_len(i, c).min(to - i) == 2 {
                            let (ils, next) = self.two(c, i + 2, to, Vec::new());
                            flush!();
                            out.extend(ils);
                            i = next;
                            continue;
                        }
                        break;
                    }
                    2 => {
                        if self.ender(i, to, c, 2) {
                            break;
                        }
                    }
                    _ => break,
                }
            }
            let got = match ch {
                '\\' => self.escape(i, to),
                '&' => entities::at(&self.c[i..to]).map(|(t, n)| (vec![Inline::Str(t)], i + n)),
                '`' => self.code(i, to),
                '$' => self.math(i, to),
                '*' | '_' => self.emph(i, to),
                '~' => self.tilde(i, to),
                '^' => self.caret(i, to),
                '[' => self.bracket(i, to, false),
                '!' if self.at(i + 1) == Some('[') => self.bracket(i + 1, to, true),
                '<' => self.angle(i, to),
                '@' => self.author_cite(i, to, &buf),
                '"' | '\'' => self.quote(i, to, &buf),
                '-' => self.dash(i, to),
                '.' => self.ellipsis(i, to),
                _ => None,
            };
            match got {
                Some((ils, next)) => {
                    // a Str result joins the text around it
                    for il in ils {
                        match il {
                            Inline::Str(s) => buf.push_str(&s),
                            other => {
                                flush!();
                                out.push(other);
                            }
                        }
                    }
                    i = next;
                }
                None => {
                    buf.push(ch);
                    i += 1;
                }
            }
        }
        flush!();
        (out, i.min(to))
    }

    fn escape(&mut self, i: usize, to: usize) -> Option<(Vec<Inline>, usize)> {
        // a backslash ending the paragraph is a line break
        let n = if i + 1 < to {
            self.at(i + 1)?
        } else if i + 1 == self.c.len() {
            return Some((vec![Inline::LineBreak], i + 1));
        } else {
            return None;
        };
        if n == '\n' {
            return Some((vec![Inline::LineBreak], i + 2));
        }
        if n == ' ' {
            return Some((vec![Inline::Str("\u{a0}".into())], i + 2));
        }
        if is_ascii_punct(n) {
            return Some((vec![Inline::Str(n.to_string())], i + 2));
        }
        if n.is_alphabetic() {
            return self.tex_command(i, to);
        }
        None
    }

    /// `\command[opt]{arg}` as raw LaTeX (Typst drops it).
    fn tex_command(&mut self, i: usize, to: usize) -> Option<(Vec<Inline>, usize)> {
        let mut j = i + 1;
        while j < to && self.c[j].is_alphabetic() {
            j += 1;
        }
        if self.at(j) == Some('*') {
            j += 1;
        }
        let mut args = false;
        loop {
            match self.at(j) {
                Some('{') if j < to => {
                    j = self.matching(j, to, '{', '}')? + 1;
                    args = true;
                }
                Some('[') if j < to && args => {
                    j = self.matching(j, to, '[', ']')? + 1;
                }
                _ => break,
            }
        }
        let name: String = self.c[i + 1..j].iter().filter(|c| **c != '*').collect();
        if !args && macros::takes_arguments(&name, &self.cx.defs.macros) {
            // the macro takes what follows it, whatever that is
            return Some((vec![Inline::RawInline(UNSUPPORTED.into(), format!("\\{name} in the text"))], j));
        }
        let mut end = j;
        if !args {
            while end < to && self.c[end] == ' ' {
                end += 1;
            }
        }
        Some((vec![Inline::RawInline("tex".into(), self.sub(i, end))], end))
    }

    /// The index of the bracket closing the one at `i` (escapes and code skipped).
    fn matching(&self, i: usize, to: usize, open: char, close: char) -> Option<usize> {
        let mut depth = 0;
        let mut j = i;
        while j < to {
            let c = self.c[j];
            if c == '\\' {
                j += 2;
                continue;
            }
            if c == '`' && open == '[' {
                let n = self.run_len(j, '`');
                if let Some(e) = self.find_run(j + n, to, '`', n) {
                    j = e + n;
                    continue;
                }
            }
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            j += 1;
        }
        None
    }

    fn run_len(&self, i: usize, c: char) -> usize {
        self.c[i..].iter().take_while(|&&x| x == c).count()
    }

    /// The next run of exactly `n` `c`s at or after `from`.
    fn find_run(&self, from: usize, to: usize, c: char, n: usize) -> Option<usize> {
        let mut j = from;
        while j < to {
            if self.c[j] == c {
                let k = self.run_len(j, c).min(to - j);
                if k == n {
                    return Some(j);
                }
                j += k;
            } else {
                j += 1;
            }
        }
        None
    }

    fn code(&mut self, i: usize, to: usize) -> Option<(Vec<Inline>, usize)> {
        let n = self.run_len(i, '`');
        let Some(e) = self.find_run(i + n, to, '`', n) else {
            return Some((vec![Inline::Str("`".repeat(n))], i + n));
        };
        let raw: String = self.sub(i + n, e).replace('\n', " ");
        let text = raw.trim().to_string();
        let mut next = e + n;
        if self.at(next) == Some('{') {
            let rest = self.sub(next, to);
            if let Some(fmt) = rest.strip_prefix("{=").and_then(|r| r.split_once('}')).map(|(f, _)| f.to_string())
                && !fmt.contains(char::is_whitespace)
            {
                next += fmt.chars().count() + 3;
                return Some((vec![Inline::RawInline(fmt, text)], next));
            }
            if let Some((a, used)) = attr::parse(&rest) {
                next += rest[..used].chars().count();
                return Some((vec![Inline::Code(a, text)], next));
            }
        }
        Some((vec![Inline::Code(Attr::default(), text)], next))
    }

    fn math(&mut self, i: usize, to: usize) -> Option<(Vec<Inline>, usize)> {
        if self.at(i + 1) == Some('$') {
            // display: $$ … $$
            let mut j = i + 2;
            while j + 1 < to {
                if self.c[j] == '\\' {
                    j = self.math_text(j, to).unwrap_or(j + 2);
                    continue;
                }
                if self.c[j] == '$' && self.c[j + 1] == '$' {
                    let tex = self.sub(i + 2, j);
                    if tex.trim().is_empty() {
                        return None;
                    }
                    return Some((vec![self.formula(true, tex.trim())], j + 2));
                }
                j += 1;
            }
            return None;
        }
        let first = self.at(i + 1)?;
        if is_space(first) || i + 1 >= to {
            return None;
        }
        let mut j = i + 1;
        while j < to {
            let c = self.c[j];
            if c == '\\' {
                j = self.math_text(j, to).unwrap_or(j + 2);
                continue;
            }
            if c == '\n' && self.at(j + 1) == Some('\n') {
                return None;
            }
            if c == '$' && !is_space(self.c[j - 1]) && !self.at(j + 1).is_some_and(|d| d.is_ascii_digit()) {
                let tex = self.sub(i + 1, j);
                return Some((vec![self.formula(false, &tex)], j + 1));
            }
            j += 1;
        }
        None
    }

    /// After the `\text{…}` at `i` in a formula: the `$`s inside it do not end the formula.
    fn math_text(&self, i: usize, to: usize) -> Option<usize> {
        let word = ['\\', 't', 'e', 'x', 't', '{'];
        if !self.c[i..to].starts_with(&word) {
            return None;
        }
        self.matching(i + 5, to, '{', '}').map(|e| e + 1)
    }

    /// A formula, with the document's macros put in.
    fn formula(&self, display: bool, tex: &str) -> Inline {
        match macros::expand(tex, &self.cx.defs.macros) {
            Some(t) => Inline::Math(display, t),
            None => Inline::RawInline(UNSUPPORTED.into(), format!("the macros in {tex:?}")),
        }
    }

    /// An emphasis opened at `i`. One that never closes is text, and takes everything read
    /// after it (an outer emphasis then cannot close either) — as pandoc reads it.
    fn emph(&mut self, i: usize, to: usize) -> Option<(Vec<Inline>, usize)> {
        let c = self.c[i];
        let n = self.run_len(i, c).min(to - i);
        let literal = |k: usize| Some((vec![Inline::Str(c.to_string().repeat(k))], i + k));
        // after a letter or digit: that one underscore is text (the next may open)
        if c == '_' && i > 0 && self.c[i - 1].is_alphanumeric() {
            return literal(1);
        }
        if i + n >= to || is_space(self.c[i + n]) || n > 3 {
            return literal(n);
        }
        Some(match n {
            1 => self.one(c, i + 1, to, Vec::new()),
            2 => self.two(c, i + 2, to, Vec::new()),
            _ => self.three(c, i + 3, to),
        })
    }

    fn one(&mut self, c: char, start: usize, to: usize, prefix: Vec<Inline>) -> (Vec<Inline>, usize) {
        let (content, j) = self.seq(start, to, Some((c, 1)));
        let mut v = prefix;
        v.extend(content);
        if j < to && self.ender(j, to, c, 1) {
            return (vec![Inline::Emph(normalize_kept(v))], j + 1);
        }
        v.insert(0, Inline::Str(c.to_string()));
        (v, j)
    }

    fn two(&mut self, c: char, start: usize, to: usize, prefix: Vec<Inline>) -> (Vec<Inline>, usize) {
        let (content, j) = self.seq(start, to, Some((c, 2)));
        let mut v = prefix;
        v.extend(content);
        if j < to && self.ender(j, to, c, 2) {
            return (vec![Inline::Strong(normalize_kept(v))], j + 2);
        }
        v.insert(0, Inline::Str(c.to_string().repeat(2)));
        (v, j)
    }

    fn three(&mut self, c: char, start: usize, to: usize) -> (Vec<Inline>, usize) {
        let (content, j) = self.seq(start, to, Some((c, 3)));
        if j < to {
            let n = self.run_len(j, c).min(to - j);
            if n >= 3 && self.ender(j, to, c, 3) {
                let inner = Inline::Emph(normalize_kept(content));
                return (vec![Inline::Strong(vec![inner])], j + 3);
            }
            if n == 2 && self.ender(j, to, c, 2) {
                return self.one(c, j + 2, to, vec![Inline::Strong(normalize_kept(content))]);
            }
            if self.ender(j, to, c, 1) {
                return self.two(c, j + 1, to, vec![Inline::Emph(normalize_kept(content))]);
            }
        }
        let mut v = vec![Inline::Str(c.to_string().repeat(3))];
        v.extend(content);
        (v, j)
    }

    fn tilde(&mut self, i: usize, to: usize) -> Option<(Vec<Inline>, usize)> {
        if self.at(i + 1) == Some('~') {
            let start = i + 2;
            if self.at(start).is_none_or(is_space) {
                return None;
            }
            let e = self.find_run(start, to, '~', 2)?;
            let inner = normalize(self.run(start, e));
            return Some((vec![Inline::Strikeout(inner)], e + 2));
        }
        self.script(i, to, '~')
    }

    fn caret(&mut self, i: usize, to: usize) -> Option<(Vec<Inline>, usize)> {
        if self.at(i + 1) == Some('[') {
            let e = self.matching(i + 1, to, '[', ']')?;
            let inner = normalize(self.run(i + 2, e));
            return Some((vec![Inline::Note(vec![Block::Para(inner)])], e + 1));
        }
        self.script(i, to, '^')
    }

    /// `^sup^` / `~sub~`: no unescaped spaces inside.
    fn script(&mut self, i: usize, to: usize, c: char) -> Option<(Vec<Inline>, usize)> {
        let mut j = i + 1;
        while j < to {
            let x = self.c[j];
            if x == '\\' {
                j += 2;
                continue;
            }
            if is_space(x) {
                return None;
            }
            if x == c {
                if j == i + 1 {
                    return None;
                }
                let inner = normalize(self.run(i + 1, j));
                let il = if c == '^' { Inline::Superscript(inner) } else { Inline::Subscript(inner) };
                return Some((vec![il], j + 1));
            }
            j += 1;
        }
        None
    }

    fn angle(&mut self, i: usize, to: usize) -> Option<(Vec<Inline>, usize)> {
        let rest = self.sub(i, to.min(i + 4000));
        if rest.starts_with("<!--") {
            let e = rest.find("-->")?;
            let raw = &rest[..e + 3];
            return Some((vec![Inline::RawInline("html".into(), raw.into())], i + raw.chars().count()));
        }
        let close = rest.find('>')?;
        let inside = &entities::decode(&rest[1..close]);
        let used = rest[..=close].chars().count();
        if !inside.contains(char::is_whitespace) {
            for scheme in ["http://", "https://", "ftp://", "mailto:", "file://", "doi:"] {
                if inside.starts_with(scheme) {
                    let link = Inline::Link(
                        Attr { classes: vec!["uri".into()], ..Default::default() },
                        vec![Inline::Str(inside.into())],
                        inside.into(),
                        String::new(),
                    );
                    return Some((vec![link], i + used));
                }
            }
            if let Some((user, host)) = inside.split_once('@')
                && !user.is_empty()
                && host.contains('.')
            {
                let link = Inline::Link(
                    Attr { classes: vec!["email".into()], ..Default::default() },
                    vec![Inline::Str(inside.into())],
                    format!("mailto:{inside}"),
                    String::new(),
                );
                return Some((vec![link], i + used));
            }
        }
        if inside.starts_with('?')
            && let Some(e) = rest.find("?>")
        {
            return Some((vec![Inline::RawInline("html".into(), rest[..e + 2].into())], i + rest[..e + 2].chars().count()));
        }
        // an HTML tag
        let inside = &rest[1..close];
        let t = inside.strip_prefix('/').unwrap_or(inside);
        if t.starts_with(char::is_alphabetic) && !inside.contains('<') {
            // any letters, as pandoc reads it: `<年>` is a tag too
            let name: String = t.chars().take_while(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
            let after = &t[name.len()..];
            if html_attributes(after) {
                return Some((vec![Inline::RawInline("html".into(), rest[..=close].into())], i + used));
            }
        }
        None
    }

    fn cite_key(&self, i: usize, to: usize) -> Option<(String, usize)> {
        // i is at '@'
        let mut j = i + 1;
        if self.at(j) == Some('{') {
            let e = self.matching(j, to, '{', '}')?;
            return Some((self.sub(j + 1, e), e + 1));
        }
        let first = self.at(j)?;
        if !(first.is_alphanumeric() || first == '_') {
            return None;
        }
        while j < to {
            let c = self.c[j];
            // letters, digits and `_`; punctuation inside the key, before more of them
            if c.is_alphanumeric()
                || c == '_'
                || (":.#$%&-+?<>~/".contains(c)
                    && self.at(j + 1).is_some_and(|n| n.is_alphanumeric() || n == '_')
                    && j + 1 < to)
            {
                j += 1;
            } else {
                break;
            }
        }
        Some((self.sub(i + 1, j), j))
    }

    fn author_cite(&mut self, i: usize, to: usize, buf: &str) -> Option<(Vec<Inline>, usize)> {
        if buf.chars().last().is_some_and(|c| c.is_alphanumeric()) {
            return None;
        }
        let (key, j) = self.cite_key(i, to)?;
        let mut content = vec![Inline::Str(format!("@{key}"))];
        let mut cites = vec![Citation {
            id: key,
            prefix: vec![],
            suffix: vec![],
            mode: CiteMode::AuthorInText,
        }];
        let mut end = j;
        // a locator or bracketed continuation after it: `@key [p. 3]` or `@key [see @other]`
        let mut k = j;
        while k < to && self.c[k] == ' ' {
            k += 1;
        }
        if self.at(k) == Some('[')
            && let Some(e) = self.matching(k, to, '[', ']')
            && !matches!(self.at(e + 1), Some('(' | '{' | '['))
        {
            if !self.c[k + 1..e].contains(&'@') {
                cites[0].suffix = normalize(self.run(k + 1, e));
                content.push(Inline::Space);
                content.extend(words(&self.sub(k, e + 1)));
                end = e + 1;
            } else if let Some(Inline::Cite(more, _)) = self.bracket_cite(k, e) {
                cites.extend(more);
                content.push(Inline::Space);
                content.extend(words(&self.sub(k, e + 1)));
                end = e + 1;
            }
        }
        Some((vec![Inline::Cite(cites, content)], end))
    }

    fn bracket(&mut self, i: usize, to: usize, image: bool) -> Option<(Vec<Inline>, usize)> {
        let start = if image { i - 1 } else { i };
        let e = self.matching(i, to, '[', ']')?;
        let label = self.sub(i + 1, e);
        // footnote reference
        if !image && let Some(id) = label.strip_prefix('^') {
            if !id.contains(char::is_whitespace)
                && let Some(blocks) = (self.cx.note)(id)
            {
                return Some((vec![Inline::Note(blocks)], e + 1));
            }
            return None;
        }
        let after = self.at(e + 1);
        if after == Some('(') && e + 1 < to {
            let close = self.matching(e + 1, to, '(', ')')?;
            let (url, title) = destination(&self.sub(e + 2, close));
            let mut next = close + 1;
            let mut a = Attr::default();
            if self.at(next) == Some('{') {
                let rest = self.sub(next, to);
                if let Some((x, used)) = attr::parse(&rest) {
                    a = x;
                    next += rest[..used].chars().count();
                }
            }
            let text = normalize(self.run(i + 1, e));
            let il = if image { Inline::Image(a, text, url, title) } else { Inline::Link(a, text, url, title) };
            return Some((vec![il], next));
        }
        if after == Some('{') && !image {
            let rest = self.sub(e + 1, to);
            if let Some((a, used)) = attr::parse(&rest) {
                let text = normalize(self.run(i + 1, e));
                return Some((vec![Inline::Span(a, text)], e + 1 + rest[..used].chars().count()));
            }
        }
        if after == Some('[') && e + 1 < to {
            let close = self.matching(e + 1, to, '[', ']')?;
            let r = self.sub(e + 2, close);
            let key = if r.is_empty() { label.clone() } else { r };
            if let Some((url, title)) = self.cx.defs.links.get(&norm_label(&key)) {
                let text = normalize(self.run(i + 1, e));
                let a = Attr::default();
                let il = if image {
                    Inline::Image(a, text, url.clone(), title.clone())
                } else {
                    Inline::Link(a, text, url.clone(), title.clone())
                };
                return Some((vec![il], close + 1));
            }
        }
        if !image && let Some(c) = self.bracket_cite(i, e) {
            return Some((vec![c], e + 1));
        }
        if let Some((url, title)) = self.cx.defs.links.get(&norm_label(&label)) {
            let text = normalize(self.run(i + 1, e));
            let a = Attr::default();
            let il = if image {
                Inline::Image(a, text, url.clone(), title.clone())
            } else {
                Inline::Link(a, text, url.clone(), title.clone())
            };
            return Some((vec![il], e + 1));
        }
        // a heading named by its text: `[Heading]`
        if !image
            && after != Some('[')
            && let Some(id) = self.cx.headers.get(&norm_label(&label))
        {
            let text = normalize(self.run(i + 1, e));
            return Some((vec![Inline::Link(Attr::default(), text, format!("#{id}"), String::new())], e + 1));
        }
        let _ = start;
        None
    }

    /// `[see @a, p. 3; @b]`: citations, if every part has one.
    fn bracket_cite(&mut self, i: usize, e: usize) -> Option<Inline> {
        let inside = self.sub(i + 1, e);
        if !inside.contains('@') {
            return None;
        }
        let mut cites = Vec::new();
        let mut k = i + 1;
        for part in split_semicolons(&inside) {
            let n = part.chars().count();
            let pstart = k;
            let pend = k + n;
            // find '@' that starts a key
            let mut at = None;
            let mut j = pstart;
            while j < pend {
                if self.c[j] == '@' && (j == pstart || !self.c[j - 1].is_alphanumeric()) {
                    at = Some(j);
                    break;
                }
                j += 1;
            }
            let at = at?;
            let (key, kend) = self.cite_key(at, pend)?;
            let suppress = at > pstart && self.c[at - 1] == '-';
            let pre_end = if suppress { at - 1 } else { at };
            let prefix = normalize(self.run(pstart, pre_end));
            let mut suffix = normalize_kept(self.run(kend, pend));
            while matches!(suffix.last(), Some(Inline::Space | Inline::SoftBreak)) {
                suffix.pop();
            }
            cites.push(Citation {
                id: key,
                prefix,
                suffix,
                mode: if suppress { CiteMode::SuppressAuthor } else { CiteMode::Normal },
            });
            k = pend + 1;
        }
        // the cite's text: the source as written, split at spaces
        Some(Inline::Cite(cites, words(&self.sub(i, e + 1))))
    }

    fn quote(&mut self, i: usize, to: usize, buf: &str) -> Option<(Vec<Inline>, usize)> {
        let q = self.c[i];
        let prev = if i > 0 { Some(self.c[i - 1]) } else { None };
        let prev_word = buf.chars().last().or(prev).is_some_and(|c| c.is_alphanumeric());
        if q == '\'' && prev_word {
            return Some((vec![Inline::Str("\u{2019}".into())], i + 1));
        }
        let next = self.at(i + 1);
        let can_open = !prev_word && next.is_some_and(|n| !is_space(n)) && i + 1 < to;
        // `""`: nothing inside, an opening mark
        if can_open && q == '"' && next == Some(q) {
            return Some((vec![Inline::Str("\u{201c}".into())], i + 1));
        }
        if can_open {
            let mut j = i + 1;
            while j < to {
                let c = self.c[j];
                if c == '\\' {
                    j += 2;
                    continue;
                }
                if c == '`' {
                    let n = self.run_len(j, '`');
                    if let Some(e) = self.find_run(j + n, to, '`', n) {
                        j = e + n;
                        continue;
                    }
                }
                // `"` closes at the next one; `'` only after text and not before a letter
                let closes = if q == '"' {
                    true
                } else {
                    !is_space(self.c[j - 1]) && !self.at(j + 1).is_some_and(|a| a.is_alphanumeric())
                };
                if c == q && closes && j > i + 1 {
                    let inner = normalize(self.run(i + 1, j));
                    return Some((vec![Inline::Quoted(q == '"', inner)], j + 1));
                }
                j += 1;
            }
        }
        let s = if q == '"' {
            if can_open { "\u{201c}" } else { "\u{201d}" }
        } else {
            "\u{2019}"
        };
        Some((vec![Inline::Str(s.into())], i + 1))
    }

    fn dash(&mut self, i: usize, _to: usize) -> Option<(Vec<Inline>, usize)> {
        let n = self.run_len(i, '-');
        match n {
            2 => Some((vec![Inline::Str("\u{2013}".into())], i + 2)),
            3 => Some((vec![Inline::Str("\u{2014}".into())], i + 3)),
            _ => None,
        }
    }

    fn ellipsis(&mut self, i: usize, _to: usize) -> Option<(Vec<Inline>, usize)> {
        if self.run_len(i, '.') >= 3 {
            return Some((vec![Inline::Str("\u{2026}".into())], i + 3));
        }
        None
    }
}

/// What follows a tag's name: attributes (`a`, `a=b`, `a="b"`), then perhaps `/`.
fn html_attributes(s: &str) -> bool {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    loop {
        let ws = c[i..].iter().take_while(|x| x.is_whitespace()).count();
        i += ws;
        if i >= c.len() || (c[i] == '/' && i + 1 == c.len()) {
            return true;
        }
        if ws == 0 {
            return false;
        }
        if !(c[i].is_alphabetic() || c[i] == '_' || c[i] == ':') {
            return false;
        }
        while i < c.len() && (c[i].is_alphanumeric() || "_:.-".contains(c[i])) {
            i += 1;
        }
        let mut k = i;
        while k < c.len() && c[k].is_whitespace() {
            k += 1;
        }
        if k < c.len() && c[k] == '=' {
            k += 1;
            while k < c.len() && c[k].is_whitespace() {
                k += 1;
            }
            match c.get(k) {
                Some(&q) if q == '"' || q == '\'' => {
                    let e = c[k + 1..].iter().position(|&x| x == q);
                    let Some(e) = e else { return false };
                    i = k + 1 + e + 1;
                }
                Some(_) => {
                    let n = c[k..].iter().take_while(|x| !x.is_whitespace() && !"\"'=<>`".contains(**x)).count();
                    if n == 0 {
                        return false;
                    }
                    i = k + n;
                }
                None => return false,
            }
        }
    }
}

/// Source text as Strs between spaces and line breaks (a citation's text).
fn words(src: &str) -> Vec<Inline> {
    let mut content = Vec::new();
    for (n, line) in src.split('\n').enumerate() {
        if n > 0 {
            content.push(Inline::SoftBreak);
        }
        for (m, w) in line.split(' ').filter(|w| !w.is_empty()).enumerate() {
            if m > 0 {
                content.push(Inline::Space);
            }
            content.push(Inline::Str(w.to_string()));
        }
    }
    content
}

/// `s` cut at its semicolons, but for those in brackets and those ending a character reference.
fn split_semicolons(s: &str) -> Vec<String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0;
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '[' | '{' => depth += 1,
            ']' | '}' => depth -= 1,
            '&' => {
                if let Some((_, n)) = entities::at(&c[i..]) {
                    cur.extend(&c[i..i + n]);
                    i += n;
                    continue;
                }
            }
            ';' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                i += 1;
                continue;
            }
            _ => {}
        }
        cur.push(c[i]);
        i += 1;
    }
    out.push(cur);
    out
}

pub fn norm_label(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// `url "title"` inside `( )`.
fn destination(s: &str) -> (String, String) {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('<')
        && let Some((u, t)) = rest.split_once('>')
    {
        return (entities::decode(u), title(t.trim()));
    }
    match s.find([' ', '\n']) {
        Some(k) => (entities::decode(&unescape(&s[..k])), title(s[k..].trim())),
        None => (entities::decode(&unescape(s)), String::new()),
    }
}

fn title(t: &str) -> String {
    t.strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| t.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
        .unwrap_or("")
        .to_string()
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' && it.peek().is_some_and(|n| n.is_ascii_punctuation()) {
            out.push(it.next().expect("peeked"));
        } else {
            out.push(c);
        }
    }
    out
}
