//! Markdown blocks: pandoc's Markdown as Octavo writes and passes it, read line by line.
//! What a block holds as text is read into inlines afterwards (`inlines.rs`), once every footnote
//! and link reference in the document is known.

use std::collections::HashMap;

use super::ast::{Align, Attr, ListDelim, ListStyle};
use super::{attr, html};

/// A block before its text is read into inlines.
#[derive(Clone, Debug)]
pub enum RBlock {
    /// Paragraph text; `plain` = in a tight list item.
    Para { text: String, plain: bool },
    LineBlock(Vec<String>),
    CodeBlock(Attr, String),
    RawBlock(String, String),
    BlockQuote(Vec<RBlock>),
    OrderedList(usize, ListStyle, ListDelim, Vec<Vec<RBlock>>),
    BulletList(Vec<Vec<RBlock>>),
    DefinitionList(Vec<(String, Vec<Vec<RBlock>>)>),
    Header(usize, Attr, String),
    HorizontalRule,
    Table(RTable),
    Div(Attr, Vec<RBlock>),
}

#[derive(Clone, Debug)]
pub struct RTable {
    pub caption: String,
    pub attr: Attr,
    pub aligns: Vec<Align>,
    pub widths: Vec<Option<f64>>,
    pub head: Option<Vec<String>>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Default)]
pub struct Defs {
    /// Footnotes by label, read as blocks.
    pub notes: HashMap<String, Vec<RBlock>>,
    /// Link references by lower-cased label: (url, title).
    pub links: HashMap<String, (String, String)>,
    /// Something this reader does not read as pandoc does (an HTML block): the document is left
    /// to pandoc.
    pub unsupported: Option<String>,
    /// The macros defined in the document, for its formulas.
    pub macros: super::macros::Macros,
    /// YAML metadata blocks after the front matter, as written (`---` to `---` or `...`).
    pub meta: Vec<String>,
}

/// A YAML metadata block starting at line `i` (pandoc's: `---` after a blank line or at the
/// start, not followed by a blank line, closed by `---` or `...`): the closing line.
fn yaml_block(lines: &[&str], i: usize) -> Option<usize> {
    if lines[i].trim_end() != "---" || (i > 0 && !is_blank(lines[i - 1])) {
        return None;
    }
    if lines.get(i + 1).is_none_or(|l| is_blank(l)) {
        return None;
    }
    (i + 1..lines.len()).find(|&j| matches!(lines[j].trim_end(), "---" | "..."))
}

/// Whether a block's lines read as a YAML mapping (`key: …` first); anything else is left to
/// pandoc.
fn is_yaml_mapping(lines: &[&str]) -> bool {
    let first = lines.iter().find(|l| !is_blank(l) && !l.trim_start().starts_with('#'));
    first.is_some_and(|l| {
        let k: String = l.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-')).collect();
        !k.is_empty() && l[k.len()..].trim_start().starts_with(':')
    })
}

/// Tabs to spaces (stops every 4), as pandoc does before reading.
pub fn expand_tabs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split('\n') {
        let mut col = 0;
        for c in line.chars() {
            if c == '\t' {
                let n = 4 - col % 4;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            } else {
                out.push(c);
                col += 1;
            }
        }
        out.push('\n');
    }
    out.pop();
    out
}

fn indent(line: &str) -> usize {
    line.chars().take_while(|&c| c == ' ').count()
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// Remove up to `n` leading spaces.
fn dedent(line: &str, n: usize) -> &str {
    let k = indent(line).min(n);
    &line[k..]
}

pub struct Parser<'a> {
    pub defs: &'a mut Defs,
    /// How many fenced divs are open around the text being read: inside one, a `:::` line
    /// closes it (and ends a paragraph); outside, it is text.
    pub in_div: usize,
    /// How many `<div>`s are open around it.
    pub in_html: usize,
}

/// What ends the blocks being read, besides the end of the text.
#[derive(Clone, Copy, PartialEq)]
enum Until {
    End,
    /// `:::`
    Fence,
    /// `</div>`
    Html,
}

