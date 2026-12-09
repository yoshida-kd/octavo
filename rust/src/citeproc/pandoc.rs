// Ported from citeproc 0.13.0.1 (Citeproc.Pandoc),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::case_transform::{CaseTransformState, CaseTransformer};
use super::csl_json::split_up;
use super::types::*;
use super::unicode::Lang;
use crate::markdown::ast::{Attr, Block, Cell, CiteMode, Inline, ListDelim, ListStyle, Table};
use std::cmp::Ordering;

/// Citeproc output targeting Octavo's pandoc-shaped `crate::markdown::ast::Inline` list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PandocInlines(pub Vec<Inline>);

impl Eq for PandocInlines {}

impl PartialOrd for PandocInlines {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PandocInlines {
    fn cmp(&self, other: &Self) -> Ordering {
        cmp_inlines(&self.0, &other.0)
    }
}

fn cmp_attr(a: &Attr, b: &Attr) -> Ordering {
    a.id.cmp(&b.id)
        .then_with(|| a.classes.cmp(&b.classes))
        .then_with(|| a.kv.cmp(&b.kv))
}

fn cmp_inlines(a: &[Inline], b: &[Inline]) -> Ordering {
    for (x, y) in a.iter().zip(b.iter()) {
        let ord = cmp_inline(x, y);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

fn cmp_blocks(a: &[Block], b: &[Block]) -> Ordering {
    for (x, y) in a.iter().zip(b.iter()) {
        let ord = cmp_block(x, y);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

fn inline_tag(i: &Inline) -> u8 {
    match i {
        Inline::Str(_) => 0,
        Inline::Emph(_) => 1,
        Inline::Underline(_) => 2,
        Inline::Strong(_) => 3,
        Inline::Strikeout(_) => 4,
        Inline::Superscript(_) => 5,
        Inline::Subscript(_) => 6,
        Inline::SmallCaps(_) => 7,
        Inline::Quoted(..) => 8,
        Inline::Cite(..) => 9,
        Inline::Code(..) => 10,
        Inline::Space => 11,
        Inline::SoftBreak => 12,
        Inline::LineBreak => 13,
        Inline::Math(..) => 14,
        Inline::RawInline(..) => 15,
        Inline::Link(..) => 16,
        Inline::Image(..) => 17,
        Inline::Note(_) => 18,
        Inline::Span(..) => 19,
    }
}

fn cmp_cite_mode(a: CiteMode, b: CiteMode) -> Ordering {
    let tag = |m: CiteMode| match m {
        CiteMode::AuthorInText => 0u8,
        CiteMode::SuppressAuthor => 1,
        CiteMode::Normal => 2,
    };
    tag(a).cmp(&tag(b))
}

fn cmp_inline(a: &Inline, b: &Inline) -> Ordering {
    let ta = inline_tag(a);
    let tb = inline_tag(b);
    if ta != tb {
        return ta.cmp(&tb);
    }
    match (a, b) {
        (Inline::Str(x), Inline::Str(y)) => x.cmp(y),
        (Inline::Emph(x), Inline::Emph(y))
        | (Inline::Underline(x), Inline::Underline(y))
        | (Inline::Strong(x), Inline::Strong(y))
        | (Inline::Strikeout(x), Inline::Strikeout(y))
        | (Inline::Superscript(x), Inline::Superscript(y))
        | (Inline::Subscript(x), Inline::Subscript(y))
        | (Inline::SmallCaps(x), Inline::SmallCaps(y)) => cmp_inlines(x, y),
        (Inline::Quoted(d1, x), Inline::Quoted(d2, y)) => {
            d1.cmp(d2).then_with(|| cmp_inlines(x, y))
        }
        (Inline::Cite(c1, x), Inline::Cite(c2, y)) => {
            for (ci1, ci2) in c1.iter().zip(c2.iter()) {
                let ord = ci1
                    .id
                    .cmp(&ci2.id)
                    .then_with(|| cmp_inlines(&ci1.prefix, &ci2.prefix))
                    .then_with(|| cmp_inlines(&ci1.suffix, &ci2.suffix))
                    .then_with(|| cmp_cite_mode(ci1.mode, ci2.mode));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            c1.len().cmp(&c2.len()).then_with(|| cmp_inlines(x, y))
        }
        (Inline::Code(a1, s1), Inline::Code(a2, s2)) => cmp_attr(a1, a2).then_with(|| s1.cmp(s2)),
        (Inline::Space, Inline::Space)
        | (Inline::SoftBreak, Inline::SoftBreak)
        | (Inline::LineBreak, Inline::LineBreak) => Ordering::Equal,
        (Inline::Math(d1, s1), Inline::Math(d2, s2)) => d1.cmp(d2).then_with(|| s1.cmp(s2)),
        (Inline::RawInline(f1, s1), Inline::RawInline(f2, s2)) => {
            f1.cmp(f2).then_with(|| s1.cmp(s2))
        }
        (Inline::Link(a1, x1, u1, t1), Inline::Link(a2, x2, u2, t2))
        | (Inline::Image(a1, x1, u1, t1), Inline::Image(a2, x2, u2, t2)) => cmp_attr(a1, a2)
            .then_with(|| cmp_inlines(x1, x2))
            .then_with(|| u1.cmp(u2))
            .then_with(|| t1.cmp(t2)),
        (Inline::Note(b1), Inline::Note(b2)) => cmp_blocks(b1, b2),
        (Inline::Span(a1, x1), Inline::Span(a2, x2)) => {
            cmp_attr(a1, a2).then_with(|| cmp_inlines(x1, x2))
        }
        _ => unreachable!(),
    }
}

fn block_tag(b: &Block) -> u8 {
    match b {
        Block::Plain(_) => 0,
        Block::Para(_) => 1,
        Block::LineBlock(_) => 2,
        Block::CodeBlock(..) => 3,
        Block::RawBlock(..) => 4,
        Block::BlockQuote(_) => 5,
        Block::OrderedList(..) => 6,
        Block::BulletList(_) => 7,
        Block::DefinitionList(_) => 8,
        Block::Header(..) => 9,
        Block::HorizontalRule => 10,
        Block::Table(_) => 11,
        Block::Figure(..) => 12,
        Block::Div(..) => 13,
    }
}

fn cmp_list_style(a: ListStyle, b: ListStyle) -> Ordering {
    (a as u8).cmp(&(b as u8))
}

fn cmp_list_delim(a: ListDelim, b: ListDelim) -> Ordering {
    (a as u8).cmp(&(b as u8))
}

fn cmp_cell(a: &Cell, b: &Cell) -> Ordering {
    (a.align as u8)
        .cmp(&(b.align as u8))
        .then_with(|| a.rowspan.cmp(&b.rowspan))
        .then_with(|| a.colspan.cmp(&b.colspan))
        .then_with(|| cmp_blocks(&a.blocks, &b.blocks))
}

fn cmp_table(a: &Table, b: &Table) -> Ordering {
    cmp_attr(&a.attr, &b.attr)
        .then_with(|| cmp_blocks(&a.caption, &b.caption))
        .then_with(|| {
            a.aligns
                .iter()
                .map(|x| *x as u8)
                .cmp(b.aligns.iter().map(|x| *x as u8))
        })
        .then_with(|| {
            for (w1, w2) in a.widths.iter().zip(b.widths.iter()) {
                let ord = match (w1, w2) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Less,
                    (Some(_), None) => Ordering::Greater,
                    (Some(x), Some(y)) => x.total_cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            a.widths.len().cmp(&b.widths.len())
        })
        .then_with(|| cmp_rows(&a.head, &b.head))
        .then_with(|| cmp_rows(&a.body, &b.body))
}

fn cmp_rows(a: &[Vec<Cell>], b: &[Vec<Cell>]) -> Ordering {
    for (r1, r2) in a.iter().zip(b.iter()) {
        for (c1, c2) in r1.iter().zip(r2.iter()) {
            let ord = cmp_cell(c1, c2);
            if ord != Ordering::Equal {
                return ord;
            }
        }
        let ord = r1.len().cmp(&r2.len());
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

fn cmp_block(a: &Block, b: &Block) -> Ordering {
    let ta = block_tag(a);
    let tb = block_tag(b);
    if ta != tb {
        return ta.cmp(&tb);
    }
    match (a, b) {
        (Block::Plain(x), Block::Plain(y)) | (Block::Para(x), Block::Para(y)) => cmp_inlines(x, y),
        (Block::LineBlock(x), Block::LineBlock(y)) => {
            for (l1, l2) in x.iter().zip(y.iter()) {
                let ord = cmp_inlines(l1, l2);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            x.len().cmp(&y.len())
        }
        (Block::CodeBlock(a1, s1), Block::CodeBlock(a2, s2)) => {
            cmp_attr(a1, a2).then_with(|| s1.cmp(s2))
        }
        (Block::RawBlock(f1, s1), Block::RawBlock(f2, s2)) => f1.cmp(f2).then_with(|| s1.cmp(s2)),
        (Block::BlockQuote(x), Block::BlockQuote(y)) => cmp_blocks(x, y),
        (Block::OrderedList(n1, s1, d1, items1), Block::OrderedList(n2, s2, d2, items2)) => n1
            .cmp(n2)
            .then_with(|| cmp_list_style(*s1, *s2))
            .then_with(|| cmp_list_delim(*d1, *d2))
            .then_with(|| cmp_block_lists(items1, items2)),
        (Block::BulletList(items1), Block::BulletList(items2)) => cmp_block_lists(items1, items2),
        (Block::DefinitionList(d1), Block::DefinitionList(d2)) => {
            for ((t1, b1), (t2, b2)) in d1.iter().zip(d2.iter()) {
                let ord = cmp_inlines(t1, t2).then_with(|| cmp_block_lists(b1, b2));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            d1.len().cmp(&d2.len())
        }
        (Block::Header(l1, a1, x1), Block::Header(l2, a2, x2)) => l1
            .cmp(l2)
            .then_with(|| cmp_attr(a1, a2))
            .then_with(|| cmp_inlines(x1, x2)),
        (Block::HorizontalRule, Block::HorizontalRule) => Ordering::Equal,
        (Block::Table(t1), Block::Table(t2)) => cmp_table(t1, t2),
        (Block::Figure(a1, c1, b1), Block::Figure(a2, c2, b2)) => cmp_attr(a1, a2)
            .then_with(|| cmp_blocks(c1, c2))
            .then_with(|| cmp_blocks(b1, b2)),
        (Block::Div(a1, b1), Block::Div(a2, b2)) => {
            cmp_attr(a1, a2).then_with(|| cmp_blocks(b1, b2))
        }
        _ => unreachable!(),
    }
}

fn cmp_block_lists(a: &[Vec<Block>], b: &[Vec<Block>]) -> Ordering {
    for (x, y) in a.iter().zip(b.iter()) {
        let ord = cmp_blocks(x, y);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

fn span_class(cls: &str, xs: Vec<Inline>) -> PandocInlines {
    if xs.is_empty() {
        return PandocInlines(Vec::new());
    }
    PandocInlines(vec![Inline::Span(
        Attr {
            id: String::new(),
            classes: vec![cls.to_string()],
            kv: Vec::new(),
        },
        xs,
    )])
}

fn is_csl_quoted(attr: &Attr) -> bool {
    attr.id.is_empty() && attr.kv.is_empty() && attr.classes.as_slice() == ["csl-quoted"]
}

fn append_inlines(dst: &mut Vec<Inline>, src: Vec<Inline>) {
    let mut iter = src.into_iter();
    if let Some(first) = iter.next() {
        match (dst.last_mut(), first) {
            (Some(Inline::Str(prev)), Inline::Str(next)) => prev.push_str(&next),
            (Some(Inline::Space), Inline::Space) => {}
            (_, other) => dst.push(other),
        }
        dst.extend(iter);
    }
}

fn text_to_inlines(t: &str) -> Vec<Inline> {
    if t.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if t.starts_with(' ') {
        out.push(Inline::Space);
    }
    let trimmed = t.trim_matches(|c: char| c == ' ' || c == '\t');
    let mut first_line = true;
    for line in trimmed.split('\n') {
        if !first_line {
            out.push(Inline::SoftBreak);
        }
        first_line = false;
        let mut first_word = true;
        for word in line.split([' ', '\t']) {
            if word.is_empty() {
                continue;
            }
            if !first_word {
                out.push(Inline::Space);
            }
            first_word = false;
            out.push(Inline::Str(word.to_string()));
        }
    }
    if t.ends_with(' ') && !matches!(out.last(), Some(Inline::Space)) {
        out.push(Inline::Space);
    }
    out
}

impl CiteprocOutput for PandocInlines {
    fn to_text(&self) -> String {
        stringify_inlines(&self.0)
    }

    fn from_text(s: &str) -> Self {
        PandocInlines(text_to_inlines(s))
    }

    fn concat(mut self, other: Self) -> Self {
        append_inlines(&mut self.0, other.0);
        self
    }

    fn drop_text_while<F: FnMut(char) -> bool>(mut self, mut f: F) -> Self {
        let mut at_start = true;
        drop_while_walk(&mut self.0, &mut f, &mut at_start);
        self
    }

    fn drop_text_while_end<F: FnMut(char) -> bool>(mut self, mut f: F) -> Self {
        let mut at_end = true;
        drop_while_end_walk(&mut self.0, &mut f, &mut at_end);
        self
    }

    fn add_font_variant(self, v: FontVariant) -> Self {
        match v {
            FontVariant::Normal => self,
            FontVariant::SmallCaps => {
                if self.0.is_empty() {
                    self
                } else {
                    PandocInlines(vec![Inline::SmallCaps(self.0)])
                }
            }
        }
    }

    fn add_font_style(self, s: FontStyle) -> Self {
        match s {
            FontStyle::Normal => self,
            FontStyle::Italic | FontStyle::Oblique => {
                if self.0.is_empty() {
                    self
                } else {
                    PandocInlines(vec![Inline::Emph(self.0)])
                }
            }
        }
    }

    fn add_font_weight(self, w: FontWeight) -> Self {
        match w {
            FontWeight::Normal | FontWeight::Light => self,
            FontWeight::Bold => {
                if self.0.is_empty() {
                    self
                } else {
                    PandocInlines(vec![Inline::Strong(self.0)])
                }
            }
        }
    }

    fn add_text_decoration(self, d: TextDecoration) -> Self {
        match d {
            TextDecoration::None => span_class("nodecoration", self.0),
            TextDecoration::Underline => {
                if self.0.is_empty() {
                    self
                } else {
                    PandocInlines(vec![Inline::Underline(self.0)])
                }
            }
        }
    }

    fn add_vertical_align(self, a: VerticalAlign) -> Self {
        match a {
            VerticalAlign::Baseline => self,
            VerticalAlign::Sub => {
                if self.0.is_empty() {
                    self
                } else {
                    PandocInlines(vec![Inline::Subscript(self.0)])
                }
            }
            VerticalAlign::Sup => {
                if self.0.is_empty() {
                    self
                } else {
                    PandocInlines(vec![Inline::Superscript(self.0)])
                }
            }
        }
    }

    fn add_text_case(self, lang: Option<&Lang>, c: TextCase) -> Self {
        match c {
            TextCase::Lowercase => case_transform(lang, CaseTransformer::LowercaseAll, self),
            TextCase::Uppercase => case_transform(lang, CaseTransformer::UppercaseAll, self),
            TextCase::CapitalizeFirst => {
                case_transform(lang, CaseTransformer::CapitalizeFirst, self)
            }
            TextCase::CapitalizeAll => case_transform(lang, CaseTransformer::CapitalizeWords, self),
            TextCase::SentenceCase => case_transform(lang, CaseTransformer::SentenceCase, self),
            TextCase::TitleCase => case_transform(lang, CaseTransformer::TitleCase, self),
            TextCase::PreserveCase => span_class("nocase", self.0),
        }
    }

    fn add_display(self, d: DisplayStyle) -> Self {
        let cls = match d {
            DisplayStyle::Block => "csl-block",
            DisplayStyle::LeftMargin => "csl-left-margin",
            DisplayStyle::RightInline => "csl-right-inline",
            DisplayStyle::Indent => "csl-indent",
        };
        span_class(cls, self.0)
    }

    fn add_quotes(self) -> Self {
        span_class("csl-quoted", self.0)
    }

    fn move_punctuation_inside_quotes(self) -> Self {
        PandocInlines(punctuation_inside_quotes(self.0))
    }

    fn in_note(self) -> Self {
        span_class("csl-note", self.0)
    }

    fn map_text<F: FnMut(&str) -> String>(mut self, mut f: F) -> Self {
        map_text_walk(&mut self.0, &mut f);
        self
    }

    fn add_hyperlink(self, url: &str) -> Self {
        PandocInlines(vec![Inline::Link(
            Attr::default(),
            self.0,
            url.to_string(),
            String::new(),
        )])
    }

    fn localize_quotes(self, locale: &Locale) -> Self {
        let (outer, inner) = lookup_quotes(locale);
        PandocInlines(
            self.0
                .into_iter()
                .map(|il| convert_quotes_inline(&outer, &inner, true, il))
                .collect(),
        )
    }
}

fn convert_quotes_inline(
    outer: &(String, String),
    inner: &(String, String),
    is_double: bool,
    il: Inline,
) -> Inline {
    match il {
        Inline::Span(attr, ils) if is_csl_quoted(&attr) => {
            let (oq, cq) = if is_double {
                (&outer.0, &outer.1)
            } else {
                (&inner.0, &inner.1)
            };
            let mut out = Vec::with_capacity(ils.len() + 2);
            out.push(Inline::Str(oq.clone()));
            for child in ils {
                out.push(convert_quotes_inline(outer, inner, !is_double, child));
            }
            out.push(Inline::Str(cq.clone()));
            Inline::Span(attr, out)
        }
        Inline::Span(attr, zs) => Inline::Span(
            attr,
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::Quoted(qt, zs) => Inline::Quoted(
            qt,
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::SmallCaps(zs) => Inline::SmallCaps(
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::Superscript(zs) => Inline::Superscript(
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::Subscript(zs) => Inline::Subscript(
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::Emph(zs) => Inline::Emph(
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::Underline(zs) => Inline::Underline(
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::Strong(zs) => Inline::Strong(
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::Strikeout(zs) => Inline::Strikeout(
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::Cite(cs, zs) => Inline::Cite(
            cs,
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
        ),
        Inline::Link(attr, zs, u, t) => Inline::Link(
            attr,
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
            u,
            t,
        ),
        Inline::Image(attr, zs, u, t) => Inline::Image(
            attr,
            zs.into_iter()
                .map(|z| convert_quotes_inline(outer, inner, is_double, z))
                .collect(),
            u,
            t,
        ),
        other => other,
    }
}

fn end_with_punct(only_final: bool, xs: &[Inline]) -> bool {
    if xs.is_empty() {
        return false;
    }
    let s = stringify_inlines(xs);
    let rev: Vec<char> = s.chars().rev().collect();
    let is_end_punct = |c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?');
    match rev.as_slice() {
        [] => true,
        [d, c, ..] if is_unicode_punctuation(*d) && !only_final && is_end_punct(*c) => true,
        [c, ..] => is_end_punct(*c),
    }
}

fn punctuation_inside_quotes(ils: Vec<Inline>) -> Vec<Inline> {
    let walked: Vec<Inline> = ils
        .into_iter()
        .map(|il| match il {
            Inline::Emph(x) => Inline::Emph(punctuation_inside_quotes(x)),
            Inline::Underline(x) => Inline::Underline(punctuation_inside_quotes(x)),
            Inline::Strong(x) => Inline::Strong(punctuation_inside_quotes(x)),
            Inline::Strikeout(x) => Inline::Strikeout(punctuation_inside_quotes(x)),
            Inline::Superscript(x) => Inline::Superscript(punctuation_inside_quotes(x)),
            Inline::Subscript(x) => Inline::Subscript(punctuation_inside_quotes(x)),
            Inline::SmallCaps(x) => Inline::SmallCaps(punctuation_inside_quotes(x)),
            Inline::Quoted(d, x) => Inline::Quoted(d, punctuation_inside_quotes(x)),
            Inline::Cite(cs, x) => Inline::Cite(cs, punctuation_inside_quotes(x)),
            Inline::Link(a, x, u, t) => Inline::Link(a, punctuation_inside_quotes(x), u, t),
            Inline::Image(a, x, u, t) => Inline::Image(a, punctuation_inside_quotes(x), u, t),
            Inline::Span(a, x) => Inline::Span(a, punctuation_inside_quotes(x)),
            other => other,
        })
        .collect();
    move_punct_list(walked)
}

fn move_punct_list(ils: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(ils.len());
    let mut iter = ils.into_iter().peekable();
    while let Some(cur) = iter.next() {
        let next_is_movable = matches!(
            iter.peek(),
            Some(Inline::Str(t)) if matches!(t.chars().next(), Some('.' | ','))
        );
        if next_is_movable {
            match cur {
                Inline::Span(attr, mut xs) if is_csl_quoted(&attr) => {
                    let Some(Inline::Str(t)) = iter.next() else {
                        unreachable!()
                    };
                    let first_char = t.chars().next().unwrap();
                    let first_len = first_char.len_utf8();
                    if !end_with_punct(true, &xs) {
                        xs.push(Inline::Str(t[..first_len].to_string()));
                    }
                    out.push(Inline::Span(attr, xs));
                    if first_len < t.len() {
                        out.push(Inline::Str(t[first_len..].to_string()));
                    }
                    continue;
                }
                Inline::Quoted(qt, mut xs) => {
                    let Some(Inline::Str(t)) = iter.next() else {
                        unreachable!()
                    };
                    let first_char = t.chars().next().unwrap();
                    let first_len = first_char.len_utf8();
                    if !end_with_punct(true, &xs) {
                        xs.push(Inline::Str(t[..first_len].to_string()));
                    }
                    out.push(Inline::Quoted(qt, xs));
                    if first_len < t.len() {
                        out.push(Inline::Str(t[first_len..].to_string()));
                    }
                    continue;
                }
                other => {
                    out.push(other);
                    continue;
                }
            }
        }
        out.push(cur);
    }
    out
}

fn drop_while_walk<F: FnMut(char) -> bool>(ils: &mut [Inline], f: &mut F, at_start: &mut bool) {
    for il in ils.iter_mut() {
        if !*at_start {
            return;
        }
        match il {
            Inline::Str(t) => {
                let trimmed = t.trim_start_matches(&mut *f).to_string();
                if !trimmed.is_empty() {
                    *at_start = false;
                }
                *t = trimmed;
            }
            Inline::Space | Inline::SoftBreak => {
                if f(' ') {
                    *il = Inline::Str(String::new());
                } else {
                    *at_start = false;
                    *il = Inline::Space;
                }
            }
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Quoted(_, x)
            | Inline::Cite(_, x)
            | Inline::Link(_, x, _, _)
            | Inline::Image(_, x, _, _)
            | Inline::Span(_, x) => drop_while_walk(x, f, at_start),
            _ => {}
        }
    }
}

fn drop_while_end_walk<F: FnMut(char) -> bool>(ils: &mut [Inline], f: &mut F, at_end: &mut bool) {
    for il in ils.iter_mut().rev() {
        if !*at_end {
            return;
        }
        match il {
            Inline::Str(t) => {
                let trimmed = t.trim_end_matches(&mut *f).to_string();
                if !trimmed.is_empty() {
                    *at_end = false;
                }
                *t = trimmed;
            }
            Inline::Space | Inline::SoftBreak => {
                if f(' ') {
                    *il = Inline::Str(String::new());
                }
            }
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Quoted(_, x)
            | Inline::Cite(_, x)
            | Inline::Link(_, x, _, _)
            | Inline::Image(_, x, _, _)
            | Inline::Span(_, x) => drop_while_end_walk(x, f, at_end),
            _ => {}
        }
    }
}

fn map_text_walk<F: FnMut(&str) -> String>(ils: &mut [Inline], f: &mut F) {
    for il in ils.iter_mut() {
        match il {
            Inline::Str(t) => *t = f(t),
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Quoted(_, x)
            | Inline::Cite(_, x)
            | Inline::Link(_, x, _, _)
            | Inline::Image(_, x, _, _)
            | Inline::Span(_, x) => map_text_walk(x, f),
            _ => {}
        }
    }
}

pub fn stringify_inlines(ils: &[Inline]) -> String {
    let mut out = String::new();
    for il in ils {
        match il {
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(' '),
            Inline::Str(x) | Inline::Code(_, x) | Inline::Math(_, x) => out.push_str(x),
            Inline::RawInline(fmt, x) if fmt == "html" && x.starts_with("<br") => out.push(' '),
            Inline::Quoted(is_double, xs) => {
                let (oq, cq) = if *is_double {
                    ('\u{201C}', '\u{201D}')
                } else {
                    ('\u{2018}', '\u{2019}')
                };
                out.push(oq);
                out.push_str(&stringify_inlines(xs));
                out.push(cq);
            }
            Inline::Note(_) | Inline::RawInline(..) => {}
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Cite(_, x)
            | Inline::Link(_, x, _, _)
            | Inline::Image(_, x, _, _)
            | Inline::Span(_, x) => out.push_str(&stringify_inlines(x)),
        }
    }
    out
}

fn is_word_break(c: char) -> bool {
    matches!(c, '-' | '/' | '\u{2013}' | '\u{2014}') || c.is_whitespace()
}

fn step_chunk(
    lang: Option<&Lang>,
    transformer: CaseTransformer,
    st: &mut CaseTransformState,
    chunk: &str,
) -> String {
    let cur = *st;
    if let Some(c) = chunk.chars().next_back() {
        *st = if matches!(c, '.' | '?' | '!' | ':') {
            CaseTransformState::AfterSentenceEndingPunctuation
        } else if c.is_alphanumeric() {
            CaseTransformState::AfterWordChar
        } else if c.is_whitespace() && cur == CaseTransformState::AfterSentenceEndingPunctuation {
            CaseTransformState::StartSentence
        } else if is_word_break(c) {
            CaseTransformState::AfterWordEnd
        } else {
            cur
        };
    }
    if chunk.chars().all(char::is_alphanumeric) {
        transformer.apply(lang, cur, chunk)
    } else {
        chunk.to_string()
    }
}

fn query_strs(il: &Inline, buf: &mut String) {
    match il {
        Inline::Str(t) => buf.push_str(t),
        Inline::Emph(x)
        | Inline::Underline(x)
        | Inline::Strong(x)
        | Inline::Strikeout(x)
        | Inline::Superscript(x)
        | Inline::Subscript(x)
        | Inline::SmallCaps(x)
        | Inline::Quoted(_, x)
        | Inline::Cite(_, x)
        | Inline::Link(_, x, _, _)
        | Inline::Image(_, x, _, _)
        | Inline::Span(_, x) => {
            for child in x {
                query_strs(child, buf);
            }
        }
        _ => {}
    }
}

fn case_transform(
    lang: Option<&Lang>,
    transformer: CaseTransformer,
    ils: PandocInlines,
) -> PandocInlines {
    let mut st = CaseTransformState::Start;
    let mut xs = ils.0;
    let last_is_simple_str = xs.len() > 1
        && matches!(xs.last(), Some(Inline::Str(t)) if !t.chars().any(is_word_break));
    if last_is_simple_str {
        let last = xs.pop().unwrap();
        let mut out: Vec<Inline> = xs
            .into_iter()
            .map(|il| case_transform_inline(lang, transformer, il, &mut st))
            .collect();
        if matches!(
            st,
            CaseTransformState::AfterWordEnd
                | CaseTransformState::StartSentence
                | CaseTransformState::Start
        ) {
            st = CaseTransformState::BeforeLastWord;
        }
        out.push(case_transform_inline(lang, transformer, last, &mut st));
        PandocInlines(out)
    } else {
        PandocInlines(
            xs.into_iter()
                .map(|il| case_transform_inline(lang, transformer, il, &mut st))
                .collect(),
        )
    }
}

fn case_transform_inline(
    lang: Option<&Lang>,
    transformer: CaseTransformer,
    il: Inline,
    st: &mut CaseTransformState,
) -> Inline {
    let update_only = |x: Inline, st: &mut CaseTransformState| -> Inline {
        let mut s = String::new();
        query_strs(&x, &mut s);
        let _ = step_chunk(lang, transformer, st, &s);
        x
    };
    match il {
        Inline::Str(t) => {
            let mut out = String::with_capacity(t.len());
            for chunk in split_up(&t) {
                out.push_str(&step_chunk(lang, transformer, st, chunk));
            }
            Inline::Str(out)
        }
        Inline::Space => {
            let _ = step_chunk(lang, transformer, st, " ");
            Inline::Space
        }
        Inline::SmallCaps(zs) => update_only(Inline::SmallCaps(zs), st),
        Inline::Superscript(zs) => update_only(Inline::Superscript(zs), st),
        Inline::Subscript(zs) => update_only(Inline::Subscript(zs), st),
        Inline::Span(attr, zs) => {
            if attr.classes.iter().any(|c| c == "nocase") {
                if *st == CaseTransformState::AfterWordChar && attr.classes.as_slice() == ["nocase"]
                {
                    update_only(Inline::Span(Attr::default(), zs), st)
                } else {
                    update_only(Inline::Span(attr, zs), st)
                }
            } else {
                Inline::Span(
                    attr,
                    zs.into_iter()
                        .map(|z| case_transform_inline(lang, transformer, z, st))
                        .collect(),
                )
            }
        }
        Inline::Emph(zs) => Inline::Emph(
            zs.into_iter()
                .map(|z| case_transform_inline(lang, transformer, z, st))
                .collect(),
        ),
        Inline::Underline(zs) => Inline::Underline(
            zs.into_iter()
                .map(|z| case_transform_inline(lang, transformer, z, st))
                .collect(),
        ),
        Inline::Strong(zs) => Inline::Strong(
            zs.into_iter()
                .map(|z| case_transform_inline(lang, transformer, z, st))
                .collect(),
        ),
        Inline::Strikeout(zs) => Inline::Strikeout(
            zs.into_iter()
                .map(|z| case_transform_inline(lang, transformer, z, st))
                .collect(),
        ),
        Inline::Quoted(qt, zs) => Inline::Quoted(
            qt,
            zs.into_iter()
                .map(|z| case_transform_inline(lang, transformer, z, st))
                .collect(),
        ),
        Inline::Cite(cs, zs) => Inline::Cite(
            cs,
            zs.into_iter()
                .map(|z| case_transform_inline(lang, transformer, z, st))
                .collect(),
        ),
        Inline::Link(attr, zs, u, t) => Inline::Link(
            attr,
            zs.into_iter()
                .map(|z| case_transform_inline(lang, transformer, z, st))
                .collect(),
            u,
            t,
        ),
        Inline::Image(attr, zs, u, t) => Inline::Image(
            attr,
            zs.into_iter()
                .map(|z| case_transform_inline(lang, transformer, z, st))
                .collect(),
            u,
            t,
        ),
        other => other,
    }
}
