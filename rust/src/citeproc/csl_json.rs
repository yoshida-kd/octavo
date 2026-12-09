// Ported from citeproc 0.13.0.1 (Citeproc.CslJson),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::case_transform::{CaseTransformState, CaseTransformer};
use super::types::*;
use super::unicode::Lang;

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum CslJson {
    Text(String),
    #[default]
    Empty,
    Concat(Box<CslJson>, Box<CslJson>),
    Quoted(Box<CslJson>),
    Italic(Box<CslJson>),
    Normal(Box<CslJson>),
    Bold(Box<CslJson>),
    Underline(Box<CslJson>),
    NoDecoration(Box<CslJson>),
    SmallCaps(Box<CslJson>),
    Baseline(Box<CslJson>),
    Sup(Box<CslJson>),
    Sub(Box<CslJson>),
    NoCase(Box<CslJson>),
    Div(String, Box<CslJson>),
    Link(String, Box<CslJson>),
}

impl CslJson {
    fn fold_text(&self, buf: &mut String) {
        match self {
            CslJson::Text(t) => buf.push_str(t),
            CslJson::Empty => {}
            CslJson::Concat(x, y) => {
                x.fold_text(buf);
                y.fold_text(buf);
            }
            CslJson::Quoted(x)
            | CslJson::Italic(x)
            | CslJson::Normal(x)
            | CslJson::Bold(x)
            | CslJson::Underline(x)
            | CslJson::NoDecoration(x)
            | CslJson::SmallCaps(x)
            | CslJson::Baseline(x)
            | CslJson::Sup(x)
            | CslJson::Sub(x)
            | CslJson::NoCase(x)
            | CslJson::Div(_, x)
            | CslJson::Link(_, x) => x.fold_text(buf),
        }
    }

    fn any_text(&self, pred: &impl Fn(&str) -> bool) -> bool {
        match self {
            CslJson::Text(t) => pred(t),
            CslJson::Empty => false,
            CslJson::Concat(x, y) => x.any_text(pred) || y.any_text(pred),
            CslJson::Quoted(x)
            | CslJson::Italic(x)
            | CslJson::Normal(x)
            | CslJson::Bold(x)
            | CslJson::Underline(x)
            | CslJson::NoDecoration(x)
            | CslJson::SmallCaps(x)
            | CslJson::Baseline(x)
            | CslJson::Sup(x)
            | CslJson::Sub(x)
            | CslJson::NoCase(x)
            | CslJson::Div(_, x)
            | CslJson::Link(_, x) => x.any_text(pred),
        }
    }
}

impl CiteprocOutput for CslJson {
    fn to_text(&self) -> String {
        let mut buf = String::new();
        self.fold_text(&mut buf);
        buf
    }

    fn from_text(s: &str) -> Self {
        if s.is_empty() {
            CslJson::Empty
        } else {
            CslJson::Text(s.to_string())
        }
    }

    fn concat(self, other: Self) -> Self {
        match (self, other) {
            (CslJson::Empty, x) | (x, CslJson::Empty) => x,
            (CslJson::Concat(x, y), z) => (*x).concat((*y).concat(z)),
            (x, y) => CslJson::Concat(Box::new(x), Box::new(y)),
        }
    }

    fn drop_text_while<F: FnMut(char) -> bool>(self, mut f: F) -> Self {
        let mut past_first = false;
        drop_text_while_inner(self, &mut f, &mut past_first)
    }

    fn drop_text_while_end<F: FnMut(char) -> bool>(self, mut f: F) -> Self {
        drop_text_while_end_inner(self, &mut f)
    }

    fn add_font_variant(self, v: FontVariant) -> Self {
        match v {
            FontVariant::Normal => self,
            FontVariant::SmallCaps => CslJson::SmallCaps(Box::new(self)),
        }
    }

    fn add_font_style(self, s: FontStyle) -> Self {
        match s {
            FontStyle::Normal => CslJson::Normal(Box::new(self)),
            FontStyle::Italic | FontStyle::Oblique => CslJson::Italic(Box::new(self)),
        }
    }

    fn add_font_weight(self, w: FontWeight) -> Self {
        match w {
            FontWeight::Normal | FontWeight::Light => self,
            FontWeight::Bold => CslJson::Bold(Box::new(self)),
        }
    }

