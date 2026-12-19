//! Where each manuscript line went in the PDF, for the preview to follow the cursor exactly.
//!
//! For the preview only, `insert` puts a Typst comment `/*o:<line>*/` (as raw inline Typst) at
//! the start of each paragraph and list item of the manuscript. A comment adds nothing to the
//! layout, so the PDF is the one `octavo build` makes. After typesetting, `positions` walks the
//! pages' text: each run of glyphs knows where in the `.typ` it came from, and the comment just
//! before that place names the manuscript line. The first glyph right after a comment gives that
//! line's page and height. Headings get no comment: copies of them (table of contents, running
//! heads) would otherwise claim the line; the extension takes the next or previous mark for them.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use typst::layout::{Frame, FrameItem, Transform};
use typst_layout::PagedDocument;
use typst::syntax::{FileId, LinkedNode, Span};
use typst::{World, WorldExt};

static LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)([-*+]|\d+[.)])(\s+)").unwrap());
// A footnote definition (its text gets the mark).
static FOOTNOTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[\^[^\]\s]+\]:[ \t]+").unwrap());
static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/\*o:(\d+)\*/").unwrap());

fn push_mark(out: &mut String, line: usize) {
    use std::fmt::Write;
    let _ = write!(out, "`/*o:{line}*/`{{=typst}}");
}

fn leading_fence(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches(|c: char| c.is_whitespace());
    let b = trimmed.as_bytes();
    let ch = *b.first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = b.iter().take_while(|&&x| x == ch).count();
    if len >= 3 {
        Some(&trimmed[..len])
    } else {
        None
    }
}

fn list_prefix_end(line: &str) -> Option<usize> {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= b.len() {
        return None;
    }
    let ch = b[i];
    if matches!(ch, b'-' | b'*' | b'+') {
        i += 1;
    } else if ch.is_ascii_digit() {
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i < b.len() && matches!(b[i], b'.' | b')') {
            i += 1;
        } else {
            return None;
        }
    } else if ch >= 0x80 {
        return LIST.find(line).map(|m| m.end());
    } else {
        return None;
    }
    let ws_start = i;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
        } else if b[i] >= 0x80 {
            if let Some(c) = line[i..].chars().next()
                && c.is_whitespace()
            {
                i += c.len_utf8();
            } else {
                break;
            }
        } else {
            break;
        }
    }
    if i > ws_start { Some(i) } else { None }
}

fn is_skip(s: &str) -> bool {
    let t = s.trim_start();
    let Some(first) = t.as_bytes().first().copied() else {
        return false;
    };
    match first {
        b'#' | b'|' | b'<' | b'\\' | b'>' => true,
        b'!' => t.starts_with("!["),
        b':' => t.starts_with(":::") || t.starts_with(": "),
        b'$' => t.starts_with("$$"),
        b'[' => t.starts_with("[^"),
        b'{' => t.starts_with("{{"),
        b'-' => t.starts_with("---"),
        b'*' => t.starts_with("***"),
        b'`' => t.starts_with("```"),
        b'~' => t.starts_with("~~~"),
        _ => false,
    }
}

/// The manuscript with a mark at the start of each paragraph and list item (lines counted from 1,
/// front matter included, as the editor counts them).
pub fn insert(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = String::with_capacity(text.len() + lines.len() * 20);
    let mut start = 0;
    if lines.first().is_some_and(|l| l.trim() == "---")
        && let Some(end) = (1..lines.len()).find(|&k| matches!(lines[k].trim(), "---" | "..."))
    {
        for (idx, &l) in lines[..=end].iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            out.push_str(l);
        }
        start = end + 1;
    }
    let mut fence: Option<&str> = None;
    let mut comment = false;
    let mut prev_blank = true;
    for (k, &line) in lines.iter().enumerate().skip(start) {
        if k > 0 {
            out.push('\n');
        }
        let n = k + 1;
        if let Some(f) = fence {
            out.push_str(line);
            if line.trim() == f || line.trim_end().trim_start() == f {
                fence = None;
            }
            continue;
        }
        if comment {
            out.push_str(line);
            if line.contains("-->") {
                comment = false;
            }
            continue;
        }
        if let Some(f) = leading_fence(line) {
            fence = Some(f);
            out.push_str(line);
            prev_blank = false;
            continue;
        }
        if line.trim_start().starts_with("<!--") && !line.contains("-->") {
            comment = true;
            out.push_str(line);
            continue;
        }
        if line.trim().is_empty() {
            out.push_str(line);
            prev_blank = true;
            continue;
        }
        let item_end = list_prefix_end(line);
        match item_end {
            Some(end) => {
                let rest = &line[end..];
                if !rest.trim().is_empty() && !is_skip(rest) {
                    out.push_str(&line[..end]);
                    push_mark(&mut out, n);
                    out.push_str(rest);
                } else {
                    out.push_str(line);
                }
            }
            None if prev_blank
                && !is_skip(line)
                && !line.starts_with(char::is_whitespace) =>
            {
                push_mark(&mut out, n);
                out.push_str(line);
            }
            None if prev_blank && line.starts_with("![") && !line.starts_with("![]") => {
                out.push_str("![");
                push_mark(&mut out, n);
                out.push_str(&line[2..]);
            }
            None if line.starts_with("[^")
                && let Some(m) = FOOTNOTE.find(line) =>
            {
                let at = m.end();
                out.push_str(&line[..at]);
                push_mark(&mut out, n);
                out.push_str(&line[at..]);
            }
            None => out.push_str(line),
        }
        // a div fence or a heading ends a block: what follows starts a new one
        let t = line.trim_start();
        prev_blank = item_end.is_none() && (t.starts_with(":::") || t.starts_with('#'));
    }
    out
}