impl Parser<'_> {
    /// Blocks of `lines`. `in_list`: inside a list item (a list may then start without a blank line).
    pub fn blocks(&mut self, lines: &[&str], in_list: bool) -> Vec<RBlock> {
        self.blocks_until(lines, 0, in_list, Until::End).0
    }

    /// Blocks from line `from`, until a line closing the div (`until`) begins a block
    /// (returned: the blocks and that line, or the end).
    fn blocks_until(&mut self, lines: &[&str], from: usize, in_list: bool, until: Until) -> (Vec<RBlock>, usize) {
        let mut out = Vec::new();
        let mut i = from;
        while i < lines.len() {
            if is_blank(lines[i]) {
                i += 1;
                continue;
            }
            if until == Until::Fence && is_div_close(lines[i]) {
                return (out, i);
            }
            if self.in_html > 0 && html::on_line(lines[i]).is_some_and(|t| t.close && t.name == "div") {
                if until != Until::Html {
                    // `</div>` inside a list, a quotation or a `:::` div the `<div>` is outside of
                    self.defs.unsupported.get_or_insert_with(|| "a </div> inside another block".into());
                }
                return (out, i);
            }
            let (block, next) = self.block(lines, i, in_list);
            if let Some(b) = block {
                out.push(b);
            }
            i = next.max(i + 1);
        }
        (out, lines.len())
    }

    fn block(&mut self, lines: &[&str], i: usize, in_list: bool) -> (Option<RBlock>, usize) {
        let line = lines[i];
        let ind = indent(line);
        if let Some(tag) = html::on_line(line) {
            if tag.name != "div" || tag.close {
                return (None, i + 1);
            }
            self.in_html += 1;
            let (inner, j) = self.blocks_until(lines, i + 1, false, Until::Html);
            self.in_html -= 1;
            return (Some(RBlock::Div(tag.attr, inner)), j + 1);
        }
        if ind >= 4 {
            if i > 0 && html::on_line(lines[i - 1]).is_some() {
                self.defs.unsupported.get_or_insert_with(|| "an indented line right after an HTML tag".into());
            }
            return self.indented_code(lines, i);
        }
        let t = &line[ind..];
        if let Some(r) = self.fenced_code(lines, i) {
            return r;
        }
        if let Some(r) = self.fenced_div(lines, i) {
            return r;
        }
        if let Some(r) = atx_header(t) {
            return (Some(r), i + 1);
        }
        if let Some(end) = yaml_block(lines, i) {
            // a metadata block later in the document (pandoc reads it into the metadata, so it
            // writes nothing); the caller hands it to citeproc with the front matter
            if in_list || self.in_div > 0 || !is_yaml_mapping(&lines[i + 1..end]) {
                self.defs.unsupported.get_or_insert_with(|| "a metadata block here".into());
            }
            self.defs.meta.push(lines[i..=end].join("\n"));
            return (None, end + 1);
        }
        if is_rule(t) {
            return (Some(RBlock::HorizontalRule), i + 1);
        }
        if t.starts_with('>') {
            return self.block_quote(lines, i);
        }
        if starts_list(t, in_list) {
            return self.list(lines, i);
        }
        if let Some(r) = self.note_def(lines, i) {
            return r;
        }
        if let Some(r) = self.link_def(t) {
            return (r, i + 1);
        }
        if t.starts_with("<!--")
            && let Some((j, after)) = comment_end(lines, i, ind)
        {
            let rest = lines[j][after..].trim_start();
            if rest.is_empty() {
                return (Some(RBlock::RawBlock("html".into(), lines[i..=j].join("\n"))), j + 1);
            }
            // what follows on the line begins a block of its own
            let mut more = vec![rest];
            more.extend_from_slice(&lines[j + 1..]);
            let (block, next) = self.block(&more, 0, in_list);
            return (block, j + next.max(1));
        }
        if let Some(r) = raw_tex_block(lines, i) {
            return r;
        }
        if t.starts_with("| ") || t == "|" {
            if let Some(r) = self.pipe_table(lines, i) {
                return r;
            }
            return line_block(lines, i);
        }
        if let Some(r) = self.pipe_table(lines, i) {
            return r;
        }
        if let Some(r) = self.definition_list(lines, i) {
            return r;
        }
        self.paragraph(lines, i, in_list)
    }

    fn indented_code(&mut self, lines: &[&str], i: usize) -> (Option<RBlock>, usize) {
        let mut j = i;
        let mut body: Vec<&str> = Vec::new();
        while j < lines.len() && (indent(lines[j]) >= 4 || is_blank(lines[j])) {
            body.push(dedent(lines[j], 4));
            j += 1;
        }
        while body.last().is_some_and(|l| is_blank(l)) {
            body.pop();
            j -= 1;
        }
        (Some(RBlock::CodeBlock(Attr::default(), body.join("\n"))), j)
    }

    fn fenced_code(&mut self, lines: &[&str], i: usize) -> Option<(Option<RBlock>, usize)> {
        let line = lines[i];
        let ind = indent(line);
        let t = &line[ind..];
        let c = t.chars().next()?;
        if c != '`' && c != '~' {
            return None;
        }
        let n = t.chars().take_while(|&x| x == c).count();
        if n < 3 {
            return None;
        }
        let info = t[n..].trim();
        if c == '`' && info.contains('`') {
            return None;
        }
        let mut j = i + 1;
        let mut body = Vec::new();
        while j < lines.len() {
            let l = lines[j];
            let lt = l.trim_start();
            if indent(l) < 4 {
                let k = lt.chars().take_while(|&x| x == c).count();
                if k >= n && lt[k..].trim().is_empty() {
                    break;
                }
            }
            body.push(dedent(l, ind));
            j += 1;
        }
        // a fence never closed is text
        if j >= lines.len() {
            return None;
        }
        let code = body.join("\n");
        let block = if let Some(fmt) = info.strip_prefix("{=").and_then(|s| s.strip_suffix('}')) {
            RBlock::RawBlock(fmt.trim().to_string(), code)
        } else if info.starts_with('{') {
            RBlock::CodeBlock(attr::parse(info).map(|(a, _)| a).unwrap_or_default(), code)
        } else {
            let mut a = Attr::default();
            let word: String = info.split_whitespace().next().unwrap_or("").to_string();
            let rest = info[word.len()..].trim();
            if !word.is_empty() {
                a.classes.push(word.trim_start_matches('.').to_string());
            }
            if let Some((b, _)) = attr::parse(rest) {
                a.id = b.id;
                a.classes.extend(b.classes);
                a.kv = b.kv;
            }
            RBlock::CodeBlock(a, code)
        };
        Some((Some(block), (j + 1).min(lines.len().max(j + 1))))
    }

    fn fenced_div(&mut self, lines: &[&str], i: usize) -> Option<(Option<RBlock>, usize)> {
        let a = div_open(lines[i])?;
        // its blocks, read until a `:::` begins one; one never closed ends with the text it is in
        self.in_div += 1;
        let (inner, j) = self.blocks_until(lines, i + 1, false, Until::Fence);
        self.in_div -= 1;
        Some((Some(RBlock::Div(a, inner)), (j + 1).min(lines.len().max(j))))
    }

    fn block_quote(&mut self, lines: &[&str], i: usize) -> (Option<RBlock>, usize) {
        let mut j = i;
        let mut body: Vec<&str> = Vec::new();
        while j < lines.len() {
            let l = lines[j];
            let t = l.trim_start();
            if let Some(rest) = t.strip_prefix('>') {
                body.push(rest.strip_prefix(' ').unwrap_or(rest));
            } else if !is_blank(l)
                && body.last().is_some_and(|b| !is_blank(b))
                && html::on_line(l).is_none()
                && indent(l) < 4
                && !(self.in_div > 0 && is_div_close(l))
            {
                body.push(l); // lazy continuation
            } else {
                break;
            }
            j += 1;
        }
        (Some(RBlock::BlockQuote(self.blocks(&body, false))), j)
    }

    fn list(&mut self, lines: &[&str], i: usize) -> (Option<RBlock>, usize) {
        let first = list_marker(&lines[i][indent(lines[i])..]).expect("a list marker");
        let mut items: Vec<Vec<String>> = Vec::new();
        let mut loose = false;
        let mut j = i;
        let mut base_style = None;
        loop {
            if j >= lines.len() {
                break;
            }
            let ind = indent(lines[j]);
            let Some(m) = list_marker(&lines[j][ind..]) else { break };
            if !m.same_list(&first) {
                break;
            }
            if base_style.is_none() {
                base_style = Some(m.clone());
            }
            let content_col = ind + m.width;
            let mut item: Vec<String> = vec![task_box(&lines[j][content_col.min(lines[j].len())..])];
            j += 1;
            let mut blank_run = 0;
            while j < lines.len() {
                let l = lines[j];
                if is_blank(l) {
                    blank_run += 1;
                    j += 1;
                    continue;
                }
                let li = indent(l);
                if blank_run > 0 {
                    if li >= content_col || li >= 4 {
                        for _ in 0..blank_run {
                            item.push(String::new());
                        }
                        blank_run = 0;
                        item.push(dedent(l, content_col).to_string());
                        j += 1;
                        continue;
                    }
                    break;
                }
                if li >= content_col {
                    item.push(dedent(l, content_col).to_string());
                    j += 1;
                    continue;
                }
                if item.last().is_some_and(|x| !is_blank(x)) && html::on_line(l).is_some_and(|t| !t.close || t.glued) {
                    self.defs.unsupported.get_or_insert_with(|| "an HTML block right after an item's text".into());
                }
                // a new item of this list (or any list marker) ends the item
                if list_marker(&l[li..]).is_some() {
                    break;
                }
                // lazy continuation of a paragraph
                if item.last().is_some_and(|x| !is_blank(x))
                    && html::on_line(l).is_none()
                    && !(ends_lazy_line(&l[li..]) && (fence_start(&l[li..]).is_none() || fence_closes(lines, j)))
                    && !(self.in_div > 0 && is_div_close(l))
                {
                    // the whole line: its indentation is kept inside inline code
                    item.push(l.to_string());
                    j += 1;
                    continue;
                }
                break;
            }
            let ended_blank = blank_run > 0;
            let next_is_item = j < lines.len()
                && list_marker(&lines[j][indent(lines[j])..]).is_some_and(|m| m.same_list(&first));
            // a blank line makes the list loose unless a list inside the item takes it
            if item_has_loose_blank(&item, ended_blank && next_is_item) || text_then_fence(&item) {
                loose = true;
            }
            items.push(item);
            if ended_blank && !next_is_item {
                // the list ends; the blank lines are not its own
                j -= blank_run;
                break;
            }
        }
        let mut parsed: Vec<Vec<RBlock>> = Vec::new();
        for item in &items {
            if item.windows(2).any(|w| !is_blank(&w[0]) && html::on_line(&w[0]).is_none() && html::on_line(&w[1]).is_some_and(|t| !t.close)) {
                // whether the list is then tight is not known
                self.defs.unsupported.get_or_insert_with(|| "an HTML block right after an item's text".into());
            }
            let refs: Vec<&str> = item.iter().map(String::as_str).collect();
            parsed.push(self.blocks(&refs, true));
        }
        for item in &mut parsed {
            for b in item.iter_mut() {
                if let RBlock::Para { plain, .. } = b {
                    *plain = !loose;
                }
            }
        }
        let m = base_style.expect("one item");
        let block = match m.kind {
            MarkerKind::Bullet => RBlock::BulletList(parsed),
            MarkerKind::Ordered(start, style, delim) => RBlock::OrderedList(start, style, delim, parsed),
        };
        (Some(block), j)
    }

    fn note_def(&mut self, lines: &[&str], i: usize) -> Option<(Option<RBlock>, usize)> {
        let t = lines[i].trim_start();
        let rest = t.strip_prefix("[^")?;
        let close = rest.find("]:")?;
        let label = &rest[..close];
        if label.is_empty() || label.contains(char::is_whitespace) || label.contains(']') {
            return None;
        }
        let first = rest[close + 2..].trim_start();
        let mut body: Vec<String> = vec![first.to_string()];
        let mut j = i + 1;
        let mut blank_run = 0;
        while j < lines.len() {
            let l = lines[j];
            if is_blank(l) {
                blank_run += 1;
                j += 1;
                continue;
            }
            if indent(l) >= 4 {
                for _ in 0..blank_run {
                    body.push(String::new());
                }
                blank_run = 0;
                body.push(dedent(l, 4).to_string());
                j += 1;
                continue;
            }
            if blank_run == 0 && html::on_line(l).is_none() && !starts_block(l.trim_start()) && !l.trim_start().starts_with("[^") {
                body.push(l.trim_start().to_string());
                j += 1;
                continue;
            }
            break;
        }
        let j = j - blank_run;
        let refs: Vec<&str> = body.iter().map(String::as_str).collect();
        let blocks = self.blocks(&refs, false);
        self.defs.notes.entry(label.to_string()).or_insert(blocks);
        Some((None, j))
    }

    fn link_def(&mut self, t: &str) -> Option<Option<RBlock>> {
        let rest = t.strip_prefix('[')?;
        if rest.starts_with('^') {
            return None;
        }
        let close = rest.find("]:")?;
        let label = &rest[..close];
        if label.is_empty() {
            return None;
        }
        let after = rest[close + 2..].trim();
        let (url, title) = match after.split_once(char::is_whitespace) {
            Some((u, t)) => (u, t.trim()),
            None => (after, ""),
        };
        if url.is_empty() {
            return None;
        }
        let url = url.trim_start_matches('<').trim_end_matches('>');
        let title = title
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| title.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .or_else(|| title.strip_prefix('(').and_then(|s| s.strip_suffix(')')))
            .unwrap_or(title);
        self.defs
            .links
            .entry(label.to_lowercase())
            .or_insert((url.to_string(), title.to_string()));
        Some(None)
    }

    fn pipe_table(&mut self, lines: &[&str], i: usize) -> Option<(Option<RBlock>, usize)> {
        // a caption may come before the table (`: caption` / `Table: caption`)
        let (caption_before, start) = match caption_line(lines[i]) {
            Some(c) if i + 1 < lines.len() && is_blank(lines[i + 1]) => {
                let mut k = i + 1;
                while k < lines.len() && is_blank(lines[k]) {
                    k += 1;
                }
                (Some(c), k)
            }
            _ => (None, i),
        };
        if start + 1 >= lines.len() {
            return None;
        }
        let head_line = lines[start];
        let sep = lines[start + 1];
        if !head_line.contains('|') || !is_pipe_separator(sep) {
            return None;
        }
        let aligns: Vec<Align> = pipe_cells(sep)
            .iter()
            .map(|c| {
                let c = c.trim();
                match (c.starts_with(':'), c.ends_with(':')) {
                    (true, true) => Align::Center,
                    (true, false) => Align::Left,
                    (false, true) => Align::Right,
                    _ => Align::Default,
                }
            })
            .collect();
        let head = pipe_cells(head_line);
        let mut rows = Vec::new();
        let mut j = start + 2;
        while j < lines.len() && !is_blank(lines[j]) && lines[j].contains('|') {
            rows.push(pipe_cells(lines[j]));
            j += 1;
        }
        // widths: a line of the table wider than the page (72 columns; East Asian characters
        // count two) gives widths relative to the separator's dashes
        let wide = lines[start..j].iter().any(|l| {
            l.trim_end().chars().map(|c| if super::inlines::is_east_asian(c) { 2 } else { 1 }).sum::<usize>() > 72
        });
        let widths = if wide {
            let dashes: Vec<usize> = pipe_cells(sep).iter().map(|c| c.trim().len()).collect();
            let total: usize = dashes.iter().sum();
            dashes.iter().map(|d| Some(*d as f64 / total as f64)).collect()
        } else {
            vec![None; aligns.len()]
        };
        let mut caption = caption_before.unwrap_or_default();
        let mut end = j;
        if caption.is_empty() {
            let mut k = j;
            while k < lines.len() && is_blank(lines[k]) {
                k += 1;
            }
            if k < lines.len() && k > j && let Some(c) = caption_line(lines[k]) {
                caption = c;
                end = k + 1;
                while end < lines.len() && !is_blank(lines[end]) {
                    caption.push('\n');
                    caption.push_str(lines[end].trim());
                    end += 1;
                }
            }
        }
        let (caption, attr) = split_trailing_attr(&caption);
        let ncols = aligns.len();
        let fit = |mut v: Vec<String>| {
            v.resize(ncols, String::new());
            v
        };
        let head = if head.iter().all(|c| c.trim().is_empty()) { None } else { Some(fit(head)) };
        Some((
            Some(RBlock::Table(RTable {
                caption,
                attr,
                aligns,
                widths,
                head,
                rows: rows.into_iter().map(fit).collect(),
            })),
            end,
        ))
    }

    fn definition_list(&mut self, lines: &[&str], i: usize) -> Option<(Option<RBlock>, usize)> {
        // Term\n:   definition (only the simple form)
        let mut j = i;
        let mut items = Vec::new();
        loop {
            if j + 1 >= lines.len() || is_blank(lines[j]) {
                break;
            }
            let term = lines[j];
            let mut k = j + 1;
            if k < lines.len() && is_blank(lines[k]) {
                k += 1;
            }
            let def_start = |l: &str| {
                let t = l.trim_start();
                (t.starts_with(':') || t.starts_with('~')) && t[1..].starts_with(char::is_whitespace)
            };
            if k >= lines.len() || !def_start(lines[k]) {
                break;
            }
            let mut defs = Vec::new();
            while k < lines.len() && def_start(lines[k]) {
                let after_blank = is_blank(lines[k - 1]);
                let t = lines[k].trim_start();
                let body0 = t[1..].trim_start();
                let col = lines[k].len() - body0.len();
                let mut body = vec![body0.to_string()];
                k += 1;
                // what follows: lines indented four, blank lines before more of them, and lines
                // continuing its paragraph
                let more_after_blank = |k: usize| {
                    let mut m = k;
                    while m < lines.len() && is_blank(lines[m]) {
                        m += 1;
                    }
                    m < lines.len() && indent(lines[m]) >= 4
                };
                while k < lines.len()
                    && ((!is_blank(lines[k]) && indent(lines[k]) >= 4)
                        || (is_blank(lines[k]) && more_after_blank(k))
                        || (!is_blank(lines[k])
                            && !def_start(lines[k])
                            && body.last().is_some_and(|b| !b.is_empty())
                            && indent(lines[k]) > 0))
                {
                    body.push(dedent(lines[k], col.min(4)).to_string());
                    k += 1;
                }
                let refs: Vec<&str> = body.iter().map(String::as_str).collect();
                let mut def = self.blocks(&refs, true);
                if !after_blank && let Some(RBlock::Para { plain, .. }) = def.first_mut() {
                    *plain = true;
                }
                defs.push(def);
                while k < lines.len() && is_blank(lines[k]) && k + 1 < lines.len() && def_start(lines[k + 1]) {
                    k += 1;
                }
            }
            items.push((term.trim().to_string(), defs));
            j = k;
            while j < lines.len() && is_blank(lines[j]) {
                j += 1;
            }
            if j >= lines.len() {
                break;
            }
        }
        if items.is_empty() {
            return None;
        }
        Some((Some(RBlock::DefinitionList(items)), j))
    }

    fn paragraph(&mut self, lines: &[&str], i: usize, in_list: bool) -> (Option<RBlock>, usize) {
        let mut j = i + 1;
        let mut plain = false;
        // a comment opened in the paragraph goes on over blank lines
        while let Some((end, _)) = open_comment(lines[j - 1]).and_then(|k| comment_end(lines, j - 1, k)) {
            j = end + 1;
        }
        while j < lines.len() {
            let l = lines[j];
            if is_blank(l) {
                break;
            }
            if let Some(tag) = html::on_line(l) {
                // (only `</div>` on a line of its own leaves a paragraph)
                plain = tag.glued || indent(l) > 0 || !tag.close || tag.name != "div";
                break;
            }
            let t = l.trim_start();
            if fence_start(t).is_some() && fence_closes(lines, j) {
                break;
            }
            if self.in_div > 0 && is_div_close(l) {
                break;
            }
            if in_list && list_marker(t).is_some() {
                break;
            }
            // Setext heading underline
            if j == i + 1 && indent(l) < 4 && is_setext(t) {
                let level = if t.starts_with('=') { 1 } else { 2 };
                let (text, a) = split_trailing_attr(lines[i].trim());
                return (Some(RBlock::Header(level, a, text)), j + 1);
            }
            j += 1;
            while let Some((end, _)) = open_comment(lines[j - 1]).and_then(|k| comment_end(lines, j - 1, k)) {
                j = end + 1;
            }
        }
        // the lines' indentation stays (it is kept inside inline code)
        let text: Vec<&str> =
            lines[i..j].iter().enumerate().map(|(k, l)| if k == 0 { l.trim_start() } else { l }).collect();
        let text = text.join("\n");
        // a paragraph that is only a table caption line is not one (handled by tables)
        (Some(RBlock::Para { text, plain }), j)
    }
}

