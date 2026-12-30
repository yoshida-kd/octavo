//! `octavo bundle --replication --standalone`: the package's `.qmd` files written so that someone who
//! does not know Octavo can read them: `ov_value()` and the others become plain R / Python. Port of
//! `octavo/standalone.py`.
//!
//! R is not parsed. Strings and comments are told apart and brackets are counted, no more, and only
//! what can surely be replaced is (a call that is a statement of its own, its name a string). The rest
//! is listed as `Left` and stays, with the helper loaded, so the result always runs.
//!
//! Text is handled as `Vec<char>`: the code and its mask (same length) are looked up by the same places.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;

use crate::cli_json::tr;
use crate::prepare::preprocess::{is_py_ws, py_strip};

/// The helpers' colours, in the order of `ov_cud`; the last (black) is not in the palette.
const CUD: [(&str, &str); 9] = [
    ("blue", "#0072B2"),
    ("orange", "#E69F00"),
    ("green", "#009E73"),
    ("vermillion", "#D55E00"),
    ("skyblue", "#56B4E9"),
    ("purple", "#CC79A7"),
    ("yellow", "#F0E442"),
    ("grey", "#999999"),
    ("black", "#000000"),
];

/// What stands in the mask where a comment was.
pub const COMMENT: char = '\u{1}';

const STATEMENTS: [&str; 4] = ["ov_value", "ov_values", "ov_figure", "ov_table"];
/// At the end of a line, these go on to the next.
const CONTINUES: [&str; 14] = ["+", "-", "*", "/", "%", "|>", "<-", "=", ",", "(", "[", "{", "\\", "&"];

macro_rules! regex {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap());
    };
}

