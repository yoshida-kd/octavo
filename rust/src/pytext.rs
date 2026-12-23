//! What the commands ported last share of Python's ways: argparse's rules for the arguments, the
//! texts of its exceptions (`octavo` prints some of them), `json.dumps` in the forms used, and
//! `Path.write_text`.

use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::cli_json::py_json_dumps;
use crate::prepare::preprocess::{is_py_ws, py_truthy};

// ---------------------------------------------------------------- arguments

/// One option of a command: its names, whether it takes a value, and the values allowed (none: any).
pub struct Opt {
    pub names: &'static [&'static str],
    pub value: bool,
    pub choices: &'static [&'static str],
}

pub const fn flag(names: &'static [&'static str]) -> Opt {
    Opt { names, value: false, choices: &[] }
}

pub const fn valued(names: &'static [&'static str]) -> Opt {
    Opt { names, value: true, choices: &[] }
}

pub const fn chosen(names: &'static [&'static str], choices: &'static [&'static str]) -> Opt {
    Opt { names, value: true, choices }
}

/// The arguments given, by the option's first name.
#[derive(Debug, Default)]
pub struct Given {
    pub positionals: Vec<String>,
    values: Vec<(&'static str, String)>,
    flags: Vec<&'static str>,
}

impl Given {
    pub fn has(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }

    /// The last value given counts, as in argparse.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.iter().rev().find(|(n, _)| *n == name).map(|(_, v)| v.as_str())
    }

    /// `--config`, for `cli_json::load_config`.
    pub fn config(&self) -> Option<PathBuf> {
        self.get("--config").map(PathBuf::from)
    }
}

fn negative_number(s: &str) -> bool {
    // argparse: ^-\d+$|^-\d*\.\d+$
    let Some(rest) = s.strip_prefix('-') else { return false };
    let digits = |x: &str| x.chars().all(|c| c.is_ascii_digit());
    match rest.split_once('.') {
        None => !rest.is_empty() && digits(rest),
        Some((a, b)) => digits(a) && !b.is_empty() && digits(b),
    }
}

/// Whether argparse takes this word as a value or a positional rather than as an option.
fn plain(s: &str) -> bool {
    !s.starts_with('-') || s == "-" || negative_number(s) || (s.contains(' ') && !s.contains('='))
}

/// Read the arguments after the command's name. `Err` for whatever argparse would refuse, print the
/// help for or complete (abbreviated options): Python answers those.
pub fn parse(args: &[String], opts: &'static [Opt], max_positionals: usize) -> Result<Given, String> {
    let mut out = Given::default();
    let find = |name: &str| opts.iter().find(|o| o.names.contains(&name));
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        i += 1;
        if plain(a) {
            out.positionals.push(a.to_string());
            continue;
        }
        let (opt, mut given) = if let Some(o) = find(a) {
            (o, None)
        } else if let Some((name, v)) = a.split_once('=')
            && let Some(o) = find(name)
        {
            (o, Some(v.to_string()))
        } else if !a.starts_with("--")
            && let Some((at, _)) = a.char_indices().nth(2)
            && let Some(o) = find(&a[..at])
        {
            (o, Some(a[at..].to_string()))
        } else {
            return Err(format!("argument {a}"));
        };
        let name = opt.names[0];
        if !opt.value {
            if given.is_some() {
                return Err(format!("argument {a}"));
            }
            out.flags.push(name);
            continue;
        }
        if given.is_none() {
            given = args.get(i).filter(|v| plain(v)).cloned();
            i += 1;
        }
        let v = given.ok_or_else(|| format!("no value for {name}"))?;
        if !opt.choices.is_empty() && !opt.choices.contains(&v.as_str()) {
            return Err(format!("{name} {v}"));
        }
        out.values.push((name, v));
    }
    if out.positionals.len() > max_positionals {
        return Err("too many arguments".into());
    }
    if out.get("--config") == Some("") {
        return Err("empty --config".into());
    }
    Ok(out)
}

// ---------------------------------------------------------------- paths and files

/// `Path(s)`: without `.` parts and a trailing slash, as Python shows it.
pub fn path(s: &str) -> PathBuf {
    let p: PathBuf = Path::new(s)
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    if p.as_os_str().is_empty() { PathBuf::from(".") } else { p }
}

pub fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `Path.write_text(text, encoding='utf-8')`: the line ends are the system's.
pub fn write_text(p: &Path, text: &str) -> io::Result<()> {
    if cfg!(windows) {
        std::fs::write(p, text.replace('\n', "\r\n"))
    } else {
        std::fs::write(p, text)
    }
}

/// Universal newlines, as a file opened as text is read.
pub fn fold_newlines(s: String) -> String {
    if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n") } else { s }
}

