//! Exact port of `templates/citations/japanese.lua` (MIT, Octavo).

use std::collections::BTreeMap;

use serde_json::Value;

use crate::citeproc::pandoc::stringify_inlines;
use crate::markdown::ast::{Block, Inline};

use super::refs;

fn has_cjk_byte(s: &str) -> bool {
    s.as_bytes().iter().any(|&b| (227..=233).contains(&b))
}

/// Lua: `s:match('[\227-\233][\128-\191][\128-\191][,.]?$') ~= nil`
fn is_cjk_end(s: &str) -> bool {
    let b = s.as_bytes();
    let end = if matches!(b.last(), Some(b',' | b'.')) {
        b.len() - 1
    } else {
        b.len()
    };
    end >= 3
        && (227..=233).contains(&b[end - 3])
        && (128..=191).contains(&b[end - 2])
        && (128..=191).contains(&b[end - 1])
}

/// Lua: `s:match('^[\227-\233]') ~= nil`
fn is_cjk_start(s: &str) -> bool {
    s.as_bytes().first().is_some_and(|&b| (227..=233).contains(&b))
}

fn join_names(mut inls: Vec<Inline>) -> Vec<Inline> {
    // Recurse into child inline lists first (bottom-up like pandoc's walk)
    for il in &mut inls {
        walk_inline_children(il);
    }
    let mut out = Vec::with_capacity(inls.len());
    let mut i = 0;
    while i < inls.len() {
        let mut handled = false;
        if let Inline::Str(ref text) = inls[i]
            && is_cjk_end(text)
            && matches!(inls.get(i + 1), Some(Inline::Space))
        {
            let text_clone = text.clone();
            if let Some(Inline::Str(b)) = inls.get(i + 2) {
                if (b == "and" || b == "&")
                    && matches!(inls.get(i + 3), Some(Inline::Space))
                    && let Some(Inline::Str(s4)) = inls.get(i + 4)
                    && is_cjk_start(s4)
                {
                    let head = text_clone.strip_suffix(',').unwrap_or(&text_clone);
                    let merged = format!("{head}・{s4}");
                    inls[i + 4] = Inline::Str(merged);
                    i += 4;
                    handled = true;
                } else if text_clone.ends_with(',') && is_cjk_start(b) {
                    let head = text_clone.strip_suffix(',').unwrap_or(&text_clone);
                    let merged = format!("{head}・{b}");
                    inls[i + 2] = Inline::Str(merged);
                    i += 2;
                    handled = true;
                } else if b == "et"
                    && matches!(inls.get(i + 3), Some(Inline::Space))
                    && let Some(Inline::Str(s4)) = inls.get(i + 4)
                    && let Some(tail) = s4.strip_prefix("al.")
                {
                    let merged = format!("{text_clone}ほか{tail}");
                    inls[i + 4] = Inline::Str(merged);
                    i += 4;
                    handled = true;
                }
            }
        }
        if !handled {
            out.push(inls[i].clone());
            i += 1;
        }
    }
    out
}

fn walk_inline_children(il: &mut Inline) {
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
        | Inline::Image(_, x, _, _)
        | Inline::Cite(_, x) => {
            *x = join_names(std::mem::take(x));
        }
        Inline::Note(bs) => {
            for b in bs {
                walk_block_join_names(b);
            }
        }
        _ => {}
    }
}