/// Within an item's lines (already relative to the item), whether a blank line follows a block that
/// is not a list: pandoc then makes the list loose. A blank line after a nested list belongs to
/// that list. `ended_blank`: the item is followed by blank lines and then the next item.
fn item_has_loose_blank(item: &[String], ended_blank: bool) -> bool {
    let mut in_list = false;
    let mut prev_blank = false;
    let mut in_code: Option<(char, usize)> = None;
    for (k, l) in item.iter().enumerate() {
        if is_blank(l) {
            if in_code.is_none() && !prev_blank && !in_list {
                // a blank line after a non-list block: loose if anything of the list follows
                return true;
            }
            prev_blank = true;
            continue;
        }
        let ind = indent(l);
        let t = &l[ind..];
        if let Some((c, n)) = in_code {
            let m = t.chars().take_while(|&x| x == c).count();
            if m >= n && t[m..].trim().is_empty() {
                in_code = None;
            }
        } else if ind == 0 {
            if k > 0 && list_marker(t).is_some() {
                in_list = true;
            } else if prev_blank || k == 0 {
                in_list = false;
                if let Some(f) = fence_start(t) {
                    in_code = Some(f);
                }
            } else if let Some(f) = fence_start(t) {
                in_code = Some(f);
            }
        } else if !in_list && let Some(f) = fence_start(t) {
            in_code = Some(f);
        }
        prev_blank = false;
    }
    ended_blank && !in_list && !prev_blank
}