    fn add_text_decoration(self, d: TextDecoration) -> Self {
        match d {
            TextDecoration::None => CslJson::NoDecoration(Box::new(self)),
            TextDecoration::Underline => CslJson::Underline(Box::new(self)),
        }
    }

    fn add_vertical_align(self, a: VerticalAlign) -> Self {
        match a {
            VerticalAlign::Baseline => CslJson::Baseline(Box::new(self)),
            VerticalAlign::Sub => CslJson::Sub(Box::new(self)),
            VerticalAlign::Sup => CslJson::Sup(Box::new(self)),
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
            TextCase::PreserveCase => CslJson::NoCase(Box::new(self)),
        }
    }

    fn add_display(self, d: DisplayStyle) -> Self {
        let cls = match d {
            DisplayStyle::Block => "block",
            DisplayStyle::LeftMargin => "left-margin",
            DisplayStyle::RightInline => "right-inline",
            DisplayStyle::Indent => "indent",
        };
        CslJson::Div(cls.to_string(), Box::new(self))
    }

    fn add_quotes(self) -> Self {
        CslJson::Quoted(Box::new(self))
    }

    fn move_punctuation_inside_quotes(self) -> Self {
        punctuation_inside_quotes(self)
    }

    fn in_note(self) -> Self {
        self
    }

    fn map_text<F: FnMut(&str) -> String>(self, mut f: F) -> Self {
        map_text_inner(self, &mut f)
    }

    fn add_hyperlink(self, url: &str) -> Self {
        CslJson::Link(url.to_string(), Box::new(self))
    }

    fn localize_quotes(self, locale: &Locale) -> Self {
        convert_quotes(locale, self)
    }
}

fn map_text_inner<F: FnMut(&str) -> String>(el: CslJson, f: &mut F) -> CslJson {
    match el {
        CslJson::Text(t) => CslJson::Text(f(&t)),
        CslJson::Empty => CslJson::Empty,
        CslJson::Concat(x, y) => CslJson::Concat(
            Box::new(map_text_inner(*x, f)),
            Box::new(map_text_inner(*y, f)),
        ),
        CslJson::Quoted(x) => CslJson::Quoted(Box::new(map_text_inner(*x, f))),
        CslJson::Italic(x) => CslJson::Italic(Box::new(map_text_inner(*x, f))),
        CslJson::Normal(x) => CslJson::Normal(Box::new(map_text_inner(*x, f))),
        CslJson::Bold(x) => CslJson::Bold(Box::new(map_text_inner(*x, f))),
        CslJson::Underline(x) => CslJson::Underline(Box::new(map_text_inner(*x, f))),
        CslJson::NoDecoration(x) => CslJson::NoDecoration(Box::new(map_text_inner(*x, f))),
        CslJson::SmallCaps(x) => CslJson::SmallCaps(Box::new(map_text_inner(*x, f))),
        CslJson::Baseline(x) => CslJson::Baseline(Box::new(map_text_inner(*x, f))),
        CslJson::Sup(x) => CslJson::Sup(Box::new(map_text_inner(*x, f))),
        CslJson::Sub(x) => CslJson::Sub(Box::new(map_text_inner(*x, f))),
        CslJson::NoCase(x) => CslJson::NoCase(Box::new(map_text_inner(*x, f))),
        CslJson::Div(t, x) => CslJson::Div(t, Box::new(map_text_inner(*x, f))),
        CslJson::Link(t, x) => CslJson::Link(t, Box::new(map_text_inner(*x, f))),
    }
}