fn walk_block_join_names(b: &mut Block) {
    match b {
        Block::Plain(x) | Block::Para(x) | Block::Header(_, _, x) => {
            *x = join_names(std::mem::take(x));
        }
        Block::LineBlock(lines) => {
            for l in lines {
                *l = join_names(std::mem::take(l));
            }
        }
        Block::BlockQuote(bs) | Block::Div(_, bs) => {
            for c in bs {
                walk_block_join_names(c);
            }
        }
        Block::BulletList(items) | Block::OrderedList(_, _, _, items) => {
            for it in items {
                for c in it {
                    walk_block_join_names(c);
                }
            }
        }
        Block::DefinitionList(items) => {
            for (t, defs) in items {
                *t = join_names(std::mem::take(t));
                for d in defs {
                    for c in d {
                        walk_block_join_names(c);
                    }
                }
            }
        }
        Block::Table(t) => {
            for c in &mut t.caption {
                walk_block_join_names(c);
            }
            for row in t.head.iter_mut().chain(t.body.iter_mut()) {
                for cell in row {
                    for c in &mut cell.blocks {
                        walk_block_join_names(c);
                    }
                }
            }
        }
        Block::Figure(_, cap, body) => {
            for c in cap.iter_mut().chain(body.iter_mut()) {
                walk_block_join_names(c);
            }
        }
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
    }
}