fn is_setext(t: &str) -> bool {
    let t = t.trim_end();
    !t.is_empty() && (t.chars().all(|c| c == '=') || t.chars().all(|c| c == '-'))
}

/// A paragraph in the item ended by a code fence with no blank line between: pandoc makes it a
/// full paragraph, and the list loose.
fn text_then_fence(item: &[String]) -> bool {
    let lines: Vec<&str> = item.iter().map(String::as_str).collect();
    let mut in_code: Option<(char, usize)> = None;
    for k in 0..lines.len() {
        let t = lines[k].trim_start();
        if let Some((c, n)) = in_code {
            let m = t.chars().take_while(|&x| x == c).count();
            if m >= n && t[m..].trim().is_empty() {
                in_code = None;
            }
            continue;
        }
        // a list inside the item: its own items are its own business
        if k > 0 && indent(lines[k]) < 4 && list_marker(t).is_some() {
            return false;
        }
        if let Some(f) = fence_start(t)
            && fence_closes(&lines, k)
        {
            if k > 0 && !is_blank(lines[k - 1]) {
                return true;
            }
            in_code = Some(f);
        }
    }
    false
}

/// Whether the fence opened on line `i` is closed later.
fn fence_closes(lines: &[&str], i: usize) -> bool {
    let Some((c, n)) = fence_start(lines[i].trim_start()) else { return false };
    lines[i + 1..].iter().any(|l| {
        let t = l.trim_start();
        indent(l) < 4 && {
            let k = t.chars().take_while(|&x| x == c).count();
            k >= n && t[k..].trim().is_empty()
        }
    })
}

