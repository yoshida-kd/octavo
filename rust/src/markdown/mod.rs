//! Markdown to Typst without pandoc.
//!
//! Reads pandoc's Markdown (the dialect Octavo writes and passes: `markdown+raw_attribute`, with
//! `east_asian_line_breaks` for East Asian documents) into a tree of pandoc's shape and writes it as
//! pandoc's Typst writer does (`-t typst-citations --wrap=preserve`). Written from the documented
//! syntax and pandoc's observed output, not from pandoc's source (which is GPL).

pub mod ast;
mod attr;
mod blocks;
mod entities;
mod html;
mod inlines;
mod macros;
pub mod math;
pub mod typst;

use std::collections::{HashMap, HashSet};

use ast::*;
use blocks::{Defs, Parser, RBlock};

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// A line break between two East Asian characters is dropped.
    pub east_asian: bool,
    /// Added to every heading's level (`--shift-heading-level-by`). A heading that would reach
    /// level 0 is dropped if it is the first one (it is the title), else becomes a paragraph.
    pub shift_headings: i32,
}

/// The document's YAML front matter (the lines between the fences, if present) and body.
pub(crate) fn split_front_matter(text: &str) -> (Option<&str>, &str) {
    let Some(rest) = text.strip_prefix("---\n") else { return (None, text) };
    if rest.starts_with('\n') {
        return (None, text);
    }
    let mut pos = 0;
    for line in rest.split_inclusive('\n') {
        let l = line.trim_end();
        if pos > 0 && (l == "---" || l == "...") {
            return (Some(&rest[..pos]), &rest[pos + line.len()..]);
        }
        pos += line.len();
    }
    (None, text)
}

/// The document without its YAML front matter.
fn body(text: &str) -> &str {
    split_front_matter(text).1
}

/// Read a document into the tree.
pub fn read(text: &str, opts: Options) -> Result<Vec<Block>, String> {
    read_with_meta(text, opts).map(|(b, _)| b)
}

/// Parse inline Markdown text without link/footnote definitions (used for metadata fields).
pub(crate) fn parse_inlines(text: &str, east_asian: bool) -> Vec<Inline> {
    let defs = Defs::default();
    let headers = HashMap::new();
    let look = |_: &str| None;
    let cx = inlines::Ctx { defs: &defs, headers: &headers, note: &look };
    let mut v = inlines::parse(text, &cx);
    if east_asian {
        inlines::east_asian_breaks(&mut v);
    }
    v
}

/// Parsed document blocks alongside raw YAML front matter and any later YAML blocks.
pub(crate) struct DocWithMeta {
    pub blocks: Vec<Block>,
    pub front_matter: Option<String>,
    pub later_yaml: Vec<String>,
}

/// The tree, the YAML front matter (if any), and any later metadata blocks.
pub(crate) fn read_with_all_meta(text: &str, opts: Options) -> Result<DocWithMeta, String> {
    let norm = text.replace("\r\n", "\n");
    let front_matter = split_front_matter(&norm).0.map(str::to_string);
    let (blocks, later_yaml) = read_with_meta(&norm, opts)?;
    Ok(DocWithMeta { blocks, front_matter, later_yaml })
}

