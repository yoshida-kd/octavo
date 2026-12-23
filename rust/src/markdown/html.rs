//! HTML block tags in the text. pandoc reads what is between them as Markdown, keeps `<div>` as a
//! div, and writes nothing for the others in Typst. Here each such tag is put on a line of its own,
//! marked, before the blocks are read (`blocks.rs`), so a paragraph ends where pandoc ends it.

use super::ast::Attr;
use super::entities;

/// Begins a line that holds one block tag (after its indentation).
pub const TAG: char = '\u{E010}';
/// Follows `TAG` when text came before the tag on its line.
pub const GLUED: char = '\u{E011}';

const TAGS: &[&str] = &[
    "address", "article", "aside", "blockquote", "body", "button", "canvas", "caption", "center",
    "col", "colgroup", "dd", "details", "dialog", "dir", "div", "dl", "dt", "embed", "fieldset",
    "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "head", "header",
    "hgroup", "hr", "html", "iframe", "legend", "li", "link", "main", "map", "menu", "meta", "nav",
    "noscript", "object", "ol", "optgroup", "option", "output", "p", "pre", "progress", "script",
    "section", "style", "summary", "table", "tbody", "td", "template", "textarea", "tfoot", "th",
    "thead", "tr", "ul", "video",
];
/// Kept as written up to their closing tag (so nothing of them is written).
const VERBATIM: &[&str] = &["pre", "script", "style", "textarea"];

/// The name of the block tag at the start of `c` (`<name` or `</name`), lower case.
fn tag_name(c: &[char]) -> Option<(String, bool)> {
    let close = c.get(1) == Some(&'/');
    let from = if close { 2 } else { 1 };
    let name: String =
        c.get(from..)?.iter().take_while(|x| x.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let after = c.get(from + name.len());
    (TAGS.contains(&name.as_str()) && after.is_none_or(|&x| x == '>' || x == '/' || x.is_whitespace()))
        .then_some((name, close))
}

/// The index after the `>` ending the tag at the start of `c` (one inside quotes does not).
fn tag_end(c: &[char]) -> Option<usize> {
    let mut quote = None;
    for (i, &x) in c.iter().enumerate() {
        match quote {
            Some(q) if x == q => quote = None,
            Some(_) => {}
            None if x == '"' || x == '\'' => quote = Some(x),
            None if x == '>' => return Some(i + 1),
            None => {}
        }
    }
    None
}

fn find(c: &[char], from: usize, what: &str) -> Option<usize> {
    let w: Vec<char> = what.chars().collect();
    (from..(c.len() + 1).saturating_sub(w.len()))
        .find(|&i| c[i..i + w.len()].iter().zip(&w).all(|(a, b)| a.eq_ignore_ascii_case(b)))
}

/// Whether the text holds a block tag at all (most manuscripts hold none).
pub fn present(text: &str) -> bool {
    text.match_indices('<').any(|(i, _)| {
        let c: Vec<char> = text[i..].chars().take(16).collect();
        tag_name(&c).is_some()
    })
}

/// `text` with each block tag on a marked line of its own. Err: a tag where this does not know what
/// pandoc makes of it.
pub fn split(text: &str) -> Result<String, String> {
    let c: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 64);
    let mut i = 0;
    while i < c.len() {
        // a line at a time; a fenced code block is copied whole
        let eol = |i: usize| c[i..].iter().position(|&x| x == '\n').map_or(c.len(), |n| i + n);
        let end = eol(i);
        let line: String = c[i..end].iter().collect();
        let t = line.trim_start();
        let mark = t.chars().next().filter(|x| matches!(x, '`' | '~'));
        let n = mark.map_or(0, |m| t.chars().take_while(|&x| x == m).count());
        if n >= 3
            && let Some(m) = mark
            && !(m == '`' && t[n..].contains('`'))
        {
            let mut j = end + 1;
            let mut close = None;
            while j < c.len() {
                let e = eol(j);
                let l: String = c[j..e].iter().collect();
                let l = l.trim();
                if l.len() >= n && l.chars().all(|x| x == m) {
                    close = Some(e);
                    break;
                }
                j = e + 1;
            }
            if let Some(e) = close {
                out.extend(&c[i..e]);
                if e < c.len() {
                    out.push('\n');
                }
                i = e + 1;
                continue;
            }
        }
        i = split_line(&c, i, &mut out)?;
    }
    Ok(out)
}

