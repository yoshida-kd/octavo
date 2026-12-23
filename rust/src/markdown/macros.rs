//! LaTeX macros written in the manuscript (`\newcommand{\E}[1]{\mathbb{E}[#1]}`): read, and put
//! into the formulas that use them, as text, before those are read as math. The rules are pandoc's
//! as observed: the first `\newcommand` of a name stays, `\renewcommand` / `\def` replace it.

use std::collections::HashMap;

/// One macro: how many arguments, the first one's default, and what it stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Macro {
    args: usize,
    default: Option<Vec<char>>,
    body: Vec<char>,
}

/// By name without the backslash (`E`; `1` for `\1`).
pub type Macros = HashMap<String, Macro>;

const COMMANDS: &[&str] =
    &["newcommand", "renewcommand", "providecommand", "def", "let", "DeclareMathOperator"];

/// Nested expansions allowed in one formula: more is a macro that calls itself.
const DEPTH: usize = 50;

/// Whether `t` begins with a command that defines a macro.
pub fn defines(t: &str) -> bool {
    let Some(rest) = t.strip_prefix('\\') else { return false };
    let name: String = rest.chars().take_while(char::is_ascii_alphabetic).collect();
    COMMANDS.contains(&name.as_str())
}

fn spaces(c: &[char], mut i: usize) -> usize {
    while c.get(i).is_some_and(|x| x.is_whitespace()) {
        i += 1;
    }
    i
}

/// The end of the control sequence at `i` (a backslash): `\letters`, or `\x`.
fn control(c: &[char], i: usize) -> Option<usize> {
    let n = c[i + 1..].iter().take_while(|x| x.is_ascii_alphabetic()).count();
    if n > 0 { Some(i + 1 + n) } else { c.get(i + 1).map(|_| i + 2) }
}