/// The tree and the metadata blocks after the front matter.
fn read_with_meta(text: &str, opts: Options) -> Result<(Vec<Block>, Vec<String>), String> {
    let text = text.replace("\r\n", "\n");
    let text = blocks::expand_tabs(body(&text));
    if text.contains([html::TAG, html::GLUED]) {
        return Err("the text holds the marks for HTML".into());
    }
    let text = if html::present(&text) { html::split(&text)? } else { text };
    let lines: Vec<&str> = text.split('\n').collect();
    let mut defs = Defs::default();
    let without = macros::take(&lines, &mut defs.macros)?;
    let lines = without.unwrap_or(lines);
    let rblocks = Parser { defs: &mut defs, in_div: 0, in_html: 0 }.blocks(&lines, false);
    if let Some(why) = defs.unsupported.take() {
        return Err(why);
    }
    let mut conv = Conv {
        defs: &defs,
        opts,
        ids: HashSet::new(),
        notes: HashMap::new(),
        headers: HashMap::new(),
        header_ids: Vec::new(),
        next_header: 0,
    };
    // footnotes first (they are read where they are referred to)
    let labels: Vec<String> = defs.notes.keys().cloned().collect();
    for l in labels {
        let rb = defs.notes[&l].clone();
        let b = conv.blocks(&rb);
        conv.notes.insert(l, b);
    }
    // identifiers given by hand are taken before automatic ones are made; every heading's
    // identifier is known before the text is read (`[Heading]` may come first)
    collect_ids(&rblocks, &mut conv.ids);
    let mut heads = Vec::new();
    collect_headers(&rblocks, &mut heads);
    for (a, text) in heads {
        let id = if a.id.is_empty() { conv.auto_id(&conv.inlines(&text)) } else { a.id.clone() };
        conv.headers.entry(inlines::norm_label(&text)).or_insert_with(|| id.clone());
        conv.header_ids.push(id);
    }
    Ok((conv.blocks(&rblocks), defs.meta.clone()))
}

/// Marks written where the formatted citations and the reference list go (Private Use Area
/// characters, which the writer leaves alone and a manuscript does not hold).
pub const MARK_OPEN: char = '\u{E000}';
pub const MARK_CLOSE: char = '\u{E001}';

/// A document converted with its citations left to pandoc: the text holds `MARK_OPEN n MARK_CLOSE`
/// for the n-th citation (0-based) and `MARK_OPEN refs MARK_CLOSE` for the `#refs` div, or, without
/// one, `MARK_OPEN end MARK_CLOSE` as a last block (citeproc adds the list there); `cites`
/// are the citations as written, in document order (notes at the place they are referred to).
#[derive(Debug, PartialEq)]
pub struct Marked {
    pub typst: String,
    pub cites: Vec<String>,
    pub refs: bool,
    /// Metadata blocks after the front matter (citeproc reads `nocite:` there too).
    pub meta: Vec<String>,
}

pub fn to_typst_marked(text: &str, opts: Options) -> Result<Marked, String> {
    if text.contains(MARK_OPEN) || text.contains(MARK_CLOSE) {
        return Err("the text holds the citation marks".into());
    }
    let (mut blocks, meta) = read_with_meta(text, opts)?;
    let mut st = Marking { cites: Vec::new(), refs: 0 };
    mark_blocks(&mut blocks, &mut st)?;
    if st.refs > 1 {
        return Err("more than one #refs div".into());
    }
    if opts.shift_headings != 0 {
        let mut first = true;
        blocks = shift_headings(blocks, opts.shift_headings, &mut first);
    }
    if st.refs == 0 {
        // where citeproc adds the reference list when the text has no place for it
        blocks.push(Block::RawBlock("typst".into(), mark("end")));
    }
    Ok(Marked { typst: written(&blocks)?, cites: st.cites, refs: st.refs == 1, meta })
}

struct Marking {
    cites: Vec<String>,
    refs: usize,
}

fn mark(what: &str) -> String {
    format!("{MARK_OPEN}{what}{MARK_CLOSE}")
}