fn stringify_val(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Array(_) => refs::json_to_inlines(v)
            .map(|inls| stringify_inlines(&inls))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn field(item: &Value, key: &str) -> Option<String> {
    let v = item.get(key)?;
    if v.is_null() {
        return None;
    }
    let s = stringify_val(v);
    if s.is_empty() { None } else { Some(s) }
}

fn person(p: &Value) -> String {
    if let Some(lit) = p.get("literal").filter(|v| !v.is_null()) {
        return stringify_val(lit);
    }
    let family = p.get("family").map(stringify_val).unwrap_or_default();
    let given = p.get("given").map(stringify_val).unwrap_or_default();
    let combined = format!("{family}{given}");
    if has_cjk_byte(&combined) {
        combined
    } else if !given.is_empty() {
        format!("{given} {family}")
    } else {
        family
    }
}

fn people(item: &Value, key: &str) -> Option<String> {
    let list = item.get(key)?.as_array()?;
    if list.is_empty() {
        return None;
    }
    let names: Vec<String> = list.iter().map(person).collect();
    Some(names.join("・"))
}

fn pages(item: &Value) -> Option<String> {
    let p = field(item, "page")?;
    // Lua: p:gsub('%-%-?', '–') — replace `--` or `-` with en-dash
    let mut out = String::with_capacity(p.len());
    let mut chars = p.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '-' {
            if chars.peek() == Some(&'-') {
                chars.next();
            }
            out.push('\u{2013}');
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// Lua: `rendered:match('(%d%d%d%d%l?)')`
fn year_of(item: &Value, rendered: &str) -> String {
    let bytes = rendered.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        if bytes[i].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2].is_ascii_digit()
            && bytes[i + 3].is_ascii_digit()
        {
            let mut end = i + 4;
            if bytes.get(end).is_some_and(u8::is_ascii_lowercase) {
                end += 1;
            }
            return rendered[i..end].to_string();
        }
    }
    if let Some(y) = item
        .get("issued")
        .and_then(|v| v.get("date-parts"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    {
        return stringify_val(y);
    }
    "n.d.".to_string()
}

fn fill(pattern: &str, slots: &[(&str, Option<&str>)]) -> String {
    let mut out = String::with_capacity(pattern.len());
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j > i + 1 && bytes.get(j) == Some(&b'}') {
                let name = &pattern[i + 1..j];
                let val = slots
                    .iter()
                    .find(|(k, _)| *k == name)
                    .and_then(|(_, v)| *v)
                    .filter(|v| !v.is_empty());
                match val {
                    Some(v) => out.push_str(v),
                    None => return String::new(),
                }
                i = j + 1;
                continue;
            }
        }
        if let Some(ch) = pattern[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn gsub_head(pattern: &str, author: &str, year: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + author.len() + year.len());
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j > i + 1 && bytes.get(j) == Some(&b'}') {
                let name = &pattern[i + 1..j];
                match name {
                    "author" => out.push_str(author),
                    "year" => out.push_str(year),
                    _ => out.push_str(&pattern[i..=j]),
                }
                i = j + 1;
                continue;
            }
        }
        if let Some(ch) = pattern[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn japanese_entry(item: &Value, rendered: &str, f: &BTreeMap<String, String>) -> String {
    let part = |k: &str| f.get(k).map(String::as_str).unwrap_or("");

    let mut who = people(item, "author");
    let mut eds = people(item, "editor");
    let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
    let title = field(item, "title").unwrap_or_default();
    let container = field(item, "container-title");
    let publisher = field(item, "publisher");
    let vol = field(item, "volume");
    let issue = field(item, "issue");
    let pp = pages(item);

    if who.is_none()
        && let Some(ref e) = eds
    {
        who = Some(fill(part("editor"), &[("editor", Some(e.as_str()))]));
        eds = None;
    }

    let yr = year_of(item, rendered);
    let mut s = gsub_head(part("head"), who.as_deref().unwrap_or(""), &yr);
    let box_ = fill(part("container"), &[("container", container.as_deref())]);

    if kind == "book" || (kind == "thesis" && container.is_none()) {
        s.push_str(&fill(part("book_title"), &[("title", Some(title.as_str()))]));
        if let Some(ref p) = publisher {
            s.push_str(p);
        }
    } else if matches!(kind, "chapter" | "paper-conference" | "entry-encyclopedia") {
        s.push_str(&fill(part("article_title"), &[("title", Some(title.as_str()))]));
        s.push_str(&fill(part("editor"), &[("editor", eds.as_deref())]));
        s.push_str(&box_);
        if let Some(ref p) = publisher {
            s.push_str(p);
        }
        s.push_str(&fill(part("chapter_pages"), &[("pages", pp.as_deref())]));
    } else {
        s.push_str(&fill(part("article_title"), &[("title", Some(title.as_str()))]));
        s.push_str(&box_);
        let mut v = fill(part("volume"), &[("volume", vol.as_deref())]);
        if !v.is_empty() {
            v.push_str(&fill(part("issue"), &[("issue", issue.as_deref())]));
        } else {
            v.push_str(&fill(part("issue_alone"), &[("issue", issue.as_deref())]));
        }
        let p = fill(part("pages"), &[("pages", pp.as_deref())]);
        s.push_str(&v);
        if !v.is_empty() && !p.is_empty() {
            s.push_str(part("pages_sep"));
        }
        s.push_str(&p);
        if container.is_none()
            && let Some(ref pub_) = publisher
        {
            s.push_str(pub_);
        }
    }

    s.push_str(part("stop"));

    let doi = field(item, "doi").or_else(|| field(item, "DOI"));
    let url = field(item, "url").or_else(|| field(item, "URL"));
    if let Some(d) = doi {
        let stripped = d
            .strip_prefix("https://doi.org/")
            .or_else(|| d.strip_prefix("http://doi.org/"))
            .unwrap_or(&d);
        s.push_str(" https://doi.org/");
        s.push_str(stripped);
    } else if let Some(u) = url {
        s.push(' ');
        s.push_str(&u);
    }
    s
}

/// Emulate `pandoc.Inlines(string)` in Lua: splits on whitespace into `Str` and `Space`.
fn pandoc_inlines_from_str(s: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_space = false;
    for ch in s.chars() {
        if ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r' {
            if !cur.is_empty() {
                out.push(Inline::Str(std::mem::take(&mut cur)));
            }
            if !in_space {
                out.push(Inline::Space);
                in_space = true;
            }
        } else {
            in_space = false;
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push(Inline::Str(cur));
    }
    out
}

fn stringify_blocks(blocks: &[Block]) -> String {
    let mut out = String::new();
    for b in blocks {
        match b {
            Block::Plain(ils) | Block::Para(ils) | Block::Header(_, _, ils) => {
                out.push_str(&stringify_inlines(ils));
            }
            Block::LineBlock(lines) => {
                for l in lines {
                    out.push_str(&stringify_inlines(l));
                }
            }
            Block::BlockQuote(bs) | Block::Div(_, bs) => {
                out.push_str(&stringify_blocks(bs));
            }
            Block::BulletList(items) | Block::OrderedList(_, _, _, items) => {
                for it in items {
                    out.push_str(&stringify_blocks(it));
                }
            }
            Block::DefinitionList(items) => {
                for (t, defs) in items {
                    out.push_str(&stringify_inlines(t));
                    for d in defs {
                        out.push_str(&stringify_blocks(d));
                    }
                }
            }
            Block::Table(t) => {
                out.push_str(&stringify_blocks(&t.caption));
                for row in t.head.iter().chain(t.body.iter()) {
                    for cell in row {
                        out.push_str(&stringify_blocks(&cell.blocks));
                    }
                }
            }
            Block::Figure(_, cap, body) => {
                out.push_str(&stringify_blocks(cap));
                out.push_str(&stringify_blocks(body));
            }
            Block::CodeBlock(_, s) => out.push_str(s),
            Block::RawBlock(..) | Block::HorizontalRule => {}
        }
    }
    out
}

/// Apply `japanese.lua`'s post-citeproc AST walk:
/// - `join_names` inside every `Inline::Cite`
/// - Rebuild bibliography `Div`s (`ref-<id>`) whose reference has `language` starting with `"ja"`.
pub fn apply(blocks: &mut [Block], raw_refs: &[Value], form: &BTreeMap<String, String>) {
    let mut ja: BTreeMap<String, &Value> = BTreeMap::new();
    for item in raw_refs {
        let lang = item.get("language").map(stringify_val).unwrap_or_default();
        if lang.starts_with("ja")
            && let Some(id) = item.get("id").and_then(Value::as_str)
        {
            ja.insert(format!("ref-{id}"), item);
        }
    }
    walk_blocks(blocks, &ja, form);
}

fn walk_blocks(blocks: &mut [Block], ja: &BTreeMap<String, &Value>, form: &BTreeMap<String, String>) {
    for b in blocks.iter_mut() {
        match b {
            Block::Plain(ils) | Block::Para(ils) | Block::Header(_, _, ils) => {
                walk_inlines(ils, ja, form);
            }
            Block::LineBlock(lines) => {
                for l in lines {
                    walk_inlines(l, ja, form);
                }
            }
            Block::BlockQuote(bs) => walk_blocks(bs, ja, form),
            Block::BulletList(items) | Block::OrderedList(_, _, _, items) => {
                for it in items {
                    walk_blocks(it, ja, form);
                }
            }
            Block::DefinitionList(items) => {
                for (t, defs) in items {
                    walk_inlines(t, ja, form);
                    for d in defs {
                        walk_blocks(d, ja, form);
                    }
                }
            }
            Block::Table(t) => {
                walk_blocks(&mut t.caption, ja, form);
                for row in t.head.iter_mut().chain(t.body.iter_mut()) {
                    for cell in row {
                        walk_blocks(&mut cell.blocks, ja, form);
                    }
                }
            }
            Block::Figure(_, cap, body) => {
                walk_blocks(cap, ja, form);
                walk_blocks(body, ja, form);
            }
            Block::Div(attr, bs) => {
                walk_blocks(bs, ja, form);
                if let Some(item) = ja.get(&attr.id) {
                    let rendered = stringify_blocks(bs);
                    let entry = japanese_entry(item, &rendered, form);
                    *bs = vec![Block::Para(pandoc_inlines_from_str(&entry))];
                }
            }
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        }
    }
}

fn walk_inlines(ils: &mut [Inline], ja: &BTreeMap<String, &Value>, form: &BTreeMap<String, String>) {
    for il in ils.iter_mut() {
        match il {
            Inline::Cite(_, content) => {
                *content = join_names(std::mem::take(content));
            }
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
            | Inline::Image(_, x, _, _) => walk_inlines(x, ja, form),
            Inline::Note(bs) => walk_blocks(bs, ja, form),
            _ => {}
        }
    }
}