/// What ends a list item's paragraph continued without indentation (a heading, quote mark or
/// div fence does not: it is read as text).
fn ends_lazy_line(t: &str) -> bool {
    // (a div's fences are text here: the div around the list was cut out before it was read)
    fence_start(t).is_some() || is_rule(t)
}

fn starts_block(t: &str) -> bool {
    t.starts_with('>') || t.starts_with('#') || fence_start(t).is_some() || is_rule(t) || div_open(t).is_some()
        || is_div_close(t)
}

fn fence_start(t: &str) -> Option<(char, usize)> {
    let c = t.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|&x| x == c).count();
    if n < 3 || (c == '`' && t[n..].contains('`')) {
        return None;
    }
    Some((c, n))
}

fn div_open(line: &str) -> Option<Attr> {
    let t = line.trim_start();
    if indent(line) >= 4 {
        return None;
    }
    let n = t.chars().take_while(|&c| c == ':').count();
    if n < 3 {
        return None;
    }
    let ascii = [' ', '\t'];
    let rest = t[n..].trim_matches(ascii).trim_end_matches(':').trim_matches(ascii);
    if rest.is_empty() {
        return None;
    }
    // attributes; else one word is the class, braces and all (`:::{x}` has class `{x}`)
    if rest.starts_with('{')
        && let Some((a, used)) = attr::parse(rest)
    {
        if rest[used..].trim().is_empty() {
            return Some(a);
        }
        return None;
    }
    if rest.contains(ascii) {
        return None;
    }
    Some(Attr { classes: vec![rest.to_string()], ..Default::default() })
}