/// The index of the bracket closing the one at `i`; escapes, and braces inside `[…]`, are skipped.
fn closing(c: &[char], i: usize, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut j = i + 1;
    while j < c.len() {
        match c[j] {
            '\\' => j += 1,
            x if x == close && depth == 0 => return Some(j),
            '{' => depth += 1,
            '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        j += 1;
    }
    None
}

/// An argument at `i`: `{…}` without its braces, a control sequence, or one character.
fn argument(c: &[char], i: usize) -> Option<(Vec<char>, usize)> {
    let i = spaces(c, i);
    match c.get(i)? {
        '{' => {
            let e = closing(c, i, '}')?;
            Some((c[i + 1..e].to_vec(), e + 1))
        }
        '\\' => {
            let e = control(c, i)?;
            Some((c[i..e].to_vec(), e))
        }
        '}' => None,
        x => Some((vec![*x], i + 1)),
    }
}

/// `[…]` at `i` (after spaces), without its brackets.
fn optional(c: &[char], i: usize) -> Option<(Vec<char>, usize)> {
    let i = spaces(c, i);
    if c.get(i) != Some(&'[') {
        return None;
    }
    let e = closing(c, i, ']')?;
    Some((c[i + 1..e].to_vec(), e + 1))
}

/// The macro name at `i`, in braces or not.
fn name_at(c: &[char], i: usize) -> Option<(String, usize)> {
    let i = spaces(c, i);
    let (inner, next) = if c.get(i) == Some(&'{') {
        let e = closing(c, i, '}')?;
        (c[i + 1..e].iter().collect::<String>().trim().chars().collect::<Vec<char>>(), e + 1)
    } else if c.get(i) == Some(&'\\') {
        let e = control(c, i)?;
        (c[i..e].to_vec(), e)
    } else {
        return None;
    };
    (inner.first() == Some(&'\\') && control(&inner, 0) == Some(inner.len()))
        .then(|| (inner[1..].iter().collect(), next))
}

/// The definition `c` begins with, put into `macros`: where it ends. None: not one this reads.
fn define(c: &[char], macros: &mut Macros) -> Option<usize> {
    let mut i = control(c, 0)?;
    let command: String = c[1..i].iter().collect();
    let star = c.get(i) == Some(&'*');
    if star {
        i += 1;
    }
    let (name, mut i) = name_at(c, i)?;
    let mut args = 0;
    let mut default = None;
    let mut body;
    match command.as_str() {
        "newcommand" | "renewcommand" | "providecommand" => {
            if let Some((n, next)) = optional(c, i) {
                args = n.iter().collect::<String>().trim().parse().ok().filter(|n| *n <= 9)?;
                i = next;
                if let Some((d, next)) = optional(c, i) {
                    default = Some(d);
                    i = next;
                }
            }
            (body, i) = argument(c, i)?;
        }
        "DeclareMathOperator" => {
            (body, i) = argument(c, i)?;
            let head = if star { "\\operatorname*{" } else { "\\operatorname{" };
            body = head.chars().chain(body).chain(['}']).collect();
        }
        "def" => {
            // `#1#2` right after the name; other parameter texts are not read
            while c.get(i) == Some(&'#') {
                args += 1;
                if c.get(i + 1).and_then(|d| d.to_digit(10)) != Some(args as u32) {
                    return None;
                }
                i += 2;
            }
            if c.get(spaces(c, i)) != Some(&'{') {
                return None;
            }
            (body, i) = argument(c, i)?;
        }
        "let" => {
            i = spaces(c, i);
            if c.get(i) == Some(&'=') {
                i = spaces(c, i + 1);
            }
            let e = if c.get(i) == Some(&'\\') { control(c, i)? } else { return None };
            let other: String = c[i + 1..e].iter().collect();
            body = c[i..e].to_vec();
            i = e;
            if let Some(m) = macros.get(&other) {
                (args, default, body) = (m.args, m.default.clone(), m.body.clone());
            }
        }
        _ => return None,
    }
    let new = Macro { args, default, body };
    if matches!(command.as_str(), "newcommand" | "providecommand" | "DeclareMathOperator") {
        macros.entry(name).or_insert(new);
    } else {
        macros.insert(name, new);
    }
    Some(i)
}

/// Read the definitions the line `lines[i]` begins (one may go on over the next lines, up to a
/// blank one): the line after them. Err: something else is there, or a form this does not read.
pub fn read(lines: &[&str], i: usize, macros: &mut Macros) -> Result<usize, String> {
    let end = (i..lines.len()).find(|&j| lines[j].trim().is_empty()).unwrap_or(lines.len());
    let fail = || format!("the definition {:?}", lines[i].trim());
    let mut last = i;
    let mut c: Vec<char> = lines[i].trim().chars().collect();
    loop {
        // as many lines as the definition needs
        let mut trial = macros.clone();
        match define(&c, &mut trial) {
            Some(used) => {
                *macros = trial;
                c.drain(..spaces(&c, used));
                if c.is_empty() {
                    return Ok(last + 1);
                }
                if !defines(&c.iter().collect::<String>()) {
                    return Err(fail());
                }
            }
            None => {
                last += 1;
                if last >= end {
                    return Err(fail());
                }
                c.push('\n');
                c.extend(lines[last].trim().chars());
            }
        }
    }
}

/// The document's definitions read into `macros`, and its lines with each definition as one empty
/// command (it writes nothing, but begins a block where the definition did). None: there are none.
/// Err: a definition this does not read, or one after the text that uses its name.
pub fn take<'a>(lines: &[&'a str], macros: &mut Macros) -> Result<Option<Vec<&'a str>>, String> {
    let holds = |l: &str| COMMANDS.iter().any(|c| {
        l.match_indices('\\').any(|(i, _)| {
            l[i + 1..].strip_prefix(c).is_some_and(|r| !r.starts_with(|x: char| x.is_ascii_alphabetic()))
        })
    });
    if !lines.iter().any(|l| holds(l)) {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(lines.len());
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim_start();
        let mark = t.chars().next().filter(|x| matches!(x, '`' | '~'));
        let n = mark.map_or(0, |m| t.chars().take_while(|&x| x == m).count());
        if let Some((m, k)) = fence {
            if mark == Some(m) && n >= k && t[n..].trim().is_empty() {
                fence = None;
            }
        } else if let Some(m) = mark.filter(|&m| n >= 3 && !(m == '`' && t[n..].contains('`'))) {
            fence = Some((m, n));
        } else if holds(l) {
            let known = macros.clone();
            if !defines(t) || l.len() - t.len() >= 4 {
                // in a line of text, unless only named in a code span
                let outside: String = l.split('`').step_by(2).collect();
                if l.len() - t.len() < 4 && !holds(&outside) {
                    out.push(l);
                    i += 1;
                    continue;
                }
                return Err("a definition inside the text".into());
            }
            let next = read(lines, i, macros)?;
            for (name, m) in macros.iter().filter(|(k, m)| known.get(*k) != Some(*m)) {
                if out.iter().any(|l: &&str| names(l, name)) {
                    return Err(format!("\\{name} is defined after the text that names it ({} arguments)", m.args));
                }
            }
            out.push(&EMPTY[3 - (l.len() - t.len()).min(3)..]);
            i = next;
            continue;
        }
        out.push(l);
        i += 1;
    }
    Ok(Some(out))
}