fn drop_text_while_inner<F: FnMut(char) -> bool>(
    el: CslJson,
    f: &mut F,
    past_first: &mut bool,
) -> CslJson {
    match el {
        CslJson::Text(t) => {
            if *past_first {
                CslJson::Text(t)
            } else {
                *past_first = true;
                let trimmed = t.trim_start_matches(&mut *f).to_string();
                CslJson::Text(trimmed)
            }
        }
        CslJson::Empty => CslJson::Empty,
        CslJson::Concat(x, y) => {
            let x2 = drop_text_while_inner(*x, f, past_first);
            let y2 = drop_text_while_inner(*y, f, past_first);
            CslJson::Concat(Box::new(x2), Box::new(y2))
        }
        CslJson::Quoted(x) => CslJson::Quoted(Box::new(drop_text_while_inner(*x, f, past_first))),
        CslJson::Italic(x) => CslJson::Italic(Box::new(drop_text_while_inner(*x, f, past_first))),
        CslJson::Normal(x) => CslJson::Normal(Box::new(drop_text_while_inner(*x, f, past_first))),
        CslJson::Bold(x) => CslJson::Bold(Box::new(drop_text_while_inner(*x, f, past_first))),
        CslJson::Underline(x) => {
            CslJson::Underline(Box::new(drop_text_while_inner(*x, f, past_first)))
        }
        CslJson::NoDecoration(x) => {
            CslJson::NoDecoration(Box::new(drop_text_while_inner(*x, f, past_first)))
        }
        CslJson::SmallCaps(x) => {
            CslJson::SmallCaps(Box::new(drop_text_while_inner(*x, f, past_first)))
        }
        CslJson::Baseline(x) => {
            CslJson::Baseline(Box::new(drop_text_while_inner(*x, f, past_first)))
        }
        CslJson::Sup(x) => CslJson::Sup(Box::new(drop_text_while_inner(*x, f, past_first))),
        CslJson::Sub(x) => CslJson::Sub(Box::new(drop_text_while_inner(*x, f, past_first))),
        CslJson::NoCase(x) => CslJson::NoCase(Box::new(drop_text_while_inner(*x, f, past_first))),
        CslJson::Div(t, x) => CslJson::Div(t, Box::new(drop_text_while_inner(*x, f, past_first))),
        CslJson::Link(t, x) => CslJson::Link(t, Box::new(drop_text_while_inner(*x, f, past_first))),
    }
}