fn is_div_close(line: &str) -> bool {
    // only ASCII spaces around it (`:::` and an ideographic space is text)
    let t = line.trim_matches([' ', '\t']);
    indent(line) < 4 && t.len() >= 3 && t.chars().all(|c| c == ':')
}

fn atx_header(t: &str) -> Option<RBlock> {
    let n = t.chars().take_while(|&c| c == '#').count();
    if n == 0 || n > 6 {
        return None;
    }
    let rest = &t[n..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let mut text = rest.trim().to_string();
    let (body, a) = split_trailing_attr(&text);
    text = body;
    // closing #s
    let trimmed = text.trim_end_matches('#');
    if trimmed.len() != text.len() && (trimmed.is_empty() || trimmed.ends_with(' ')) {
        text = trimmed.trim_end().to_string();
    }
    Some(RBlock::Header(n, a, text))
}

/// `text {#id .class}` -> (text, attr). Without a trailing attribute block, the text as it is.
pub fn split_trailing_attr(s: &str) -> (String, Attr) {
    let st = s.trim_end();
    if st.ends_with('}')
        && let Some(open) = st.rfind('{')
        && let Some((a, used)) = attr::parse(&st[open..])
        && open + used == st.len()
        && !st[..open].ends_with('\\')
        && !st[..open].ends_with(']')
    {
        return (st[..open].trim_end().to_string(), a);
    }
    (s.to_string(), Attr::default())
}

fn is_rule(t: &str) -> bool {
    let t = t.trim_end();
    let Some(c) = t.chars().next() else { return false };
    if c != '-' && c != '*' && c != '_' {
        return false;
    }
    t.chars().filter(|&x| x == c).count() >= 3 && t.chars().all(|x| x == c || x == ' ')
}

#[derive(Clone, Debug)]
enum MarkerKind {
    Bullet,
    Ordered(usize, ListStyle, ListDelim),
}

/// A task item's box (`[ ]`, `[x]`) as the character pandoc gives it.
fn task_box(first: &str) -> String {
    for (mark, ch) in [("[ ]", "☐"), ("[x]", "☒"), ("[X]", "☒")] {
        if let Some(rest) = first.strip_prefix(mark)
            && (rest.is_empty() || rest.starts_with(' '))
        {
            return format!("{ch}{rest}");
        }
    }
    first.to_string()
}

/// A list begins here. Inside a list item an ordered list must start at 1 (`- 4. x` is text).
fn starts_list(t: &str, in_list: bool) -> bool {
    match list_marker(t) {
        Some(Marker { kind: MarkerKind::Ordered(start, ..), .. }) if in_list => start == 1,
        Some(_) => true,
        None => false,
    }
}

#[derive(Clone, Debug)]
struct Marker {
    kind: MarkerKind,
    /// From the marker to the item's text.
    width: usize,
}

impl Marker {
    fn same_list(&self, other: &Marker) -> bool {
        match (&self.kind, &other.kind) {
            (MarkerKind::Bullet, MarkerKind::Bullet) => true,
            (MarkerKind::Ordered(_, s1, d1), MarkerKind::Ordered(_, s2, d2)) => {
                d1 == d2 && (s1 == s2 || *s1 == ListStyle::Default || *s2 == ListStyle::Default)
            }
            _ => false,
        }
    }
}

fn roman(s: &str) -> Option<usize> {
    let v = |c| match c {
        'i' | 'I' => Some(1),
        'v' | 'V' => Some(5),
        'x' | 'X' => Some(10),
        'l' | 'L' => Some(50),
        'c' | 'C' => Some(100),
        'd' | 'D' => Some(500),
        'm' | 'M' => Some(1000),
        _ => None,
    };
    let vals: Option<Vec<usize>> = s.chars().map(v).collect();
    let vals = vals?;
    let mut total: i64 = 0;
    for (i, &x) in vals.iter().enumerate() {
        if vals.get(i + 1).is_some_and(|&n| n > x) {
            total -= x as i64;
        } else {
            total += x as i64;
        }
    }
    usize::try_from(total).ok()
}

/// A list marker at the start of `t` (already without its indentation).
fn list_marker(t: &str) -> Option<Marker> {
    let space_after = |rest: &str| -> Option<usize> {
        if rest.is_empty() {
            return Some(0);
        }
        if !rest.starts_with(' ') {
            return None;
        }
        let n = rest.chars().take_while(|&c| c == ' ').count();
        if rest.trim().is_empty() {
            return Some(1);
        }
        Some(if n > 4 { 1 } else { n })
    };
    let c = t.chars().next()?;
    if (c == '-' || c == '+' || c == '*') && !is_rule(t) {
        let sp = space_after(&t[1..])?;
        return Some(Marker { kind: MarkerKind::Bullet, width: 1 + sp });
    }
    // ordered: (n) n. n) #. letters romans
    let (body, open) = match t.strip_prefix('(') {
        Some(r) => (r, 1),
        None => (t, 0),
    };
    let tok: String = body.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '#').collect();
    if tok.is_empty() || tok.len() > 9 {
        return None;
    }
    let after = &body[tok.len()..];
    let (delim, dlen) = if open == 1 {
        if after.starts_with(')') { (ListDelim::TwoParens, 1) } else { return None }
    } else if after.starts_with('.') {
        (ListDelim::Period, 1)
    } else if after.starts_with(')') {
        (ListDelim::OneParen, 1)
    } else {
        return None;
    };
    let rest = &after[dlen..];
    let (start, style) = if tok == "#" {
        (1, ListStyle::Default)
    } else if tok.chars().all(|c| c.is_ascii_digit()) {
        (tok.parse().ok()?, ListStyle::Decimal)
    } else if tok.len() == 1 && tok.chars().all(|c| c.is_ascii_lowercase()) && tok != "i" {
        ((tok.as_bytes()[0] - b'a') as usize + 1, ListStyle::LowerAlpha)
    } else if tok.len() == 1 && tok.chars().all(|c| c.is_ascii_uppercase()) && tok != "I" {
        // an uppercase letter with a period needs two spaces (so initials are not lists)
        if delim == ListDelim::Period && !rest.starts_with("  ") {
            return None;
        }
        ((tok.as_bytes()[0] - b'A') as usize + 1, ListStyle::UpperAlpha)
    } else if tok.chars().all(|c| "ivxlcdm".contains(c)) {
        (roman(&tok)?, ListStyle::LowerRoman)
    } else if tok.chars().all(|c| "IVXLCDM".contains(c)) {
        if delim == ListDelim::Period && !rest.starts_with("  ") {
            return None;
        }
        (roman(&tok)?, ListStyle::UpperRoman)
    } else {
        return None;
    };
    let sp = space_after(rest)?;
    if sp == 0 && !rest.is_empty() {
        return None;
    }
    let delim = if style == ListStyle::Default { ListDelim::Default } else { delim };
    Some(Marker { kind: MarkerKind::Ordered(start, style, delim), width: open + tok.len() + dlen + sp.max(1) })
}