/// One line from `i` (more when a comment, a code span, a tag or a verbatim element goes on):
/// the start of the next.
fn split_line(c: &[char], start: usize, out: &mut String) -> Result<usize, String> {
    let mut i = start;
    let indent = c[i..].iter().take_while(|&&x| x == ' ').count();
    let pad = " ".repeat(indent);
    let mut text = String::new();
    let mut split = false;
    let refuse = |why: &str| Err(format!("an HTML block tag {why}"));
    while i < c.len() && c[i] != '\n' {
        match c[i] {
            '\\' if i + 1 < c.len() && c[i + 1] != '\n' => {
                text.extend(&c[i..i + 2]);
                i += 2;
            }
            '`' => {
                // a code span, up to the same run of backticks in the paragraph
                let n = c[i..].iter().take_while(|&&x| x == '`').count();
                let mut j = i + n;
                let mut end = None;
                while j < c.len() && !(c[j] == '\n' && c.get(j + 1) == Some(&'\n')) {
                    if c[j] == '`' {
                        let k = c[j..].iter().take_while(|&&x| x == '`').count();
                        if k == n {
                            end = Some(j + k);
                            break;
                        }
                        j += k;
                    } else {
                        j += 1;
                    }
                }
                let j = end.unwrap_or(i + n);
                text.extend(&c[i..j]);
                i = j;
            }
            '<' if c[i..].starts_with(&['<', '!', '-', '-']) => {
                let j = find(c, i, "-->").map_or(i + 4, |j| j + 3);
                text.extend(&c[i..j]);
                i = j;
            }
            '<' => {
                let Some((name, close)) = tag_name(&c[i..(i + 16).min(c.len())]) else {
                    text.push('<');
                    i += 1;
                    continue;
                };
                let Some(mut j) = tag_end(&c[i..]).map(|n| i + n) else {
                    return refuse("that does not end");
                };
                let tag: String = c[i..j].iter().map(|&x| if x == '\n' { ' ' } else { x }).collect();
                if tag[1..].contains('<') {
                    return refuse("that does not end");
                }
                let before = text.trim();
                if indent >= 4 && !split && before.is_empty() {
                    return refuse("in an indented line");
                }
                if !before.is_empty() && special(before) {
                    return refuse("inside a list, a quotation, a table or a heading");
                }
                if VERBATIM.contains(&name.as_str()) && !close {
                    let end = format!("</{name}>");
                    match find(c, j, &end) {
                        Some(k) => j = k + end.chars().count(),
                        None => return refuse("that does not end"),
                    }
                }
                if !before.is_empty() {
                    out.push_str(if split { &pad } else { "" });
                    out.push_str(if split { text.trim_start() } else { &text });
                    out.push('\n');
                }
                out.push_str(&pad);
                out.push(TAG);
                if !before.is_empty() {
                    out.push(GLUED);
                }
                out.push_str(&tag);
                out.push('\n');
                text.clear();
                split = true;
                i = j;
            }
            x => {
                text.push(x);
                i += 1;
            }
        }
    }
    if !split {
        out.push_str(&text);
    } else if !text.trim().is_empty() {
        if special(text.trim()) {
            return refuse("before a list, a quotation, a table or a heading");
        }
        out.push_str(&pad);
        out.push_str(text.trim_start());
    } else {
        // the tag's own line break is already written
        return Ok(i + 1);
    }
    if i < c.len() {
        out.push('\n');
    }
    Ok(i + 1)
}

/// Text that begins a block other than a paragraph.
fn special(t: &str) -> bool {
    t.starts_with(['#', '>', '|', ':', '-', '+', '*', '~', '=', '[', '(', '\\'])
        || t.contains(" | ")
        || t.starts_with("```")
        || t.starts_with("<!--")
        || t.starts_with(|x: char| x.is_ascii_digit())
        || {
            let w = t.split(' ').next().unwrap_or("");
            w.len() <= 5 && w.ends_with(['.', ')'])
        }
}

/// A marked line: the tag's name, whether it closes, whether text came before it, its attributes.
pub struct Tag {
    pub name: String,
    pub close: bool,
    pub glued: bool,
    pub attr: Attr,
}

/// The tag a line holds, if it is one `split` marked.
pub fn on_line(line: &str) -> Option<Tag> {
    let t = line.trim_start_matches(' ').strip_prefix(TAG)?;
    let (glued, t) = match t.strip_prefix(GLUED) {
        Some(r) => (true, r),
        None => (false, t),
    };
    let c: Vec<char> = t.chars().collect();
    let (name, close) = tag_name(&c)?;
    let attr = if name == "div" && !close { attributes(&c[4..]) } else { Attr::default() };
    Some(Tag { name, close, glued, attr })
}

/// `id`, `class` and the other attributes of a tag (what follows its name).
fn attributes(c: &[char]) -> Attr {
    let mut a = Attr::default();
    let mut i = 0;
    while i < c.len() {
        if c[i].is_whitespace() || c[i] == '/' || c[i] == '>' {
            i += 1;
            continue;
        }
        let k = c[i..].iter().take_while(|x| !x.is_whitespace() && !matches!(x, '=' | '>')).count().max(1);
        let key: String = c[i..i + k].iter().collect::<String>().to_ascii_lowercase();
        i += k;
        let mut j = i;
        while j < c.len() && c[j].is_whitespace() {
            j += 1;
        }
        let mut value = String::new();
        if c.get(j) == Some(&'=') {
            j += 1;
            while j < c.len() && c[j].is_whitespace() {
                j += 1;
            }
            let (from, n) = match c.get(j) {
                Some(&q) if q == '"' || q == '\'' => {
                    (j + 1, c[j + 1..].iter().take_while(|&&x| x != q).count())
                }
                _ => (j, c[j.min(c.len())..].iter().take_while(|x| !x.is_whitespace() && **x != '>').count()),
            };
            value = entities::decode(&c[from.min(c.len())..(from + n).min(c.len())].iter().collect::<String>());
            i = if from > j { from + n + 1 } else { from + n };
        }
        match key.as_str() {
            "id" => a.id = value,
            "class" => a.classes = value.split_whitespace().map(str::to_string).collect(),
            _ => a.kv.push((key, value)),
        }
    }
    a
}