/// `[line, page (from 1), y (0 at the page's top, 1 at its bottom)]` for each marked line found in
/// the document, by line.
pub fn positions<W: World>(world: &W, doc: &PagedDocument) -> Vec<(usize, usize, f64)> {
    let mut marks: HashMap<FileId, Vec<(usize, usize)>> = HashMap::new();
    // span -> where its node starts, one walk of the syntax tree per file. `world.range(span)`
    // searches the tree for each span, and a long handout has thousands of text runs.
    let mut starts: HashMap<FileId, HashMap<Span, usize>> = HashMap::new();
    // line -> (distance from its mark, page, y): the glyph nearest after the mark wins
    let mut best: HashMap<usize, (usize, usize, f64)> = HashMap::new();
    for (index, page) in doc.pages().iter().enumerate() {
        let height = page.frame.height().to_pt();
        if height <= 0.0 {
            continue;
        }
        walk(&page.frame, Transform::identity(), &mut |item_y, span, offset| {
            let Some(id) = span.id() else { return };
            let table = starts.entry(id).or_insert_with(|| {
                world.source(id).map_or_else(|_| HashMap::new(), |s| node_starts(&LinkedNode::new(s.root())))
            });
            let start = match table.get(&span) {
                Some(&start) => start,
                None => match world.range(span) {
                    Some(range) => range.start,
                    None => return,
                },
            };
            let at = start + offset;
            let found = marks.entry(id).or_insert_with(|| {
                world.source(id).map_or_else(
                    |_| Vec::new(),
                    |s| {
                        MARK.captures_iter(s.text())
                            .filter_map(|c| {
                                let end = c.get(0)?.end();
                                Some((end, c[1].parse().ok()?))
                            })
                            .collect()
                    },
                )
            });
            let i = found.partition_point(|&(end, _)| end <= at);
            if i == 0 {
                return;
            }
            let (end, line) = found[i - 1];
            let entry = (at - end, index + 1, (item_y / height).clamp(0.0, 1.0));
            let keep = best.get(&line).is_none_or(|b| entry.0 < b.0);
            if keep {
                best.insert(line, entry);
            }
        });
    }
    let mut out: Vec<(usize, usize, f64)> =
        best.into_iter().map(|(line, (_, page, y))| (line, page, y)).collect();
    out.sort_by_key(|&(line, _, _)| line);
    out
}

/// Where each node of the tree starts, by its span.
fn node_starts(root: &LinkedNode) -> HashMap<Span, usize> {
    let mut out = HashMap::new();
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        out.insert(node.span(), node.offset());
        stack.extend(node.children());
    }
    out
}

/// Each text run's first glyph and each image: its height on the page and where its source is.
fn walk(frame: &Frame, ts: Transform, f: &mut impl FnMut(f64, typst::syntax::Span, usize)) {
    for (pos, item) in frame.items() {
        match item {
            FrameItem::Group(g) => {
                let inner = ts.pre_concat(Transform::translate(pos.x, pos.y)).pre_concat(g.transform);
                walk(&g.frame, inner, f);
            }
            // a figure's image: its call follows the mark (slides put the mark there)
            FrameItem::Image(_, _, span) if !span.is_detached() => {
                f(pos.transform(ts).y.to_pt(), *span, 0);
            }
            FrameItem::Text(t) => {
                if let Some(g) = t.glyphs.first()
                    && !g.span.0.is_detached()
                {
                    let p = pos.transform(ts);
                    f(p.y.to_pt() - t.size.to_pt(), g.span.0, g.span.1 as usize);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_paragraphs_items_figures_and_footnotes() {
        let src = "---\ntitle: x\n---\n# Head\n\nText one\nmore\n\n- item\n  - sub\n\n```\ncode\n```\n\n![f](a.png)\n\n<!--\nhidden\n-->\n\n::: {.x}\nIn div\n:::\n";
        let got = insert(src);
        let want = "---\ntitle: x\n---\n# Head\n\n`/*o:6*/`{=typst}Text one\nmore\n\n- `/*o:9*/`{=typst}item\n  - `/*o:10*/`{=typst}sub\n\n```\ncode\n```\n\n![`/*o:16*/`{=typst}f](a.png)\n\n<!--\nhidden\n-->\n\n::: {.x}\n`/*o:23*/`{=typst}In div\n:::\n";
        assert_eq!(got, want);
    }

    #[test]
    fn the_line_count_does_not_change() {
        let src = "a\n\nb\n- c\n";
        assert_eq!(insert(src).split('\n').count(), src.split('\n').count());
    }
}