/// All of standard input as text; Python folds the line ends of it on Windows only.
pub fn stdin_text() -> String {
    let mut bytes = Vec::new();
    let _ = io::Read::read_to_end(&mut io::stdin(), &mut bytes);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if cfg!(windows) { fold_newlines(text) } else { text }
}

/// The text of a Python `OSError` without the file: `[Errno 2] No such file or directory`.
pub fn errno_text(e: &io::Error) -> String {
    let shown = e.to_string();
    match e.raw_os_error() {
        Some(n) => {
            let text = shown.strip_suffix(&format!(" (os error {n})")).unwrap_or(&shown);
            format!("[Errno {n}] {text}")
        }
        None => shown,
    }
}

pub fn os_error(e: &io::Error, p: &Path) -> String {
    format!("{}: {}", errno_text(e), repr(&shown(p)))
}

/// `repr()` of a string.
pub fn repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c == ' ' || !(c.is_control() || c.is_whitespace() || hidden(c)) => out.push(c),
            c if (c as u32) < 0x100 => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if (c as u32) < 0x10000 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => {
                let _ = write!(out, "\\U{:08x}", c as u32);
            }
        }
    }
    out.push(quote);
    out
}

/// Format and private-use characters, which Python does not print as they are.
fn hidden(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}'
        | '\u{feff}' | '\u{e000}'..='\u{f8ff}' | '\u{e0001}'..='\u{e007f}' | '\u{f0000}'..)
}

/// `str()` of a value read from JSON.
pub fn str_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(_) => py_json_dumps(v),
        Value::Array(a) => format!("[{}]", a.iter().map(repr_of).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => {
            let rows: Vec<String> = m.iter().map(|(k, x)| format!("{}: {}", repr(k), repr_of(x))).collect();
            format!("{{{}}}", rows.join(", "))
        }
    }
}

fn repr_of(v: &Value) -> String {
    match v {
        Value::String(s) => repr(s),
        other => str_of(other),
    }
}

/// `m.get(key) or default`.
pub fn get_or(m: &Map<String, Value>, key: &str, default: Value) -> Value {
    m.get(key).filter(|v| py_truthy(v)).cloned().unwrap_or(default)
}

/// `m.get(key) or ''` where only a string makes sense (anything else counts as missing).
pub fn text_of<'a>(m: &'a Map<String, Value>, key: &str) -> &'a str {
    m.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `str.lstrip()`.
pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_py_ws)
}

// ---------------------------------------------------------------- decoding and JSON

/// Decode as UTF-8, or the text of Python's `UnicodeDecodeError`.
pub fn decode(bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|e| {
        let at = e.utf8_error().valid_up_to();
        let bytes = e.as_bytes();
        let (end, why) = match e.utf8_error().error_len() {
            None => (bytes.len(), "unexpected end of data"),
            Some(n) if matches!(bytes[at], 0x80..=0xc1 | 0xf5..=0xff) => (at + n, "invalid start byte"),
            Some(n) => (at + n, "invalid continuation byte"),
        };
        if end - at == 1 {
            format!("'utf-8' codec can't decode byte 0x{:02x} in position {at}: {why}", bytes[at])
        } else {
            format!("'utf-8' codec can't decode bytes in position {at}-{}: {why}", end - 1)
        }
    })
}

/// Why a JSON file could not be read.
pub enum JsonError {
    /// Python stops too, with these words.
    Python(String),
    /// Python reads it, this program does not (NaN, half a surrogate pair).
    Unsupported,
}

/// `json.loads(p.read_text(encoding='utf-8'))`.
pub fn read_json(p: &Path) -> Result<Value, JsonError> {
    let bytes = std::fs::read(p).map_err(|e| JsonError::Python(os_error(&e, p)))?;
    let text = fold_newlines(decode(bytes).map_err(JsonError::Python)?);
    loads(&text)
}

pub fn loads(text: &str) -> Result<Value, JsonError> {
    serde_json::from_str(text).map_err(|_| match json_error(text) {
        Some(why) => JsonError::Python(why),
        None => JsonError::Unsupported,
    })
}

/// The message of Python's `JSONDecodeError` for this text (`None`: Python takes it).
fn json_error(text: &str) -> Option<String> {
    let s: Vec<char> = text.chars().collect();
    let (msg, at) = if s.first() == Some(&'\u{feff}') {
        ("Unexpected UTF-8 BOM (decode using utf-8-sig)", 0)
    } else {
        let start = skip_ws(&s, 0);
        match scan(&s, start) {
            Err(e) => e,
            Ok(end) => {
                let end = skip_ws(&s, end);
                if end == s.len() {
                    return None;
                }
                ("Extra data", end)
            }
        }
    };
    let line = 1 + s[..at].iter().filter(|c| **c == '\n').count();
    let col = at - s[..at].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1) + 1;
    Some(format!("{msg}: line {line} column {col} (char {at})"))
}