fn drop_text_while_end_inner<F: FnMut(char) -> bool>(el: CslJson, f: &mut F) -> CslJson {
    match el {
        CslJson::Empty => CslJson::Empty,
        CslJson::Text(t) => CslJson::Text(t.trim_end_matches(f).to_string()),
        CslJson::Concat(x, y) => CslJson::Concat(x, Box::new(drop_text_while_end_inner(*y, f))),
        CslJson::Quoted(x) => CslJson::Quoted(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::Italic(x) => CslJson::Italic(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::Normal(x) => CslJson::Normal(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::Bold(x) => CslJson::Bold(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::Underline(x) => CslJson::Underline(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::NoDecoration(x) => {
            CslJson::NoDecoration(Box::new(drop_text_while_end_inner(*x, f)))
        }
        CslJson::SmallCaps(x) => CslJson::SmallCaps(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::Baseline(x) => CslJson::Baseline(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::Sub(x) => CslJson::Sub(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::Sup(x) => CslJson::Sup(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::NoCase(x) => CslJson::NoCase(Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::Div(t, x) => CslJson::Div(t, Box::new(drop_text_while_end_inner(*x, f))),
        CslJson::Link(t, x) => CslJson::Link(t, Box::new(drop_text_while_end_inner(*x, f))),
    }
}

#[derive(Clone, Copy)]
struct RenderContext {
    use_outer_quotes: bool,
    use_italics: bool,
    use_bold: bool,
    use_small_caps: bool,
}

/// Render `CslJson` as HTML-like text.
pub fn render_csl_json(use_entities: bool, locale: &Locale, el: &CslJson) -> String {
    let (outer_quotes, inner_quotes) = lookup_quotes(locale);
    let ctx = RenderContext {
        use_outer_quotes: true,
        use_italics: true,
        use_bold: true,
        use_small_caps: true,
    };
    let mut out = String::new();
    render_go(
        use_entities,
        &outer_quotes,
        &inner_quotes,
        ctx,
        el,
        &mut out,
    );
    out
}

fn render_go(
    use_entities: bool,
    outer_quotes: &(String, String),
    inner_quotes: &(String, String),
    ctx: RenderContext,
    el: &CslJson,
    out: &mut String,
) {
    match el {
        CslJson::Text(t) => {
            let mut chars = t.chars();
            if let (Some(c), None) = (chars.next(), chars.next())
                && let Some(sup) = lookup_superscript_char(c)
            {
                out.push_str("<sup>");
                out.push_str(sup);
                out.push_str("</sup>");
                return;
            }
            if use_entities && t.contains(['<', '>', '&']) {
                for c in t.chars() {
                    match c {
                        '<' => out.push_str("&#60;"),
                        '>' => out.push_str("&#62;"),
                        '&' => out.push_str("&#38;"),
                        other => out.push(other),
                    }
                }
            } else {
                out.push_str(t);
            }
        }
        CslJson::Empty => {}
        CslJson::Concat(x, y) => {
            render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
            render_go(use_entities, outer_quotes, inner_quotes, ctx, y, out);
        }
        CslJson::Quoted(x) => {
            if ctx.use_outer_quotes {
                out.push_str(&outer_quotes.0);
                let mut ctx2 = ctx;
                ctx2.use_outer_quotes = false;
                render_go(use_entities, outer_quotes, inner_quotes, ctx2, x, out);
                out.push_str(&outer_quotes.1);
            } else {
                out.push_str(&inner_quotes.0);
                let mut ctx2 = ctx;
                ctx2.use_outer_quotes = true;
                render_go(use_entities, outer_quotes, inner_quotes, ctx2, x, out);
                out.push_str(&inner_quotes.1);
            }
        }
        CslJson::Normal(x) => {
            if ctx.use_italics {
                render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
            } else {
                out.push_str("<span style=\"font-style:normal;\">");
                render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
                out.push_str("</span>");
            }
        }
        CslJson::Italic(x) => {
            if ctx.use_italics {
                out.push_str("<i>");
                let mut ctx2 = ctx;
                ctx2.use_italics = false;
                render_go(use_entities, outer_quotes, inner_quotes, ctx2, x, out);
                out.push_str("</i>");
            } else {
                out.push_str("<span style=\"font-style:normal;\">");
                let mut ctx2 = ctx;
                ctx2.use_italics = true;
                render_go(use_entities, outer_quotes, inner_quotes, ctx2, x, out);
                out.push_str("</span>");
            }
        }
        CslJson::Bold(x) => {
            if ctx.use_bold {
                out.push_str("<b>");
                let mut ctx2 = ctx;
                ctx2.use_bold = false;
                render_go(use_entities, outer_quotes, inner_quotes, ctx2, x, out);
                out.push_str("</b>");
            } else {
                out.push_str("<span style=\"font-weight:normal;\">");
                let mut ctx2 = ctx;
                ctx2.use_bold = true;
                render_go(use_entities, outer_quotes, inner_quotes, ctx2, x, out);
                out.push_str("</span>");
            }
        }
        CslJson::Underline(x) => {
            out.push_str("<u>");
            render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
            out.push_str("</u>");
        }
        CslJson::NoDecoration(x) => {
            out.push_str("<span style=\"");
            if !ctx.use_small_caps {
                out.push_str("font-variant:normal;");
            }
            if !ctx.use_bold {
                out.push_str("font-weight:normal;");
            }
            if !ctx.use_italics {
                out.push_str("font-style:normal;");
            }
            out.push_str("\">");
            render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
            out.push_str("</span>");
        }
        CslJson::SmallCaps(x) => {
            if ctx.use_small_caps {
                out.push_str("<span style=\"font-variant:small-caps;\">");
                let mut ctx2 = ctx;
                ctx2.use_small_caps = false;
                render_go(use_entities, outer_quotes, inner_quotes, ctx2, x, out);
                out.push_str("</span>");
            } else {
                out.push_str("<span style=\"font-variant:normal;\">");
                let mut ctx2 = ctx;
                ctx2.use_small_caps = true;
                render_go(use_entities, outer_quotes, inner_quotes, ctx2, x, out);
                out.push_str("</span>");
            }
        }
        CslJson::Sup(x) => {
            out.push_str("<sup>");
            render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
            out.push_str("</sup>");
        }
        CslJson::Sub(x) => {
            out.push_str("<sub>");
            render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
            out.push_str("</sub>");
        }
        CslJson::Baseline(x) => {
            out.push_str("<span style=\"baseline\">");
            render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
            out.push_str("</span>");
        }
        CslJson::Div(t, x) => {
            out.push_str("<div class=\"csl-");
            out.push_str(t);
            out.push_str("\">");
            render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
            out.push_str("</div>");
        }
        CslJson::Link(t, x) => {
            out.push_str("<a href=\"");
            out.push_str(t);
            out.push_str("\">");
            render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
            out.push_str("</a>");
        }
        CslJson::NoCase(x) => {
            render_go(use_entities, outer_quotes, inner_quotes, ctx, x, out);
        }
    }
}

fn convert_quotes(locale: &Locale, el: CslJson) -> CslJson {
    let (outer_quotes, inner_quotes) = lookup_quotes(locale);
    convert_quotes_go(&outer_quotes, &inner_quotes, true, el)
}

fn convert_quotes_go(
    outer_quotes: &(String, String),
    inner_quotes: &(String, String),
    use_outer: bool,
    el: CslJson,
) -> CslJson {
    match el {
        CslJson::Concat(x, y) => convert_quotes_go(outer_quotes, inner_quotes, use_outer, *x)
            .concat(convert_quotes_go(outer_quotes, inner_quotes, use_outer, *y)),
        CslJson::Quoted(x) => {
            let (open, close) = if use_outer {
                (&outer_quotes.0, &outer_quotes.1)
            } else {
                (&inner_quotes.0, &inner_quotes.1)
            };
            CslJson::Text(open.clone())
                .concat(convert_quotes_go(
                    outer_quotes,
                    inner_quotes,
                    !use_outer,
                    *x,
                ))
                .concat(CslJson::Text(close.clone()))
        }
        CslJson::Normal(x) => CslJson::Normal(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        CslJson::Italic(x) => CslJson::Italic(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        CslJson::Bold(x) => CslJson::Bold(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        CslJson::Underline(x) => CslJson::Underline(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        CslJson::NoDecoration(x) => CslJson::NoDecoration(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        CslJson::SmallCaps(x) => CslJson::SmallCaps(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        CslJson::Sup(x) => CslJson::Sup(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        CslJson::Sub(x) => CslJson::Sub(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        CslJson::Baseline(x) => CslJson::Baseline(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        CslJson::Div(t, x) => CslJson::Div(
            t,
            Box::new(convert_quotes_go(outer_quotes, inner_quotes, use_outer, *x)),
        ),
        CslJson::NoCase(x) => CslJson::NoCase(Box::new(convert_quotes_go(
            outer_quotes,
            inner_quotes,
            use_outer,
            *x,
        ))),
        other => other,
    }
}

fn is_word_break(c: char) -> bool {
    matches!(c, '-' | '/' | '\u{2013}' | '\u{2014}') || c.is_whitespace()
}

fn same_type(c: char, d: char) -> bool {
    (c.is_alphanumeric() && d.is_alphanumeric())
        || (c.is_whitespace() && d.is_whitespace())
        || (is_unicode_punctuation(c) && is_unicode_punctuation(d))
}

pub fn split_up(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut chars = s.char_indices();
    let Some((mut group_start, mut first_c)) = chars.next() else {
        return out;
    };
    for (idx, c) in chars {
        if !same_type(first_c, c) {
            out.push(&s[group_start..idx]);
            group_start = idx;
            first_c = c;
        }
    }
    out.push(&s[group_start..]);
    out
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

fn case_transform(lang: Option<&Lang>, transformer: CaseTransformer, el: CslJson) -> CslJson {
    let mut st = CaseTransformState::Start;
    case_transform_inner(lang, transformer, 0, el, &mut st)
}

fn case_transform_inner(
    lang: Option<&Lang>,
    transformer: CaseTransformer,
    lev: usize,
    el: CslJson,
    st: &mut CaseTransformState,
) -> CslJson {
    match el {
        CslJson::Text(x) => {
            let mut out = String::with_capacity(x.len());
            for chunk in split_up(&x) {
                out.push_str(&step_chunk(lang, transformer, st, chunk));
            }
            CslJson::Text(out)
        }
        CslJson::Concat(x, y) => {
            let x2 = case_transform_inner(lang, transformer, lev, *x, st);
            let last_word = lev == 0 && !y.any_text(&|s| s.chars().any(is_word_break));
            if last_word
                && matches!(
                    *st,
                    CaseTransformState::AfterWordEnd
                        | CaseTransformState::StartSentence
                        | CaseTransformState::Start
                )
            {
                *st = CaseTransformState::BeforeLastWord;
            }
            let y2 = case_transform_inner(lang, transformer, lev, *y, st);
            CslJson::Concat(Box::new(x2), Box::new(y2))
        }
        CslJson::Quoted(x) => CslJson::Quoted(Box::new(case_transform_inner(
            lang,
            transformer,
            lev + 1,
            *x,
            st,
        ))),
        CslJson::Italic(x) => CslJson::Italic(Box::new(case_transform_inner(
            lang,
            transformer,
            lev + 1,
            *x,
            st,
        ))),
        CslJson::Normal(x) => CslJson::Normal(Box::new(case_transform_inner(
            lang,
            transformer,
            lev + 1,
            *x,
            st,
        ))),
        CslJson::Bold(x) => CslJson::Bold(Box::new(case_transform_inner(
            lang,
            transformer,
            lev + 1,
            *x,
            st,
        ))),
        CslJson::Underline(x) => CslJson::Underline(Box::new(case_transform_inner(
            lang,
            transformer,
            lev + 1,
            *x,
            st,
        ))),
        other => {
            let txt = other.to_text();
            let _ = step_chunk(lang, transformer, st, &txt);
            other
        }
    }
}

fn starts_with_movable(t: &str) -> bool {
    matches!(t.chars().next(), Some('.' | ','))
}

fn punctuation_inside_quotes(el: CslJson) -> CslJson {
    match el {
        CslJson::Concat(x, y) => match (*x, *y) {
            (CslJson::Empty, y) => punctuation_inside_quotes(y),
            (x, CslJson::Empty) => punctuation_inside_quotes(x),
            (CslJson::Quoted(qx), y) => match punctuation_inside_quotes(y) {
                CslJson::Text(t) if starts_with_movable(&t) => {
                    let first_len = t.chars().next().unwrap().len_utf8();
                    let head = t[..first_len].to_string();
                    let tail = t[first_len..].to_string();
                    let inner = punctuation_inside_quotes((*qx).concat(CslJson::Text(head)));
                    CslJson::Quoted(Box::new(inner)).concat(CslJson::Text(tail))
                }
                CslJson::Concat(yt, z)
                    if matches!(&*yt, CslJson::Text(t) if starts_with_movable(t)) =>
                {
                    let CslJson::Text(t) = *yt else {
                        unreachable!()
                    };
                    let first_len = t.chars().next().unwrap().len_utf8();
                    let head = t[..first_len].to_string();
                    let tail = t[first_len..].to_string();
                    let inner = punctuation_inside_quotes((*qx).concat(CslJson::Text(head)));
                    CslJson::Quoted(Box::new(inner))
                        .concat(CslJson::Text(tail))
                        .concat(*z)
                }
                z => CslJson::Quoted(qx).concat(z),
            },
            (CslJson::Concat(x1, x2), z) => {
                punctuation_inside_quotes(CslJson::Concat(x1, Box::new(CslJson::Concat(x2, Box::new(z)))))
            }
            (x, y) => punctuation_inside_quotes(x).concat(punctuation_inside_quotes(y)),
        },
        CslJson::Quoted(x) => CslJson::Quoted(Box::new(punctuation_inside_quotes(*x))),
        CslJson::Italic(x) => CslJson::Italic(Box::new(punctuation_inside_quotes(*x))),
        CslJson::Normal(x) => CslJson::Normal(Box::new(punctuation_inside_quotes(*x))),
        CslJson::Bold(x) => CslJson::Bold(Box::new(punctuation_inside_quotes(*x))),
        CslJson::Underline(x) => CslJson::Underline(Box::new(punctuation_inside_quotes(*x))),
        CslJson::NoDecoration(x) => CslJson::NoDecoration(Box::new(punctuation_inside_quotes(*x))),
        CslJson::SmallCaps(x) => CslJson::SmallCaps(Box::new(punctuation_inside_quotes(*x))),
        CslJson::Sup(x) => CslJson::Sup(Box::new(punctuation_inside_quotes(*x))),
        CslJson::Sub(x) => CslJson::Sub(Box::new(punctuation_inside_quotes(*x))),
        CslJson::Baseline(x) => CslJson::Baseline(Box::new(punctuation_inside_quotes(*x))),
        CslJson::NoCase(x) => CslJson::NoCase(Box::new(punctuation_inside_quotes(*x))),
        CslJson::Div(t, x) => CslJson::Div(t, Box::new(punctuation_inside_quotes(*x))),
        CslJson::Link(t, x) => CslJson::Link(t, Box::new(punctuation_inside_quotes(*x))),
        CslJson::Text(t) => CslJson::Text(t),
        CslJson::Empty => CslJson::Empty,
    }
}