/// The line a comment opened in `lines[i]` (at byte `from`) ends on, and where after its `-->`.
fn comment_end(lines: &[&str], i: usize, from: usize) -> Option<(usize, usize)> {
    if let Some(k) = lines[i][from + 4..].find("-->") {
        return Some((i, from + 4 + k + 3));
    }
    (i + 1..lines.len()).find_map(|j| lines[j].find("-->").map(|k| (j, k + 3)))
}

/// A comment still open at the end of a paragraph's line (none inside a code span): where it began.
fn open_comment(line: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(k) = line[from..].find("<!--").map(|k| from + k) {
        match line[k + 4..].find("-->") {
            Some(e) => from = k + 4 + e + 3,
            None => return line[..k].matches('`').count().is_multiple_of(2).then_some(k),
        }
    }
    None
}

/// A LaTeX block: `\begin{x}…\end{x}`, or a line of commands (`\newcommand…`).
fn raw_tex_block(lines: &[&str], i: usize) -> Option<(Option<RBlock>, usize)> {
    let t = lines[i].trim_start();
    if !t.starts_with('\\') || !t[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    if let Some(rest) = t.strip_prefix("\\begin{") {
        let env = rest.split('}').next()?;
        let end = format!("\\end{{{env}}}");
        let mut j = i;
        while j < lines.len() {
            if lines[j].contains(&end) {
                return Some((Some(RBlock::RawBlock("tex".into(), lines[i..=j].join("\n"))), j + 1));
            }
            j += 1;
        }
        return None;
    }
    let cmd: String = t[1..].chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if super::macros::defines(t) {
        return Some((Some(RBlock::RawBlock("tex".into(), t.trim_end().to_string())), i + 1));
    }
    // a line that is one command with its arguments (`\newpage`, `\foo[a]{x}`)
    let c: Vec<char> = t.trim_end().chars().collect();
    let mut k = 1 + cmd.chars().count();
    while k < c.len() {
        let close = match c[k] {
            '{' => '}',
            '[' => ']',
            _ => return None,
        };
        let open = c[k];
        let mut depth = 0;
        let mut end = None;
        for (m, &ch) in c.iter().enumerate().skip(k) {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth -= 1;
                if depth == 0 {
                    end = Some(m);
                    break;
                }
            }
        }
        k = end? + 1;
    }
    Some((Some(RBlock::RawBlock("tex".into(), t.trim_end().to_string())), i + 1))
}