fn mark_blocks(blocks: &mut [Block], st: &mut Marking) -> Result<(), String> {
    for b in blocks.iter_mut() {
        match b {
            Block::Plain(x) | Block::Para(x) | Block::Header(_, _, x) => mark_inlines(x, st)?,
            Block::LineBlock(lines) => {
                for l in lines {
                    mark_inlines(l, st)?;
                }
            }
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
            Block::BlockQuote(x) => mark_blocks(x, st)?,
            Block::OrderedList(_, _, _, items) | Block::BulletList(items) => {
                for i in items {
                    mark_blocks(i, st)?;
                }
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    mark_inlines(term, st)?;
                    for d in defs {
                        mark_blocks(d, st)?;
                    }
                }
            }
            Block::Table(t) => {
                mark_blocks(&mut t.caption, st)?;
                for row in t.head.iter_mut().chain(t.body.iter_mut()) {
                    for c in row {
                        mark_blocks(&mut c.blocks, st)?;
                    }
                }
            }
            Block::Figure(_, caption, body) => {
                // in pandoc's order (citeproc numbers citations in it): the caption first
                mark_blocks(caption, st)?;
                mark_blocks(body, st)?;
            }
            Block::Div(attr, x) => {
                if attr.id == "refs" {
                    st.refs += 1;
                    *b = Block::RawBlock("typst".into(), mark("refs"));
                } else {
                    mark_blocks(x, st)?;
                }
            }
        }
    }
    Ok(())
}