type Scanned = Result<usize, (&'static str, usize)>;

fn skip_ws(s: &[char], mut i: usize) -> usize {
    while matches!(s.get(i), Some(' ' | '\t' | '\n' | '\r')) {
        i += 1;
    }
    i
}

/// Walk one value from `i`; the place after it (CPython's `scan_once`).
fn scan(s: &[char], i: usize) -> Scanned {
    let word = |w: &str| s[i..].iter().take(w.len()).copied().eq(w.chars());
    match s.get(i) {
        Some('"') => scan_string(s, i),
        Some('{') => {
            let mut i = skip_ws(s, i + 1);
            if s.get(i) == Some(&'}') {
                return Ok(i + 1);
            }
            loop {
                if s.get(i) != Some(&'"') {
                    return Err(("Expecting property name enclosed in double quotes", i));
                }
                i = skip_ws(s, scan_string(s, i)?);
                if s.get(i) != Some(&':') {
                    return Err(("Expecting ':' delimiter", i));
                }
                i = skip_ws(s, i + 1);
                i = skip_ws(s, scan(s, i)?);
                match s.get(i) {
                    Some('}') => return Ok(i + 1),
                    Some(',') => i = skip_ws(s, i + 1),
                    _ => return Err(("Expecting ',' delimiter", i)),
                }
            }
        }
        Some('[') => {
            let mut i = skip_ws(s, i + 1);
            if s.get(i) == Some(&']') {
                return Ok(i + 1);
            }
            loop {
                i = skip_ws(s, scan(s, i)?);
                match s.get(i) {
                    Some(']') => return Ok(i + 1),
                    Some(',') => i = skip_ws(s, i + 1),
                    _ => return Err(("Expecting ',' delimiter", i)),
                }
            }
        }
        _ => {
            for w in ["null", "true", "false", "NaN", "Infinity", "-Infinity"] {
                if word(w) {
                    return Ok(i + w.len());
                }
            }
            scan_number(s, i).ok_or(("Expecting value", i))
        }
    }
}

fn scan_number(s: &[char], start: usize) -> Option<usize> {
    let digits = |mut i: usize| {
        while s.get(i).is_some_and(char::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let mut i = start + usize::from(s.get(start) == Some(&'-'));
    i = match s.get(i)? {
        '0' => i + 1,
        '1'..='9' => digits(i),
        _ => return None,
    };
    if s.get(i) == Some(&'.') && digits(i + 1) > i + 1 {
        i = digits(i + 1);
    }
    if matches!(s.get(i), Some('e' | 'E')) {
        let from = i + 1 + usize::from(matches!(s.get(i + 1), Some('+' | '-')));
        if digits(from) > from {
            i = digits(from);
        }
    }
    Some(i)
}

fn scan_string(s: &[char], begin: usize) -> Scanned {
    let mut i = begin + 1;
    loop {
        match s.get(i) {
            None => return Err(("Unterminated string starting at", begin)),
            Some('"') => return Ok(i + 1),
            Some('\\') => match s.get(i + 1) {
                None => return Err(("Unterminated string starting at", begin)),
                Some('u') => {
                    let four = s.get(i + 2..i + 6).is_some_and(|h| h.iter().all(char::is_ascii_hexdigit));
                    if !four || i + 6 >= s.len() {
                        return Err(("Invalid \\uXXXX escape", i + 1));
                    }
                    i += 6;
                }
                Some('"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') => i += 2,
                Some(_) => return Err(("Invalid \\escape", i)),
            },
            Some(c) if (*c as u32) < 0x20 => return Err(("Invalid control character at", i)),
            Some(_) => i += 1,
        }
    }
}

/// `json.dumps(v)`: characters outside ASCII as `\uXXXX`.
pub fn dumps_ascii(v: &Value) -> String {
    let mut out = String::new();
    for c in py_json_dumps(v).chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out
}

/// `json.dumps(v, ensure_ascii=False, indent=2)`.
pub fn dumps_indent(v: &Value) -> String {
    // the one-space form differs only in the width of the indent (a string never spans lines)
    crate::cli_json::py_json_dumps_indent(v)
        .split('\n')
        .map(|line| {
            let n = line.len() - line.trim_start_matches(' ').len();
            format!("{}{line}", " ".repeat(n))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The same value with the keys of every object in order (`sort_keys=True`).
pub fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut rows: Vec<(&String, &Value)> = m.iter().collect();
            rows.sort_by_key(|(k, _)| *k);
            Value::Object(rows.into_iter().map(|(k, x)| (k.clone(), sorted(x))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}