fn line_block(lines: &[&str], i: usize) -> (Option<RBlock>, usize) {
    let mut j = i;
    let mut out: Vec<String> = Vec::new();
    while j < lines.len() {
        let t = lines[j];
        if let Some(rest) = t.strip_prefix("| ").or(if t == "|" { Some("") } else { None }) {
            out.push(rest.to_string());
        } else if !is_blank(t) && t.starts_with(' ') && !out.is_empty() {
            let last = out.last_mut().expect("a line");
            last.push(' ');
            last.push_str(t.trim());
        } else {
            break;
        }
        j += 1;
    }
    (Some(RBlock::LineBlock(out)), j)
}

fn is_pipe_separator(l: &str) -> bool {
    let t = l.trim();
    t.contains('-')
        && t.contains('|')
        && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn pipe_cells(l: &str) -> Vec<String> {
    let mut t = l.trim();
    if let Some(r) = t.strip_prefix('|') {
        t = r;
    }
    if t.ends_with('|') && !t.ends_with("\\|") {
        t = &t[..t.len() - 1];
    }
    let mut cells = Vec::new();
    let mut cur = String::new();
    let c: Vec<char> = t.chars().collect();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            // `\|` stays as written (a code span keeps the backslash; elsewhere it is a `|`)
            '\\' if c.get(i + 1) == Some(&'|') => {
                cur.push_str("\\|");
                i += 2;
            }
            // a code span (a run of backticks up to the same run) is taken whole
            '`' => {
                let n = c[i..].iter().take_while(|&&x| x == '`').count();
                let mut k = i + n;
                let mut end = None;
                while k < c.len() {
                    if c[k] == '`' {
                        let m = c[k..].iter().take_while(|&&x| x == '`').count();
                        if m == n {
                            end = Some(k + m);
                            break;
                        }
                        k += m;
                    } else {
                        k += 1;
                    }
                }
                let stop = end.unwrap_or(i + n);
                cur.extend(&c[i..stop]);
                i = stop;
            }
            '|' => {
                cells.push(cur.trim().to_string());
                cur.clear();
                i += 1;
            }
            ch => {
                cur.push(ch);
                i += 1;
            }
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn caption_line(l: &str) -> Option<String> {
    let t = l.trim_start();
    let rest = t.strip_prefix("Table:").or_else(|| t.strip_prefix("table:")).or_else(|| {
        let r = t.strip_prefix(':')?;
        if r.starts_with(' ') { Some(r) } else { None }
    })?;
    Some(rest.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        assert!(list_marker("- a").is_some());
        assert!(list_marker("1. a").is_some());
        assert!(list_marker("A. a").is_none());
        assert!(list_marker("(a) x").is_some());
        assert!(list_marker("2026年").is_none());
        assert!(list_marker("---").is_none());
    }
}