fn mark_inlines(ils: &mut [Inline], st: &mut Marking) -> Result<(), String> {
    for il in ils.iter_mut() {
        match il {
            Inline::Cite(_, content) => {
                let mut src = String::new();
                for c in content.iter() {
                    match c {
                        Inline::Str(s) => src.push_str(s),
                        Inline::Space => src.push(' '),
                        Inline::SoftBreak => src.push('\n'),
                        _ => return Err("a citation's text is not plain".into()),
                    }
                }
                *il = Inline::RawInline("typst".into(), mark(&st.cites.len().to_string()));
                st.cites.push(src);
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
            | Inline::Link(_, x, _, _) => mark_inlines(x, st)?,
            Inline::Image(_, alt, _, _) => {
                // the alt text is written as plain text, where a mark would be lost
                if has_cite(alt) {
                    return Err("a citation in an image's description".into());
                }
            }
            Inline::Note(bs) => mark_blocks(bs, st)?,
            _ => {}
        }
    }
    Ok(())
}

fn has_cite(ils: &[Inline]) -> bool {
    ils.iter().any(|il| match il {
        Inline::Cite(..) => true,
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
        | Inline::Image(_, x, _, _) => has_cite(x),
        _ => false,
    })
}

pub fn to_typst(text: &str, opts: Options) -> Result<String, String> {
    let mut blocks = read(text, opts)?;
    if opts.shift_headings != 0 {
        let mut first = true;
        blocks = shift_headings(blocks, opts.shift_headings, &mut first);
    }
    written(&blocks)
}

fn shift_headings(blocks: Vec<Block>, by: i32, first: &mut bool) -> Vec<Block> {
    let mut out = Vec::with_capacity(blocks.len());
    for b in blocks {
        match b {
            Block::Header(level, a, ils) => {
                let was_first = std::mem::replace(first, false);
                let n = level as i32 + by;
                if n >= 1 {
                    out.push(Block::Header(n as usize, a, ils));
                } else if !was_first {
                    out.push(Block::Para(ils));
                }
            }
            Block::Div(a, x) => out.push(Block::Div(a, shift_headings(x, by, first))),
            Block::BlockQuote(x) => out.push(Block::BlockQuote(shift_headings(x, by, first))),
            other => out.push(other),
        }
    }
    out
}

/// The blocks as Typst; an error if a mark put in for the HTML tags is left (a tag in a place not
/// read as pandoc reads it).
fn written(blocks: &[Block]) -> Result<String, String> {
    let out = typst::write(blocks)?;
    if out.contains([html::TAG, html::GLUED]) {
        return Err("an HTML block tag in a place not read".into());
    }
    Ok(out)
}

/// Headings in document order: (attributes, text).
fn collect_headers(bs: &[RBlock], out: &mut Vec<(Attr, String)>) {
    for b in bs {
        match b {
            RBlock::Header(_, a, t) => out.push((a.clone(), t.clone())),
            RBlock::BlockQuote(x) | RBlock::Div(_, x) => collect_headers(x, out),
            RBlock::BulletList(items) | RBlock::OrderedList(_, _, _, items) => {
                for it in items {
                    collect_headers(it, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_ids(bs: &[RBlock], ids: &mut HashSet<String>) {
    for b in bs {
        match b {
            RBlock::Header(_, a, _) | RBlock::Div(a, _) if !a.id.is_empty() => {
                ids.insert(a.id.clone());
            }
            _ => {}
        }
        match b {
            RBlock::BlockQuote(x) | RBlock::Div(_, x) => collect_ids(x, ids),
            RBlock::BulletList(items) | RBlock::OrderedList(_, _, _, items) => {
                for it in items {
                    collect_ids(it, ids);
                }
            }
            _ => {}
        }
    }
}

struct Conv<'a> {
    defs: &'a Defs,
    opts: Options,
    ids: HashSet<String>,
    notes: HashMap<String, Vec<Block>>,
    headers: HashMap<String, String>,
    header_ids: Vec<String>,
    next_header: usize,
}

impl Conv<'_> {
    fn inlines(&self, text: &str) -> Vec<Inline> {
        let notes = &self.notes;
        let look = |id: &str| notes.get(id).cloned();
        let cx = inlines::Ctx {
            defs: self.defs,
            headers: &self.headers,
            note: &look,
        };
        let mut v = inlines::parse(text, &cx);
        if self.opts.east_asian {
            inlines::east_asian_breaks(&mut v);
        }
        v
    }

    fn blocks(&mut self, bs: &[RBlock]) -> Vec<Block> {
        bs.iter().filter_map(|b| self.block(b)).collect()
    }

    fn block(&mut self, b: &RBlock) -> Option<Block> {
        Some(match b {
            RBlock::Para { text, plain } => {
                let ils = self.inlines(text);
                if ils.is_empty() {
                    return None;
                }
                if !plain
                    && let [Inline::Image(a, alt, src, title)] = ils.as_slice()
                    && !alt.is_empty()
                {
                    let mut img_attr = a.clone();
                    let fig_attr = Attr { id: std::mem::take(&mut img_attr.id), ..Default::default() };
                    let img = Inline::Image(img_attr, alt.clone(), src.clone(), title.clone());
                    return Some(Block::Figure(fig_attr, vec![Block::Plain(alt.clone())], vec![Block::Plain(vec![img])]));
                }
                if *plain { Block::Plain(ils) } else { Block::Para(ils) }
            }
            RBlock::LineBlock(lines) => Block::LineBlock(lines.iter().map(|l| self.inlines(l)).collect()),
            RBlock::CodeBlock(a, c) => Block::CodeBlock(a.clone(), c.clone()),
            RBlock::RawBlock(f, t) => Block::RawBlock(f.clone(), t.clone()),
            RBlock::BlockQuote(x) => Block::BlockQuote(self.blocks(x)),
            RBlock::BulletList(items) => Block::BulletList(items.iter().map(|i| self.blocks(i)).collect()),
            RBlock::OrderedList(s, st, d, items) => {
                Block::OrderedList(*s, *st, *d, items.iter().map(|i| self.blocks(i)).collect())
            }
            RBlock::DefinitionList(items) => Block::DefinitionList(
                items
                    .iter()
                    .map(|(t, defs)| (self.inlines(t), defs.iter().map(|d| self.blocks(d)).collect()))
                    .collect(),
            ),
            RBlock::Header(level, a, text) => {
                let ils = self.inlines(text);
                let mut a = a.clone();
                a.id = self.header_ids.get(self.next_header).cloned().unwrap_or_default();
                self.next_header += 1;
                Block::Header(*level, a, ils)
            }
            RBlock::HorizontalRule => Block::HorizontalRule,
            RBlock::Div(a, x) => Block::Div(a.clone(), self.blocks(x)),
            RBlock::Table(t) => {
                let cell = |s: &String, al: Align, me: &Self| Cell {
                    align: al,
                    rowspan: 1,
                    colspan: 1,
                    blocks: {
                        let ils = me.inlines(s);
                        if ils.is_empty() { vec![] } else { vec![Block::Plain(ils)] }
                    },
                };
                let head = match &t.head {
                    Some(h) => vec![h.iter().map(|c| cell(c, Align::Default, self)).collect()],
                    None => vec![],
                };
                let body = t
                    .rows
                    .iter()
                    .map(|r| r.iter().map(|c| cell(c, Align::Default, self)).collect())
                    .collect();
                let caption = {
                    let ils = self.inlines(&t.caption);
                    if ils.is_empty() { vec![] } else { vec![Block::Plain(ils)] }
                };
                Block::Table(Box::new(Table {
                    attr: t.attr.clone(),
                    caption,
                    aligns: t.aligns.clone(),
                    widths: t.widths.clone(),
                    head,
                    body,
                }))
            }
        })
    }

    /// pandoc's automatic identifier: the text without formatting, footnotes or punctuation
    /// (`_ - .` kept), spaces to hyphens, lower case, from the first letter on; made unique with
    /// `-1`, `-2` …
    fn auto_id(&mut self, ils: &[Inline]) -> String {
        let text = id_text(ils);
        let mut s = String::new();
        for c in text.chars() {
            if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' {
                s.extend(c.to_lowercase());
            } else if c.is_whitespace() {
                s.push(' ');
            }
        }
        let start = s.find(|c: char| c.is_alphabetic()).unwrap_or(s.len());
        // words joined by single hyphens (a dropped dash leaves no double hyphen)
        let mut base = s[start..].split('\u{20}').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
        if base.is_empty() {
            base = "section".into();
        }
        let mut id = base.clone();
        let mut n = 0;
        while self.ids.contains(&id) {
            n += 1;
            id = format!("{base}-{n}");
        }
        self.ids.insert(id.clone());
        id
    }
}

/// Heading text for its identifier.
fn id_text(ils: &[Inline]) -> String {
    let mut s = String::new();
    for i in ils {
        match i {
            Inline::Str(t) => s.push_str(t),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => s.push(' '),
            Inline::Code(_, t) | Inline::Math(_, t) => s.push_str(t),
            Inline::Note(_) | Inline::RawInline(..) => {}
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
            | Inline::Cite(_, x) => s.push_str(&id_text(x)),
        }
    }
    s
}

/// `octavo md2typst [--east-asian]`: standard input to standard output (internal, for comparing
/// with pandoc).
/// The answer to `octavo md2typst --probe` (the Python CLI compares it).
pub const PROBE: &str = "octavo md2typst 1";

pub fn command(args: &[String]) -> std::process::ExitCode {
    use std::io::{Read, Write};
    let shift = args
        .iter()
        .find_map(|a| a.strip_prefix("--shift-heading-level-by="))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if args.iter().any(|a| a == "--probe") {
        // what the Python CLI checks before it uses this command (an older binary lacks --marks)
        println!("{PROBE}");
        return std::process::ExitCode::SUCCESS;
    }
    let opts = Options { east_asian: args.iter().any(|a| a == "--east-asian"), shift_headings: shift };
    let mut text = String::new();
    if std::io::stdin().read_to_string(&mut text).is_err() {
        return std::process::ExitCode::FAILURE;
    }
    if args.iter().any(|a| a == "--marks") {
        return match to_typst_marked(&text, opts) {
            Ok(m) => {
                let json = serde_json::json!({"typst": m.typst, "cites": m.cites, "refs": m.refs, "meta": m.meta});
                let _ = std::io::stdout().write_all(json.to_string().as_bytes());
                std::process::ExitCode::SUCCESS
            }
            Err(why) => {
                eprintln!("octavo md2typst: {why}");
                std::process::ExitCode::from(3)
            }
        };
    }
    match to_typst(&text, opts) {
        Ok(out) => {
            let _ = std::io::stdout().write_all(out.as_bytes());
            std::process::ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("octavo md2typst: {why}");
            std::process::ExitCode::from(3)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every case recorded from pandoc (`tools/markdown_cases.py`) gives pandoc's text.
    #[test]
    fn the_recorded_cases_give_pandocs_text() {
        let data: serde_json::Value =
            serde_json::from_str(include_str!("cases.json")).expect("cases.json is JSON");
        let cases = data["cases"].as_array().expect("a list of cases");
        assert!(cases.len() > 50);
        let mut wrong = Vec::new();
        for (n, c) in cases.iter().enumerate() {
            let opts = Options {
                east_asian: c["east_asian"].as_bool().unwrap_or(false),
                shift_headings: c["shift"].as_i64().unwrap_or(0) as i32,
            };
            let md = c["markdown"].as_str().expect("markdown");
            let want = c["typst"].as_str().expect("typst");
            match to_typst(md, opts) {
                Ok(got) if got == want => {}
                Ok(got) => wrong.push(format!("case {n} {md:?}\n  pandoc: {want:?}\n  octavo: {got:?}")),
                Err(e) => wrong.push(format!("case {n} {md:?}: refused ({e})")),
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn citations_and_the_reference_list_are_marked() {
        let md = "---\nnocite: x\n---\n\n# A\n\nSee [see @a, p. 3; @b] and @c [p. 5].[^1]\n\n[^1]: Also\n    @d.\n\n::: {#refs}\n:::\n";
        let m = to_typst_marked(md, Options::default()).unwrap();
        assert_eq!(m.cites, vec!["[see @a, p. 3; @b]", "@c [p. 5]", "@d"]);
        assert!(m.refs);
        let plain = to_typst(md, Options::default()).unwrap();
        // putting the citations' own text back gives the text written without marks
        let mut back = m.typst.replace(&mark("refs"), "#block[\n] <refs>");
        for (n, c) in m.cites.iter().enumerate() {
            back = back.replace(&mark(&n.to_string()), typst::write(&[Block::Plain(inlines_of(c))]).unwrap().trim_end());
        }
        assert_eq!(back, plain);
        assert!(to_typst_marked("![a [@x]](f.png)\n", Options::default()).is_err());
        assert!(to_typst_marked("a \u{E000}\n", Options::default()).is_err());
    }

    fn inlines_of(src: &str) -> Vec<Inline> {
        match read(src, Options::default()).unwrap().remove(0) {
            Block::Para(x) | Block::Plain(x) => x,
            b => panic!("{b:?}"),
        }
    }

    #[test]
    fn what_pandoc_might_read_otherwise_is_left_to_it() {
        let opts = Options::default();
        for md in [
            "- a <div>b</div>\n",                                      // a block tag inside a list's line
            "<div>\n- a\n  </div>\n",
            "<div\n",
            "$\\R$\n\n\\newcommand{\\R}{x}\n",                        // defined after its use
            "\\newcommand{\\f}[1]{#1}\n\nThe \\f x\n",                // it would take the x
            "\\newcommand{\\f}{\\f}\n\n$\\f$\n",                     // calls itself
            "\\newcommand{\\f}[1]{#1\n\nx\n",
        ] {
            assert!(to_typst(md, opts).is_err(), "{md:?}");
        }
        assert!(to_typst("a <span>b</span> <!-- <div> -->\n", opts).is_ok());
    }

    #[test]
    fn formulas_it_cannot_read_are_left_to_pandoc() {
        let opts = Options::default();
        assert!(to_typst("$\\unknowncommand{x}$\n", opts).is_err());
        assert!(to_typst("$\\alpha$\n", opts).is_ok());
    }
}