regex!(OPENING, r"\A(`{3,})\{(r|python)\b[^}]*\}\s*\z");
regex!(LEADS, r"\A\s*(%>%|\|>|\+)");
regex!(ANY_TOKEN, r"\bov_\w+");
regex!(HELPER_NAMED, r"octavo\.R|octavo_helper|OCTAVO_");
regex!(PLAIN_IMPORT, r"\A\s*import\s+(os\s*,\s*sys|sys\s*,\s*os|os|sys)\s*\z");
// Only what becomes a data frame is replaced, not a ready-made table's text
regex!(READY_MADE, r#"list\(|modelsummary|kable|paste|sprintf|\bgt\(|as_latex|as_text|["']tex["']|\[\["#);
regex!(NAMES, r#"["'](\w+)["']"#);
regex!(R_FUNCTION, r"\A(function\s*\(|\\\s*\()");
regex!(DOTTED, r"\A[\w.]+\z");

/// The two languages of a `.qmd`'s chunks.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Lang {
    R,
    Python,
}

/// A call that was not replaced.
pub struct Left {
    pub line: usize,
    pub call: String,
    pub why: String,
}

#[derive(Default)]
pub struct Converted {
    pub text: String,
    pub replaced: usize,
    pub left: Vec<Left>,
    /// The languages whose helper is still loaded.
    pub keeps: BTreeSet<Lang>,
}

/// Where the values, figures and tables are, from the project's root.
pub struct Dirs {
    pub values: String,
    pub figures: String,
    pub tables: String,
}

/// Reads a definition put into the `.qmd` (`format_p.R`).
pub type Snippet<'a> = &'a dyn Fn(&str) -> Result<String, String>;

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn text(c: &[char]) -> String {
    c.iter().collect()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn find(c: &[char], what: &[char], from: usize) -> Option<usize> {
    (from..=c.len().checked_sub(what.len())?).find(|&i| c[i..].starts_with(what))
}

fn before_comment(line: &str) -> &str {
    line.split(COMMENT).next().unwrap_or_default().trim_end_matches(is_py_ws)
}

/// R's raw string that starts here (`r"---(`): the length of its opening, and its closing.
fn raw_string(c: &[char]) -> Option<(usize, Vec<char>)> {
    let quote = *c.get(1).filter(|q| matches!(q, '"' | '\''))?;
    let dashes = c[2..].iter().take(37).take_while(|x| **x == '-').count();
    let close = match c.get(2 + dashes).filter(|_| 2 + dashes < 40)? {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        _ => return None,
    };
    let mut end = vec![close];
    end.extend(std::iter::repeat_n('-', dashes));
    end.push(quote);
    Some((3 + dashes, end))
}

/// The code with the inside of its strings blank and its comments as `COMMENT`, of the same length.
pub fn mask(code: &[char], lang: Lang) -> Vec<char> {
    let mut out = code.to_vec();
    let n = code.len();
    let mut blank = |lo: usize, hi: usize, ch: char| {
        for x in &mut out[lo.min(n)..hi.min(n).max(lo.min(n))] {
            if *x != '\n' {
                *x = ch;
            }
        }
    };
    let mut i = 0;
    while i < n {
        let c = code[i];
        if c == '#' {
            let end = find(code, &['\n'], i).unwrap_or(n);
            blank(i, end, COMMENT);
            i = end;
            continue;
        }
        let begins = i == 0 || !(code[i - 1].is_alphanumeric() || matches!(code[i - 1], '.' | '_'));
        if lang == Lang::R
            && matches!(c, 'r' | 'R')
            && begins
            && let Some((opening, close)) = raw_string(&code[i..])
        {
            let end = find(code, &close, i + opening).map_or(n, |e| e + close.len());
            blank(i, end, ' ');
            i = end;
        } else if matches!(c, '"' | '\'') || (c == '`' && lang == Lang::R) {
            let triple = lang == Lang::Python && code[i..].starts_with(&[c; 3]);
            let quote = vec![c; if triple { 3 } else { 1 }];
            let mut k = i + quote.len();
            while k < n {
                if code[k] == '\\' {
                    k += 2;
                } else if code[k..].starts_with(&quote) || (code[k] == '\n' && lang == Lang::Python && !triple) {
                    break;
                } else {
                    k += 1;
                }
            }
            blank(i + quote.len(), k, ' ');
            i = k + quote.len();
        } else {
            i += 1;
        }
    }
    out
}

pub fn mask_text(code: &str, lang: Lang) -> String {
    text(&mask(&chars(code), lang))
}

fn turn(c: char) -> i32 {
    match c {
        '(' | '[' | '{' => 1,
        ')' | ']' | '}' => -1,
        _ => 0,
    }
}

/// Where the bracket opened at `at` is closed.
fn close_of(m: &[char], at: usize) -> Option<usize> {
    let mut depth = 0;
    for (k, c) in m.iter().enumerate().skip(at) {
        depth += turn(*c);
        if depth == 0 && turn(*c) < 0 {
            return Some(k);
        }
    }
    None
}

fn depth(m: &[char]) -> i32 {
    m.iter().map(|c| turn(*c)).sum()
}

type Arg = (Option<String>, usize, usize);

/// The arguments between `lo` and `hi`: a name if it has one, and where the value is.
fn args(m: &[char], lo: usize, hi: usize) -> Vec<Arg> {
    static NAMED: LazyLock<FancyRegex> =
        LazyLock::new(|| FancyRegex::new(r"\A([A-Za-z_.][\w.]*)\s*=(?!=)").unwrap());
    let (mut parts, mut deep, mut start) = (Vec::new(), 0, lo);
    for (k, c) in m.iter().enumerate().take(hi).skip(lo) {
        deep += turn(*c);
        if *c == ',' && deep == 0 {
            parts.push((start, k));
            start = k + 1;
        }
    }
    parts.push((start, hi));
    let empty = |c: char| is_py_ws(c) || c == COMMENT;
    let mut out = Vec::new();
    for (mut a, mut b) in parts {
        // a comment left before the closing bracket would take the bracket with it
        while b > a && empty(m[b - 1]) {
            b -= 1;
        }
        while a < b && empty(m[a]) {
            a += 1;
        }
        if a == b {
            continue;
        }
        let part = text(&m[a..b]);
        out.push(match NAMED.captures(&part).ok().flatten() {
            Some(named) => (Some(named[1].to_string()), a + named[0].chars().count(), b),
            None => (None, a, b),
        });
    }
    out
}

/// Which argument is which; `None` if one is not known.
fn bind(names: &[&'static str], args: &[Arg]) -> Option<Vec<(&'static str, (usize, usize))>> {
    let mut bound: Vec<(&'static str, (usize, usize))> = Vec::new();
    for (name, a, b) in args {
        if let Some(name) = name {
            let known = names.iter().find(|n| *n == name)?;
            bound.retain(|(n, _)| n != known);
            bound.push((known, (*a, *b)));
        }
    }
    let mut free = names.iter().filter(|n| !bound.iter().any(|(b, _)| b == *n)).copied().collect::<Vec<_>>().into_iter();
    for (name, a, b) in args {
        if name.is_none() {
            bound.push((free.next()?, (*a, *b)));
        }
    }
    Some(bound)
}

/// The inside of a text that is one string and no more.
fn literal(s: &str) -> Option<String> {
    let s = py_strip(s);
    let quote = s.chars().next().filter(|q| matches!(q, '"' | '\''))?;
    let inner = s.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains([quote, '\\', '\n'])).then(|| inner.to_string())
}

/// What the replaced calls of a language need before them.
#[derive(Default, Clone)]
struct Needs {
    pathlib: bool,
    pandas: bool,
    snippets: BTreeSet<&'static str>,
    figures: bool,
    tables: bool,
}

struct Chunk<'a> {
    lang: Lang,
    dirs: &'a Dirs,
    /// How many folders up the root is from the `.qmd` (Quarto runs it where it is).
    up: usize,
    res: &'a mut Converted,
    needs: &'a mut Needs,
    line: usize,
    code: Vec<char>,
    m: Vec<char>,
    /// The masks of all the chunks of this language.
    all: &'a str,
    shown_in: &'a str,
}

fn path(lang: Lang, up: usize, needs: &mut Needs, parts: &[&str]) -> String {
    if lang == Lang::R {
        let parts: Vec<String> =
            std::iter::repeat_n("..", up).chain(parts.iter().copied()).map(|p| format!("\"{p}\"")).collect();
        return format!("file.path({})", parts.join(", "));
    }
    needs.pathlib = true;
    let mut out = format!("Path(\"{}\")", vec![".."; up].join("/"));
    for p in parts {
        out += &format!(" / \"{p}\"");
    }
    out
}

impl Chunk<'_> {
    fn path(&mut self, parts: &[&str]) -> String {
        path(self.lang, self.up, self.needs, parts)
    }

    /// A file of the figures or the tables.
    fn made(&mut self, dir: &str, file: &str) -> String {
        let parts: Vec<&str> = dir.split('/').chain([file]).collect();
        self.path(&parts)
    }

    fn slice(&self, at: (usize, usize)) -> String {
        text(&self.code[at.0..at.1])
    }

    fn leave(&mut self, at: usize, end: usize, why: &str) {
        let raw = self.slice((at, end));
        let mut call = raw.split(is_py_ws).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        if call.chars().count() > 60 {
            call = call.chars().take(57).collect::<String>() + "...";
        }
        let line = self.line + self.code[..at].iter().filter(|c| **c == '\n').count();
        self.res.left.push(Left { line, call, why: tr(why, self.shown_in).to_string() });
        self.res.keeps.insert(self.lang);
    }

    // ---- what may stand inside an expression

    fn colours(&self, names: &[&str]) -> String {
        let hex = |n: &str| CUD.iter().find(|(k, _)| *k == n).map_or("", |(_, v)| v);
        if self.lang == Lang::R {
            let parts: Vec<String> = names.iter().map(|n| format!("{n} = \"{}\"", hex(n))).collect();
            return format!("c({})", parts.join(", "));
        }
        format!("[{}]", names.iter().map(|n| format!("\"{}\"", hex(n))).collect::<Vec<_>>().join(", "))
    }

    fn palette(arg: &str) -> Option<Vec<&'static str>> {
        regex!(COUNT, r"\A([0-9]+)L?\z");
        regex!(LISTED, r#"\A(c\(|\[)?\s*(["']\w+["']\s*,?\s*)+[)\]]?\z"#);
        let order: Vec<&'static str> = CUD[..8].iter().map(|(k, _)| *k).collect();
        let arg = py_strip(arg);
        if arg.is_empty() {
            return Some(order);
        }
        if let Some(n) = COUNT.captures(arg) {
            return n[1].parse::<usize>().ok().filter(|n| *n <= order.len()).map(|n| order[..n].to_vec());
        }
        if !LISTED.is_match(arg) {
            return None;
        }
        NAMES.captures_iter(arg).map(|n| CUD.iter().find(|(k, _)| *k == &n[1]).map(|(k, _)| *k)).collect()
    }

    /// The `ov_…` words of the mask between two places.
    fn tokens(&self, lo: usize, hi: usize) -> Vec<(String, usize, usize)> {
        let m = &self.m;
        let mut out = Vec::new();
        let mut i = lo;
        while i + 3 < hi {
            let begins = i == 0 || !(is_word(m[i - 1]) || m[i - 1] == '.');
            if begins && m[i..].starts_with(&['o', 'v', '_']) && is_word(m[i + 3]) {
                let end = (i..hi).find(|&k| !is_word(m[k])).unwrap_or(hi);
                out.push((text(&m[i..end]), i, end));
                i = end;
            } else {
                i += 1;
            }
        }
        out
    }

    /// What replaces a call or a word that stands for a value: the root, a folder, colours.
    fn plain(&mut self, name: &str, inner: Option<&str>, called: bool) -> Option<String> {
        static INPUT: LazyLock<FancyRegex> = LazyLock::new(|| {
            FancyRegex::new(r#"\A\s*(["'])([A-Za-z][\w-]+)\1\s*(?:,\s*(["'])([^"'\\]+)\3\s*)?\z"#).unwrap()
        });
        let r = self.lang == Lang::R;
        match (name, inner) {
            ("ov_root", Some(inner)) if py_strip(inner).is_empty() => {
                if r {
                    return Some(format!("\"{}\"", vec![".."; self.up].join("/")));
                }
                Some(self.path(&[]))
            }
            ("ov_dir", Some(inner)) => {
                let kind = if py_strip(inner).is_empty() { "values".to_string() } else { literal(inner)? };
                let dirs = self.dirs;
                let dir = match kind.as_str() {
                    "values" => &dirs.values,
                    "figures" => &dirs.figures,
                    "tables" => &dirs.tables,
                    _ => return None,
                };
                Some(self.path(&dir.split('/').collect::<Vec<_>>()))
            }
            // the copy of an input is in the package's inputs/<name>/
            ("ov_input", Some(inner)) => {
                let got = INPUT.captures(inner).ok().flatten()?;
                let rest = got.get(4).map_or("", |m| m.as_str());
                let mut parts = vec!["inputs", &got[2]];
                parts.extend(rest.split('/').filter(|x| !x.is_empty()));
                Some(self.path(&parts))
            }
            ("ov_palette", Some(inner)) => Self::palette(inner).map(|names| self.colours(&names)),
            ("ov_cud", _) if !called => {
                let names: Vec<&str> = CUD.iter().map(|(k, _)| *k).collect();
                if r {
                    return Some(self.colours(&names));
                }
                Some(format!("{{{}}}", CUD.map(|(k, v)| format!("\"{k}\": \"{v}\"")).join(", ")))
            }
            ("ov_scale_colour_cud" | "ov_scale_fill_cud", Some(inner)) if r => {
                let kind = if name.contains("colour") { "colour" } else { "fill" };
                let order: Vec<&str> = CUD[..8].iter().map(|(k, _)| *k).collect();
                let rest = if py_strip(inner).is_empty() { String::new() } else { format!(", {inner}") };
                Some(format!("ggplot2::scale_{kind}_manual(values = unname({}){rest})", self.colours(&order)))
            }
            _ => None,
        }
    }

    /// The code between two places with its `ov_…` replaced.
    fn expression(&mut self, lo: usize, hi: usize) -> String {
        let (mut out, mut pos) = (String::new(), lo);
        for (name, a, b) in self.tokens(lo, hi) {
            if a < pos {
                continue;
            }
            let called = self.m.get(b) == Some(&'(');
            let close = if called { close_of(&self.m, b) } else { None };
            let inner = close.map(|c| self.slice((b + 1, c)));
            if let Some(new) = self.plain(&name, inner.as_deref(), called) {
                out += &self.slice((pos, a));
                out += &new;
                pos = close.map_or(b, |c| c + 1);
                self.res.replaced += 1;
                continue;
            }
            let rename = match name.as_str() {
                "ov_pval" => Some("format_p"),
                "ov_tint" => Some("tint"),
                "ov_style" if self.lang == Lang::Python => Some("setup_fonts"),
                _ => None,
            };
            if let Some(new) = rename.filter(|_| called) {
                self.needs.snippets.insert(new);
                out += &self.slice((pos, a));
                out += new;
                pos = b;
                self.res.replaced += 1;
                continue;
            }
            let why = if STATEMENTS.contains(&name.as_str()) {
                "it is part of a larger expression"
            } else {
                "it has no plain equivalent here"
            };
            self.leave(a, close.map_or(b, |c| c + 1), why);
        }
        out + &self.slice((pos, hi))
    }

    // ---- a call that is a statement

    /// Why the call at `a` is not a statement of its own.
    fn not_statement(&self, a: usize) -> Option<&'static str> {
        if a > 0 && self.code[a - 1] != '\n' {
            return Some("it does not start its line");
        }
        if depth(&self.m[..a]) != 0 {
            return Some("it is inside a function or a block");
        }
        let before = text(&self.m[..a]);
        let last = before.split('\n').rev().map(before_comment).find(|s| !s.is_empty())?;
        CONTINUES.iter().any(|c| last.ends_with(c)).then_some("it continues the line before")
    }

    /// What is assigned to `name`, as far as the lines tell; the outermost statements alone.
    fn assignments(&self, name: &str) -> Vec<&str> {
        let all = self.all;
        let re = format!(r"(?m)^{}(?:\s*,\s*\w+)*\s*(?:<-|=(?!=))", regex::escape(name));
        let Ok(re) = FancyRegex::new(&re) else {
            return Vec::new();
        };
        let mut got = Vec::new();
        for hit in re.find_iter(all).map_while(Result::ok) {
            let mut k = hit.end();
            loop {
                let nl = all.get(k..).and_then(|rest| rest.find('\n')).map_or(all.len(), |i| k + i);
                let rhs = &all[hit.end()..nl.max(hit.end())];
                let s = before_comment(rhs);
                let deep: i32 = rhs.chars().map(turn).sum();
                if nl >= all.len() || (deep <= 0 && !CONTINUES.iter().any(|c| s.ends_with(c))) {
                    got.push(rhs);
                    break;
                }
                k = nl + 1;
            }
        }
        got
    }

    fn figure_kind(&self, x: &str) -> Option<&'static str> {
        regex!(CALLED, r"\A([\w.]+)\(");
        regex!(MATPLOTLIB, r"plt\.(figure|subplots)\(|\.figure\b|Figure\(");
        let x = py_strip(x);
        let is_function = |s: &str| R_FUNCTION.is_match(s.trim_start_matches(is_py_ws));
        if self.lang == Lang::R {
            if R_FUNCTION.is_match(x) {
                return Some("function");
            }
            if mask_text(x, Lang::R).contains("ggplot(") {
                return Some("ggplot");
            }
            // a function of one's own that gives a ggplot
            if let Some(called) = CALLED.captures(x) {
                let made = self.assignments(&called[1]);
                return made.iter().any(|s| s.contains("function") && s.contains("ggplot(")).then_some("ggplot");
            }
            let rhs = self.assignments(x);
            if rhs.iter().any(|s| is_function(s)) {
                return Some("function");
            }
            return rhs.iter().any(|s| s.contains("ggplot(")).then_some("ggplot");
        }
        let defined = Regex::new(&format!(r"(?m)^def {}\(", regex::escape(x))).ok()?;
        if defined.is_match(self.all) {
            return Some("function");
        }
        let rhs = self.assignments(x);
        if rhs.iter().any(|s| s.contains("ggplot(")) {
            return Some("plotnine");
        }
        rhs.iter().any(|s| MATPLOTLIB.is_match(s)).then_some("matplotlib")
    }

    /// The replacement of the statement from `a` to its closing bracket, or `None` (listed as left).
    fn statement(&mut self, name: &str, a: usize, close: usize) -> Option<String> {
        let end = close + 1;
        let open = (a..close).find(|&k| self.m[k] == '(')?;
        let args = args(&self.m, open + 1, close);
        if name == "ov_values" {
            if args.is_empty() || args.iter().any(|(k, _, _)| k.is_none()) {
                self.leave(a, end, "its values have no names");
                return None;
            }
            let (mut lines, mut prev) = (Vec::new(), open + 1);
            for (k, x, y) in args {
                // the comments between the values are for the reader
                let (raw, ml) = (self.slice((prev, x)), text(&self.m[prev..x]));
                for (raw, ml) in raw.split('\n').zip(ml.split('\n')) {
                    if let Some(at) = ml.chars().position(|c| c == COMMENT) {
                        lines.push(raw.chars().skip(at).collect());
                    }
                }
                let value = self.expression(x, y);
                lines.push(self.show(&k.unwrap_or_default(), &value, None));
                prev = y;
            }
            return Some(lines.join("\n"));
        }
        let names: &[&'static str] = match name {
            "ov_value" => &["name", "x", "fmt", "note"],
            "ov_figure" => &["x", "name", "width", "height", "dpi", "formats"],
            _ => &["x", "name", "notes", "align", "digits", "formats", "groups", "indent", "size"],
        };
        let unknown = "it has an argument Octavo does not know";
        let Some(bound) = bind(names, &args) else {
            self.leave(a, end, unknown);
            return None;
        };
        let at = |k: &str| bound.iter().find(|(n, _)| *n == k).map(|(_, at)| *at);
        let Some(label) = at("name").and_then(|at| literal(&self.slice(at))) else {
            self.leave(a, end, "its name is not written as a string");
            return None;
        };
        let Some(x) = at("x") else {
            self.leave(a, end, unknown);
            return None;
        };
        let note = |c: &Self, k: &str| at(k).and_then(|at| literal(&c.slice(at))).filter(|n| !n.is_empty());
        let done = match name {
            "ov_value" => {
                let mut fmt = None;
                if let Some(at) = at("fmt") {
                    let raw = self.slice(at);
                    fmt = literal(&raw);
                    if fmt.is_none() && !matches!(py_strip(&raw), "NULL" | "None") {
                        self.leave(a, end, "its format is not written as a string");
                        return None;
                    }
                }
                let value = self.expression(x.0, x.1);
                let line = self.show(&label, &value, fmt.as_deref());
                note(self, "note").map(|n| format!("# {n}\n")).unwrap_or_default() + &line
            }
            "ov_figure" => {
                let x = self.expression(x.0, x.1);
                self.figure((a, end), &label, py_strip(&x), &at)?
            }
            _ => {
                let raw = py_strip(&self.slice(x)).to_string();
                let mut ready = literal(&raw).is_some() || READY_MADE.is_match(&raw);
                if DOTTED.is_match(&raw) {
                    ready = ready || self.assignments(&raw).iter().any(|s| READY_MADE.is_match(s));
                }
                if ready {
                    self.leave(a, end, "it may be a ready-made table, not a data frame");
                    return None;
                }
                let x = self.expression(x.0, x.1);
                let x = py_strip(&x);
                self.needs.tables = true;
                let path = self.made(&self.dirs.tables, &format!("{label}.csv"));
                let head = note(self, "notes").map(|n| format!("# {n}\n")).unwrap_or_default();
                if self.lang == Lang::R {
                    format!("{head}write.csv({x}, {path}, row.names = FALSE)")
                } else {
                    self.needs.pandas = true;
                    format!("{head}pd.DataFrame({x}).to_csv({path}, index=False)")
                }
            }
        };
        Some(done)
    }

    fn show(&self, label: &str, value: &str, fmt: Option<&str>) -> String {
        regex!(DIGITS, r"\A\.\d+f\z");
        let value = py_strip(value);
        let fmt = fmt.filter(|f| !f.is_empty());
        if self.lang == Lang::R {
            let shown = match fmt.filter(|f| DIGITS.is_match(f)) {
                Some(f) => format!("sprintf(\"%{f}\", {value})"),
                None => format!("format({value})"),
            };
            return format!("cat(\"{label}:\", {shown}, \"\\n\")");
        }
        match fmt {
            Some(f) => format!("print(\"{label}:\", format({value}, \"{f}\"))"),
            None => format!("print(\"{label}:\", {value})"),
        }
    }

    fn figure(
        &mut self,
        call: (usize, usize),
        label: &str,
        x: &str,
        at: &dyn Fn(&str) -> Option<(usize, usize)>,
    ) -> Option<String> {
        regex!(FORMATS, r#"\A\s*(c\(|\(|\[)?\s*(["']\w+["']\s*,?\s*)+[)\]]?\s*\z"#);
        let Some(kind) = self.figure_kind(x) else {
            self.leave(call.0, call.1, "it cannot tell what kind of figure this is");
            return None;
        };
        let formats = match at("formats").map(|at| self.slice(at)) {
            None => vec!["pdf".to_string(), "png".to_string()],
            Some(raw) if FORMATS.is_match(&raw) => NAMES.captures_iter(&raw).map(|m| m[1].to_string()).collect(),
            Some(_) => {
                self.leave(call.0, call.1, "its formats are not written out");
                return None;
            }
        };
        let mut size = |k: &str| at(k).map(|(a, b)| py_strip(&self.expression(a, b)).to_string());
        let (width, height, dpi) = (size("width"), size("height"), size("dpi"));
        let both = width.is_some() == height.is_some();
        let sized = width.is_some();
        let w = width.unwrap_or_else(|| "6".into());
        let h = height.unwrap_or_else(|| "4".into());
        let dpi = dpi.unwrap_or_else(|| "300".into());
        self.needs.figures = true;
        let dir = &self.dirs.figures;
        let mut lines = Vec::new();
        if self.lang == Lang::R && kind == "function" {
            let drawn = if DOTTED.is_match(x) { format!("{x}()") } else { format!("({x})()") };
            for f in &formats {
                let path = self.made(dir, &format!("{label}.{f}"));
                lines.push(match f.as_str() {
                    // the device octavo.R picks: on macOS, CRAN's cairo makes no file without XQuartz,
                    // so the system's quartz writes the PDF there
                    "pdf" => format!(
                        "if (Sys.info()[[\"sysname\"]] == \"Darwin\") quartz(file = {path}, type = \"pdf\", width = {w}, height = {h}) else if (capabilities(\"cairo\")) cairo_pdf({path}, width = {w}, height = {h}) else pdf({path}, width = {w}, height = {h})"
                    ),
                    "png" => format!("png({path}, width = {w}, height = {h}, units = \"in\", res = {dpi})"),
                    _ => {
                        self.leave(call.0, call.1, "its formats are not written out");
                        return None;
                    }
                });
                lines.push(drawn.clone());
                lines.push("invisible(dev.off())".into());
            }
            return Some(lines.join("\n"));
        }
        if self.lang == Lang::R {
            for f in &formats {
                let extra = if f == "pdf" {
                    ", device = if (capabilities(\"cairo\")) cairo_pdf else \"pdf\"".to_string()
                } else {
                    format!(", dpi = {dpi}")
                };
                let path = self.made(dir, &format!("{label}.{f}"));
                lines.push(format!("ggplot2::ggsave({path}, plot = {x}, width = {w}, height = {h}{extra})"));
            }
            return Some(lines.join("\n"));
        }
        self.needs.snippets.insert("setup_fonts");
        lines.push("setup_fonts()".to_string());
        match kind {
            "function" => {
                lines.push("import matplotlib.pyplot as plt".into());
                lines.push(format!("drawn = plt.figure(figsize=({w}, {h}))"));
                lines.push(format!("{x}()"));
                for f in &formats {
                    let path = self.made(dir, &format!("{label}.{f}"));
                    lines.push(format!("drawn.savefig({path}, dpi={dpi}, format=\"{f}\")"));
                }
                lines.push("plt.close(drawn)".into());
            }
            "plotnine" => {
                for f in &formats {
                    let path = self.made(dir, &format!("{label}.{f}"));
                    lines.push(format!("{x}.save(str({path}), width={w}, height={h}, dpi={dpi}, verbose=False)"));
                }
            }
            _ => {
                if !both {
                    self.leave(call.0, call.1, "only one of width and height is given");
                    return None;
                }
                if sized {
                    lines.push(format!("{x}.set_size_inches({w}, {h})"));
                }
                for f in &formats {
                    let path = self.made(dir, &format!("{label}.{f}"));
                    lines.push(format!("{x}.savefig({path}, dpi={dpi}, format=\"{f}\")"));
                }
            }
        }
        Some(lines.join("\n"))
    }

    fn rewrite(&mut self) -> String {
        let (mut out, mut pos) = (String::new(), 0);
        for (name, a, b) in self.tokens(0, self.m.len()) {
            if a < pos || !STATEMENTS.contains(&name.as_str()) || self.m.get(b) != Some(&'(') {
                continue;
            }
            let Some(close) = close_of(&self.m, b) else {
                continue;
            };
            let rest = text(&self.m[close + 1..]);
            let mut rest = rest.split('\n');
            let ends = py_strip(before_comment(rest.next().unwrap_or_default())).is_empty();
            let next = rest.find(|l| !py_strip(before_comment(l)).is_empty()).unwrap_or_default();
            let goes_on = (!ends || LEADS.is_match(next)).then_some("it continues on the line after");
            if let Some(why) = self.not_statement(a).or(goes_on) {
                self.leave(a, close + 1, why);
                out += &self.expression(pos, a);
                out += &self.slice((a, close + 1));
            } else if let Some(new) = self.statement(&name, a, close) {
                out += &self.expression(pos, a);
                out += &new;
                self.res.replaced += 1;
            } else {
                out += &self.expression(pos, a);
                out += &self.slice((a, close + 1));
            }
            pos = close + 1;
        }
        out + &self.expression(pos, self.code.len())
    }
}

/// The comments that speak of Octavo taken out (`#|` lines are the chunk's options and stay).
fn clean_comments(code: &str, lang: Lang) -> String {
    regex!(OURS, r"octavo|OCTAVO|\bov_\w+");
    let masked = mask_text(code, lang);
    let mut out = Vec::new();
    for (raw, ml) in code.split('\n').zip(masked.split('\n')) {
        let at = ml.chars().position(|c| c == COMMENT);
        let split = |at: usize| raw.char_indices().nth(at).map_or(raw.len(), |(i, _)| i);
        match at.map(|at| raw.split_at(split(at))) {
            Some((code, comment)) if !comment.starts_with("#|") && OURS.is_match(comment) => {
                if !py_strip(code).is_empty() {
                    out.push(code.trim_end_matches(is_py_ws));
                }
            }
            _ => out.push(raw),
        }
    }
    out.join("\n")
}

/// Whether the line does no more than load the helper.
fn loads_helper(line: &str, lang: Lang) -> bool {
    regex!(R, r#"\A\s*(source\(.*octavo\.R.*\)|\w+\s*(<-|=)\s*Sys\.getenv\(["']OCTAVO_ROOT["'].*\))\s*(#.*)?\z"#);
    regex!(
        PYTHON,
        r#"\A\s*(from\s+octavo_helper\s+import\b|import\s+octavo_helper\b|\w+\s*=\s*os\.environ\.get\(["']OCTAVO_ROOT["']\)|sys\.path\.insert\(.*\broot\b)"#
    );
    if lang == Lang::R { R.is_match(line) } else { PYTHON.is_match(line) }
}

fn setup_lines(lang: Lang, needs: &Needs, dirs: &Dirs, up: usize, snippet: Snippet) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    if needs.pathlib {
        lines.push("from pathlib import Path".to_string());
    }
    if needs.pandas {
        lines.push("import pandas as pd".into());
    }
    for dir in [(needs.figures, &dirs.figures), (needs.tables, &dirs.tables)].into_iter().filter(|d| d.0).map(|d| d.1) {
        let p = path(lang, up, &mut Needs::default(), &dir.split('/').collect::<Vec<_>>());
        lines.push(match lang {
            Lang::R => format!("dir.create({p}, recursive = TRUE, showWarnings = FALSE)"),
            Lang::Python => format!("({p}).mkdir(parents=True, exist_ok=True)"),
        });
    }
    let ext = if lang == Lang::R { "R" } else { "py" };
    for name in &needs.snippets {
        lines.push(snippet(&format!("{name}.{ext}"))?.trim_end_matches('\n').to_string());
    }
    Ok(lines)
}

/// A `.qmd` in pieces.
pub enum Part<'a> {
    Prose(Vec<&'a str>),
    Chunk { lang: Lang, opening: &'a str, lines: Vec<&'a str>, closing: &'a str, line: usize },
}

pub fn split(text: &str) -> Vec<Part<'_>> {
    let lines: Vec<&str> = text.split('\n').collect();
    let (mut parts, mut prose) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < lines.len() {
        if let Some(m) = OPENING.captures(lines[i])
            && let Some(end) = (i + 1..lines.len()).find(|&k| lines[k].trim_end_matches(is_py_ws) == &m[1])
        {
            if !prose.is_empty() {
                parts.push(Part::Prose(std::mem::take(&mut prose)));
            }
            let lang = if &m[2] == "r" { Lang::R } else { Lang::Python };
            let body = lines[i + 1..end].to_vec();
            parts.push(Part::Chunk { lang, opening: lines[i], lines: body, closing: lines[end], line: i + 2 });
            i = end + 1;
            continue;
        }
        prose.push(lines[i]);
        i += 1;
    }
    parts.push(Part::Prose(prose));
    parts
}

/// Octavo's marks, the comments that speak of it and the front matter's `octavo:` taken out.
fn clean_prose(prose: &str, first: bool) -> String {
    regex!(FRONT, r"(?m)^octavo:.*\n(?:[ \t]+.*\n)*");
    let mut out = String::new();
    let mut rest = prose;
    while let Some(at) = rest.find("<!--") {
        let Some(end) = rest[at + 4..].find("-->").map(|e| at + 4 + e) else {
            break;
        };
        if rest[at + 4..end].to_lowercase().contains("octavo") {
            out += &rest[..at];
            rest = &rest[end + 3..];
            for _ in 0..2 {
                rest = rest.strip_prefix('\n').unwrap_or(rest);
            }
        } else {
            out += &rest[..end + 3];
            rest = &rest[end + 3..];
        }
    }
    out += rest;
    if first
        && out.starts_with("---\n")
        && let Some(end) = out[3..].find("\n---").map(|e| e + 3)
    {
        return FRONT.replace_all(&out[..end + 1], "").into_owned() + &out[end + 1..];
    }
    out
}

/// Rewrite a `.qmd`. `up`: how many folders the project's root is above the `.qmd`'s. `shown_in`: the
/// language of the reasons in `left`.
pub fn convert(qmd: &str, dirs: &Dirs, up: usize, snippet: Snippet, shown_in: &str) -> Result<Converted, String> {
    regex!(INLINE, r"`(?:r|\{r\}|\{python\})\s[^`]*\bov_\w+[^`]*`");
    enum Piece {
        Prose(String),
        Chunk { lang: Lang, opening: String, code: String, closing: String },
    }
    const LANGS: [Lang; 2] = [Lang::R, Lang::Python];
    let mut res = Converted::default();
    let parts = split(qmd);
    let mut needs = [Needs::default(), Needs::default()];
    let which = |lang: Lang| usize::from(lang == Lang::Python);
    let masks = LANGS.map(|of| {
        let chunks = parts.iter().filter_map(|p| match p {
            Part::Chunk { lang, lines, .. } if *lang == of => Some(mask_text(&lines.join("\n"), of)),
            _ => None,
        });
        chunks.collect::<Vec<_>>().join("\n")
    });

    let mut pieces = Vec::new();
    for part in &parts {
        match part {
            Part::Prose(lines) => {
                let prose = lines.join("\n");
                for hit in INLINE.find_iter(&prose).map(|h| h.as_str()) {
                    let line = qmd.find(hit).map_or(0, |at| qmd[..at].matches('\n').count()) + 1;
                    let why = tr("it is inline code in the prose", shown_in).to_string();
                    res.left.push(Left { line, call: hit.to_string(), why });
                    res.keeps.insert(if hit.contains("python") { Lang::Python } else { Lang::R });
                }
                pieces.push(Piece::Prose(prose));
            }
            Part::Chunk { lang, opening, lines, closing, line } => {
                let code = chars(&lines.join("\n"));
                let m = mask(&code, *lang);
                let needs = &mut needs[which(*lang)];
                let all = &masks[which(*lang)];
                let mut chunk =
                    Chunk { lang: *lang, dirs, up, res: &mut res, needs, line: *line, code, m, all, shown_in };
                let code = chunk.rewrite();
                pieces.push(Piece::Chunk { lang: *lang, opening: opening.to_string(), code, closing: closing.to_string() });
            }
        }
    }

    // Where a language has no ov_ left, the loading of its helper goes, and what the new code needs
    // comes in its place
    let mut placed: BTreeSet<Lang> = BTreeSet::new();
    for (i, piece) in pieces.iter_mut().enumerate() {
        match piece {
            Piece::Prose(prose) => *prose = clean_prose(prose, i == 0),
            Piece::Chunk { lang, code, .. } => {
                let mut lines: Vec<String> = code.split('\n').map(str::to_string).collect();
                let setup = setup_lines(*lang, &needs[which(*lang)], dirs, up, snippet)?;
                if let Some(mut at) = lines.iter().position(|l| loads_helper(l, *lang)) {
                    if res.keeps.contains(lang) {
                        at += 1;
                    } else {
                        lines.retain(|l| !loads_helper(l, *lang));
                    }
                    if !setup.is_empty() && placed.insert(*lang) {
                        lines.splice(at..at, setup);
                    }
                }
                *code = lines.join("\n");
            }
        }
    }
    // A language whose loading was not found: at the head of its first chunk
    for of in LANGS {
        let setup = setup_lines(of, &needs[which(of)], dirs, up, snippet)?;
        if placed.contains(&of) || setup.is_empty() {
            continue;
        }
        let first = pieces.iter_mut().find_map(|p| match p {
            Piece::Chunk { lang, code, .. } if *lang == of => Some(code),
            _ => None,
        });
        if let Some(code) = first {
            let mut lines: Vec<String> = code.split('\n').map(str::to_string).collect();
            let at = lines.iter().take_while(|l| l.starts_with("#|")).count();
            lines.splice(at..at, setup);
            *code = lines.join("\n");
        }
    }

    // os / sys imported for the loading alone go too
    regex!(OS_SYS, r"\b(os|sys)\.");
    let python = pieces.iter().filter_map(|p| match p {
        Piece::Chunk { lang: Lang::Python, code, .. } => Some(mask_text(code, Lang::Python)),
        _ => None,
    });
    let imports_used = OS_SYS.is_match(&python.collect::<Vec<_>>().join("\n"));
    let mut done = Vec::new();
    for piece in pieces {
        let (lang, opening, mut code, closing) = match piece {
            Piece::Prose(prose) => {
                done.push(prose);
                continue;
            }
            Piece::Chunk { lang, opening, code, closing } => (lang, opening, code, closing),
        };
        if lang == Lang::Python && !res.keeps.contains(&lang) && !imports_used {
            code = code.split('\n').filter(|l| !PLAIN_IMPORT.is_match(l)).collect::<Vec<_>>().join("\n");
        }
        if !res.keeps.contains(&lang) {
            code = clean_comments(&code, lang);
            if let Some(hit) = HELPER_NAMED.find(&code) {
                let why = tr("the helper is loaded in a way Octavo does not recognise", shown_in).to_string();
                res.left.push(Left { line: 0, call: hit.as_str().to_string(), why });
                res.keeps.insert(lang);
            }
        }
        // a chunk that only loaded the helper goes whole
        if code.split('\n').any(|l| !py_strip(l).is_empty() && !l.starts_with("#|")) {
            done.push(format!("{opening}\n{code}\n{closing}"));
        }
    }
    res.text = done.join("\n");
    res.left.sort_by_key(|l| l.line);
    Ok(res)
}

/// Whether an `.R` or `.py` file leans on the helper, as far as its words tell.
pub fn uses_helper(text: &str) -> bool {
    ANY_TOKEN.is_match(text) || HELPER_NAMED.is_match(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
    }

    fn dirs() -> Dirs {
        Dirs {
            values: "assets/values".into(),
            figures: "assets/figures".into(),
            tables: "assets/tables".into(),
        }
    }

    fn read_snippet(name: &str) -> Result<String, String> {
        let p = repo_root().join("templates/replication/standalone").join(name);
        std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))
    }

    fn conv(code: &str, lang: &str, up: usize) -> Converted {
        let qmd = format!("---\ntitle: t\n---\n\n```{{{lang}}}\n{code}\n```\n");
        convert(&qmd, &dirs(), up, &read_snippet, "en").unwrap()
    }

    #[test]
    fn the_plain_calls_are_replaced_and_the_helper_is_not_loaded() {
        let r = conv(
            "source(if (file.exists(\"octavo.R\")) \"octavo.R\" else file.path(\"analysis\", \"octavo.R\"))\n\
             d <- read.csv(file.path(ov_root(), \"data\", \"x.csv\"))\n\
             ov_value(\"n_obs\", nrow(d))\n\
             p <- ggplot(d) + geom_line()\n\
             ov_figure(p, \"trend\", width = 5)\n\
             ov_table(d, \"summary\", digits = 2)",
            "r",
            1,
        );
        assert!(r.left.is_empty());
        assert!(r.keeps.is_empty());
        assert!(!ANY_TOKEN.is_match(&r.text) && !r.text.contains("octavo"));
        assert!(r.text.contains("file.path(\"..\", \"data\", \"x.csv\")"));
        assert!(r.text.contains("cat(\"n_obs:\", format(nrow(d)), \"\\n\")"));
        assert!(r.text.contains("ggplot2::ggsave(file.path(\"..\", \"assets\", \"figures\", \"trend.png\"), plot = p, width = 5"));
        assert!(r.text.contains("write.csv(d, file.path(\"..\", \"assets\", \"tables\", \"summary.csv\"), row.names = FALSE)"));
        assert!(r.text.contains("dir.create(file.path(\"..\", \"assets\", \"figures\")"));
    }

    #[test]
    fn what_it_cannot_be_sure_of_is_listed_and_keeps_the_helper() {
        let cases = [
            "ov_figure(p, paste0(\"fig\", i))",
            "for (i in 1:3) {\n  ov_value(\"x\", i)\n}",
            "x <- ov_value(\"a\", 1)",
            "d |>\n  ov_table(\"t\")",
            "ov_figure(mystery, \"trend\")",
            "ov_table(list(tex = \"x\"), \"t\")",
            "ov_device(\"a.pdf\", \"pdf\", 1, 1, 1)",
        ];
        for code in cases {
            let r = conv(&format!("source(\"octavo.R\")\n{code}"), "r", 1);
            assert!(!r.left.is_empty(), "{code}");
            assert_eq!(r.keeps, BTreeSet::from([Lang::R]), "{code}");
            assert!(r.text.contains("source(\"octavo.R\")"), "{code}");
            assert!(r.left[0].line > 0, "{code}");
        }
    }

    #[test]
    fn strings_and_comments_are_not_calls() {
        let r = conv("source(\"octavo.R\")\nx <- \"ov_value(1)\"\ny <- 2  # see ov_table\nz <- oecd_gov_x", "r", 1);
        assert!(r.left.is_empty());
        assert!(r.keeps.is_empty());
        assert!(r.text.contains("x <- \"ov_value(1)\""));
        assert!(r.text.contains("y <- 2\n"));
        assert!(r.text.contains("z <- oecd_gov_x"));
    }

    #[test]
    fn a_comment_between_values_stays_out_of_the_call() {
        let r = conv("ov_values(\n  a = 1, # first\n  # the second\n  b = 2 # last\n)", "r", 1);
        assert!(r.left.is_empty());
        assert!(r.text.contains("cat(\"a:\", format(1), \"\\n\")"));
        assert!(r.text.contains("# the second\ncat(\"b:\", format(2), \"\\n\")"));
    }

    #[test]
    fn a_figure_drawn_by_a_function() {
        let r = conv("f <- function() {\n  plot(1)\n}\nov_figure(f, \"a\", formats = \"png\")", "r", 1);
        assert!(r.left.is_empty());
        assert!(r.text.contains(
            "png(file.path(\"..\", \"assets\", \"figures\", \"a.png\"), width = 6, height = 4, units = \"in\", res = 300)\nf()\ninvisible(dev.off())"
        ));
    }

    #[test]
    fn a_function_that_returns_a_ggplot() {
        let r = conv("g <- function(x) {\n  ggplot(x) + geom_line()\n}\nov_figure(g(1), \"a\")", "r", 1);
        assert!(r.left.is_empty());
        assert!(r.text.contains("plot = g(1)"));
    }

    #[test]
    fn python_calls_are_replaced() {
        let r = conv(
            "import os, sys\nroot = os.environ.get(\"OCTAVO_ROOT\")\n\
             sys.path.insert(0, os.path.join(root, \"analysis\") if root else \".\")\n\
             from octavo_helper import *\nov_style()\n\
             fig, ax = plt.subplots()\nov_value(\"n\", len(d), fmt=\".2f\")\n\
             ov_figure(fig, \"trend\", formats=(\"png\",))\nov_table(df, \"s\")\n\
             p = ov_pval(0.5)\nd = ov_root() / \"data\"",
            "python",
            1,
        );
        assert!(r.left.is_empty());
        assert!(r.keeps.is_empty());
        assert!(!ANY_TOKEN.is_match(&r.text));
        assert!(!r.text.contains("octavo") && !r.text.contains("OCTAVO") && !r.text.contains("import os"));
        assert!(r.text.contains("print(\"n:\", format(len(d), \".2f\"))"));
        assert!(r.text.contains("fig.savefig(Path(\"..\") / \"assets\" / \"figures\" / \"trend.png\", dpi=300, format=\"png\")"));
        assert!(r.text.contains("pd.DataFrame(df).to_csv(Path(\"..\") / \"assets\" / \"tables\" / \"s.csv\", index=False)"));
        assert!(r.text.contains("from pathlib import Path"));
        assert!(r.text.contains("import pandas as pd"));
        assert!(r.text.contains("def format_p("));
        assert!(r.text.contains("def setup_fonts("));
    }

    #[test]
    fn the_path_follows_the_depth_of_the_qmd() {
        let r = conv("x <- file.path(ov_root(), \"data\")", "r", 2);
        assert!(r.text.contains("file.path(\"../..\", \"data\")"));
    }

    #[test]
    fn octavo_marks_leave_the_prose_and_the_front_matter() {
        let qmd = "---\ntitle: t\noctavo:\n  manual: true\nlang: ja\n---\n\n\
                   <!-- octavo:example x -->\n\nBody <!-- keep -->\n\n```{r}\nx <- 1\n```\n";
        let r = convert(qmd, &dirs(), 1, &read_snippet, "en").unwrap();
        assert_eq!(r.text.matches("octavo").count(), 0);
        assert!(r.text.contains("lang: ja"));
        assert!(r.text.contains("<!-- keep -->"));
    }

    #[test]
    fn inline_code_is_listed() {
        let qmd = "Value `r ov_pval(p)` here.\n\n```{r}\nsource(\"octavo.R\")\n```\n";
        let r = convert(qmd, &dirs(), 1, &read_snippet, "en").unwrap();
        assert_eq!(r.keeps, BTreeSet::from([Lang::R]));
        assert_eq!(r.left[0].line, 1);
    }

    #[test]
    fn the_colours_match_both_helpers() {
        let base = repo_root().join("templates/analysis");
        let py = std::fs::read_to_string(base.join("python/analysis/octavo_helper.py")).unwrap();
        let r = std::fs::read_to_string(base.join("common/analysis/octavo.R")).unwrap();
        for (name, colour) in CUD {
            assert!(py.contains(&format!("'{name}': '{colour}'")), "{name}");
            assert!(r.contains(&format!("{name} = \"{colour}\"")), "{name}");
        }
        let order = format!("({})", CUD[..8].iter().map(|(n, _)| format!("'{n}'")).collect::<Vec<_>>().join(", "));
        assert!(py.contains(&order), "{order}");
    }

    #[test]
    fn standalone_reads_the_copy_by_a_plain_path() {
        let empty = |_: &str| Ok(String::new());
        let r = convert(
            "---\ntitle: t\n---\n\n```{r}\nd <- read.csv(ov_input(\"prep\", \"data/derived/panel.csv\"))\n```\n",
            &dirs(),
            1,
            &empty,
            "en",
        )
        .unwrap();
        assert!(r.text.contains("read.csv(file.path(\"..\", \"inputs\", \"prep\", \"data\", \"derived\", \"panel.csv\"))"));
        let py = convert(
            "---\ntitle: t\n---\n\n```{python}\nd = pd.read_csv(ov_input(\"prep\", \"x.csv\"))\n```\n",
            &dirs(),
            1,
            &empty,
            "en",
        )
        .unwrap();
        assert!(py.text.contains("Path(\"..\") / \"inputs\" / \"prep\" / \"x.csv\""));
        let dyn_call = convert(
            "---\ntitle: t\n---\n\n```{r}\nd <- read.csv(ov_input(which, \"x.csv\"))\n```\n",
            &dirs(),
            1,
            &empty,
            "en",
        )
        .unwrap();
        assert!(dyn_call.text.contains("ov_input(which, \"x.csv\")"));
    }
}