/// (with room for up to three spaces before it: a definition in a list item stays there)
const EMPTY: &str = "   \\newcommand{}";

fn names(line: &str, name: &str) -> bool {
    line.match_indices('\\').any(|(i, _)| {
        line[i + 1..].strip_prefix(name).is_some_and(|r| {
            !name.starts_with(|x: char| x.is_ascii_alphabetic())
                || !r.starts_with(|x: char| x.is_ascii_alphabetic())
        })
    })
}

/// Whether `name` is a macro that takes arguments.
pub fn takes_arguments(name: &str, macros: &Macros) -> bool {
    macros.get(name).is_some_and(|m| m.args > 0)
}

fn ends_in_control_word(c: &[char]) -> bool {
    let n = c.iter().rev().take_while(|x| x.is_ascii_alphabetic()).count();
    n > 0 && c.len() > n && c[c.len() - n - 1] == '\\' && {
        // `\\alpha` is a line break and letters
        let k = c[..c.len() - n].iter().rev().take_while(|&&x| x == '\\').count();
        k % 2 == 1
    }
}

fn append(out: &mut Vec<char>, more: &[char]) {
    if more.first().is_some_and(char::is_ascii_alphabetic) && ends_in_control_word(out) {
        out.push(' ');
    }
    out.extend_from_slice(more);
}

fn put_in(m: &Macro, args: &[Vec<char>]) -> Vec<char> {
    let mut out = Vec::new();
    let mut after_argument = false;
    let mut i = 0;
    while i < m.body.len() {
        if m.body[i] == '#'
            && let Some(n) = m.body.get(i + 1).and_then(|d| d.to_digit(10))
            && let Some(a) = (n as usize).checked_sub(1).and_then(|n| args.get(n))
        {
            append(&mut out, a);
            after_argument = true;
            i += 2;
            continue;
        }
        // an escape is taken whole (`\\#` is not an argument)
        let n = if m.body[i] == '\\' && i + 1 < m.body.len() { 2 } else { 1 };
        if after_argument {
            append(&mut out, &m.body[i..i + n]);
        } else {
            out.extend_from_slice(&m.body[i..i + n]);
        }
        after_argument = false;
        i += n;
    }
    out
}

fn expand_chars(c: &[char], macros: &Macros, depth: usize) -> Option<Vec<char>> {
    if depth > DEPTH {
        return None;
    }
    let mut out = Vec::with_capacity(c.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] != '\\' {
            append(&mut out, &c[i..=i]);
            i += 1;
            continue;
        }
        let Some(mut e) = control(c, i) else {
            out.push('\\');
            break;
        };
        let name: String = c[i + 1..e].iter().collect();
        let Some(m) = macros.get(&name) else {
            out.extend_from_slice(&c[i..e]);
            i = e;
            continue;
        };
        if name.starts_with(|x: char| x.is_ascii_alphabetic()) {
            e = spaces(c, e);
        }
        let mut args = Vec::new();
        if let Some(d) = &m.default {
            match optional(c, e) {
                Some((a, next)) => {
                    // `[{]}]`: the braces only keep the bracket in
                    let braced = a.first() == Some(&'{') && closing(&a, 0, '}') == Some(a.len() - 1);
                    args.push(if braced { a[1..a.len() - 1].to_vec() } else { a });
                    e = next;
                }
                None => args.push(d.clone()),
            }
        }
        while args.len() < m.args {
            let (a, next) = argument(c, e)?;
            args.push(a);
            e = next;
        }
        let inner = expand_chars(&put_in(m, &args), macros, depth + 1)?;
        append(&mut out, &inner);
        i = e;
    }
    Some(out)
}

/// A formula with the macros put in. None: one lacks its arguments, or calls itself.
pub fn expand(tex: &str, macros: &Macros) -> Option<String> {
    if macros.is_empty() || !tex.contains('\\') {
        return Some(tex.to_string());
    }
    let c: Vec<char> = tex.chars().collect();
    expand_chars(&c, macros, 0).map(|v| v.into_iter().collect())
}
