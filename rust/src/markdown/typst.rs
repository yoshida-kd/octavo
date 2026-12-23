//! The document tree written as Typst markup: the same text pandoc's Typst writer gives for it
//! (`-t typst-citations --wrap=preserve`), so the files Octavo writes do not change when pandoc is
//! no longer used. Written from pandoc's observed output, not from its source.

use super::ast::*;
use super::math;

/// Output with pandoc's layout rules: a block asks for a line break or a blank line after it, and
/// what follows decides (several blank lines are one).
#[derive(Default)]
struct Out {
    s: String,
    pending: u8, // 0 nothing, 1 line break, 2 blank line
    /// Its first line follows something on the same line (see `blocks_after`).
    after: bool,
}

impl Out {
    fn text(&mut self, t: &str) {
        if t.is_empty() {
            return;
        }
        self.flush();
        self.s.push_str(t);
    }
    fn flush(&mut self) {
        if !self.s.is_empty() {
            match self.pending {
                1 => {
                    if !self.s.ends_with('\n') {
                        self.s.push('\n');
                    }
                }
                2 => {
                    while !self.s.ends_with("\n\n") {
                        self.s.push('\n');
                    }
                }
                _ => {}
            }
        }
        self.pending = 0;
    }
    /// Inlines for the next text (not at a line start if nothing is written yet after `- `).
    fn inlines(&self, ils: &[Inline]) -> String {
        if self.after && self.s.is_empty() { inlines_after(ils) } else { inlines(ils) }
    }
    fn cr(&mut self) {
        self.pending = self.pending.max(1);
    }
    fn blank(&mut self) {
        self.pending = 2;
    }
    /// The text without what was asked for after it (pandoc's `chomp`).
    fn chomped(mut self) -> String {
        while self.s.ends_with('\n') {
            self.s.pop();
        }
        self.s
    }
    /// The text with a pending blank line written out (a block that keeps it before its `]`).
    fn kept(mut self) -> String {
        if self.pending == 2 && !self.s.is_empty() {
            while !self.s.ends_with("\n\n") {
                self.s.push('\n');
            }
        } else if self.pending == 1 && !self.s.is_empty() && !self.s.ends_with('\n') {
            self.s.push('\n');
        }
        self.s
    }
}

thread_local! {
    /// The first thing that could not be written (a formula this writer cannot read).
    static FAILED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn fail(why: String) {
    FAILED.with(|f| {
        f.borrow_mut().get_or_insert(why);
    });
}

/// The whole document; an error if part of it cannot be written as pandoc would.
pub fn write(blocks: &[Block]) -> Result<String, String> {
    FAILED.with(|f| *f.borrow_mut() = None);
    let mut out = Out::default();
    write_blocks(&mut out, blocks);
    let mut s = out.chomped();
    s.push('\n');
    match FAILED.with(|f| f.borrow_mut().take()) {
        Some(why) => Err(why),
        None => Ok(s),
    }
}

fn write_blocks(out: &mut Out, blocks: &[Block]) {
    for b in blocks {
        out.cr();
        write_block(out, b);
    }
}

fn blocks_text(blocks: &[Block]) -> Out {
    let mut o = Out::default();
    write_blocks(&mut o, blocks);
    o
}

/// Blocks written after something on their first line (`- `, `[`, `#footnote[`): the first
/// line's start is not a line start.
fn blocks_after(blocks: &[Block]) -> Out {
    let mut o = Out { after: true, ..Out::default() };
    write_blocks(&mut o, blocks);
    o
}

/// `first` on the first line, the rest of `text` indented by `n` spaces (blank lines left empty).
fn hang(first: &str, text: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    let mut out = String::from(if text.starts_with('\n') || text.is_empty() { first.trim_end() } else { first });
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
            if !line.is_empty() {
                out.push_str(&pad);
            }
        }
        out.push_str(line);
    }
    out
}

fn label(id: &str) -> String {
    format!("<{id}>")
}

fn write_block(out: &mut Out, b: &Block) {
    match b {
        Block::Plain(ils) => {
            out.text(&out.inlines(ils));
        }
        Block::Para(ils) => {
            out.text(&out.inlines(ils));
            out.blank();
        }
        Block::LineBlock(lines) => {
            let parts: Vec<String> = lines.iter().map(|l| inlines(l)).collect();
            out.text(&parts.join(" \\ "));
            out.blank();
        }
        Block::CodeBlock(attr, code) => {
            let lang = attr.classes.first().map(String::as_str).unwrap_or("");
            let fence = fence_for(code);
            // the code, then a line break unless it ends with one
            let nl = if code.is_empty() || code.ends_with('\n') { "" } else { "\n" };
            out.text(&format!("{fence}{lang}\n{code}{nl}{fence}"));
            out.blank();
        }
        Block::RawBlock(fmt, text) => {
            if fmt == "typst" {
                out.text(text);
                out.cr();
            }
        }
        Block::BlockQuote(bs) => {
            let inner = blocks_text(bs).chomped();
            out.text(&format!("#quote(block: true)[\n{inner}\n]"));
            out.blank();
        }
        Block::BulletList(items) => {
            write_list(out, items, |_| "- ".to_string());
        }
        Block::OrderedList(start, style, delim, items) => {
            let plain = *start == 1
                && matches!(style, ListStyle::Default | ListStyle::Decimal)
                && matches!(delim, ListDelim::Default | ListDelim::Period);
            if plain {
                write_list(out, items, |_| "+ ".to_string());
            } else {
                let mut inner = Out::default();
                inner.text(&format!(
                    "#set enum(numbering: \"{}\", start: {start})",
                    numbering(*style, *delim)
                ));
                inner.cr();
                write_list(&mut inner, items, |_| "+ ".to_string());
                out.text(&format!("#block[\n{}\n]", inner.chomped()));
                out.blank();
            }
        }
        Block::DefinitionList(items) => {
            let mut parts = Vec::new();
            // a paragraph among the definitions (a blank line before one) spaces them all
            let loose = items.iter().any(|(_, defs)| defs.iter().flatten().any(|b| matches!(b, Block::Para(_))));
            for (term, defs) in items {
                let head = format!("/ {}: ", inlines(term));
                if let [one] = defs.as_slice()
                    && matches!(one.as_slice(), [] | [Block::Plain(_) | Block::Para(_)])
                {
                    parts.push(hang(&head, &blocks_after(one).chomped(), 4));
                } else {
                    // several blocks: one block of them all
                    let body: Vec<String> = defs.iter().map(|d| blocks_text(d).chomped()).collect();
                    parts.push(format!("{head}#block[\n{}\n]", body.join("\n\n")));
                }
            }
            out.text(&parts.join(if loose { "\n\n" } else { "\n" }));
            out.blank();
        }
        Block::Header(level, attr, ils) => {
            if attr.has_class("unnumbered") {
                out.text(&format!("#heading(level: {level}, numbering: none)[{}]", inlines_after(ils)));
            } else {
                out.text(&format!("{} {}", "=".repeat(*level), inlines_after(ils)));
            }
            out.cr();
            if !attr.id.is_empty() {
                out.text(&label(&attr.id));
                out.cr();
            }
        }
        Block::HorizontalRule => {
            out.text("#divider()");
            out.blank();
        }
        Block::Table(t) => write_table(out, t),
        Block::Figure(attr, caption, body) => write_figure(out, attr, caption, body),
        Block::Div(attr, bs) => {
            let mut inner = blocks_text(bs).kept();
            if !inner.is_empty() && !inner.ends_with('\n') {
                inner.push('\n');
            }
            let mut s = format!("#block[\n{inner}]");
            if !attr.id.is_empty() {
                s.push(' ');
                s.push_str(&label(&attr.id));
            }
            out.text(&s);
            out.cr();
        }
    }
}

fn fence_for(code: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in code.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat((longest + 1).max(3))
}

fn numbering(style: ListStyle, delim: ListDelim) -> String {
    let n = match style {
        ListStyle::LowerAlpha => "a",
        ListStyle::UpperAlpha => "A",
        ListStyle::LowerRoman => "i",
        ListStyle::UpperRoman => "I",
        _ => "1",
    };
    match delim {
        ListDelim::OneParen => format!("{n})"),
        ListDelim::TwoParens => format!("({n})"),
        _ => format!("{n}."),
    }
}

fn write_list(out: &mut Out, items: &[Vec<Block>], marker: impl Fn(usize) -> String) {
    let tight = items.iter().all(|it| !matches!(it.first(), Some(Block::Para(_))));
    let mut parts = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let body = blocks_after(it).chomped();
        parts.push(hang(&marker(i), &body, 2));
    }
    out.text(&parts.join(if tight { "\n" } else { "\n\n" }));
    out.blank();
}

fn write_figure(out: &mut Out, attr: &Attr, caption: &[Block], body: &[Block]) {
    let cap = blocks_text(caption).chomped();
    // a figure of one image: #figure(image(…), caption: [ … ])
    if let [Block::Plain(ils)] | [Block::Para(ils)] = body
        && let [Inline::Image(iattr, alt, src, _)] = ils.as_slice()
    {
        let mut s = format!("#figure({},\n", image_call(iattr, alt, src));
        if !cap.is_empty() {
            s.push_str(&format!("  caption: [\n{}\n  ]\n", hang("    ", &cap, 4)));
        }
        s.push(')');
        out.text(&s);
        out.cr();
        if !attr.id.is_empty() {
            out.text(&label(&attr.id));
        }
        out.blank();
        return;
    }
    let inner = blocks_text(body).chomped();
    let mut s = format!("#figure([\n{inner}\n]");
    if !cap.is_empty() {
        s.push_str(&format!(", caption: [{cap}]"));
    }
    s.push(')');
    out.text(&s);
    out.cr();
    if !attr.id.is_empty() {
        out.text(&label(&attr.id));
    }
    out.blank();
}

fn write_table(out: &mut Out, t: &Table) {
    let cols = t.aligns.len();
    let align: Vec<&str> = t
        .aligns
        .iter()
        .map(|a| match a {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
            Align::Default => "auto",
        })
        .collect();
    let mut s = String::from("#figure(\n  align(center)[#table(\n");
    s.push_str(&format!("    columns: {},\n", columns(t, cols)));
    s.push_str(&format!("    align: ({},),\n", align.join(",")));
    let cell = |c: &Cell| {
        let body = blocks_after(&c.blocks).chomped();
        format!("[{body}]")
    };
    for row in &t.head {
        let cells: Vec<String> = row.iter().map(cell).collect();
        s.push_str(&format!("    table.header({},),\n", cells.join(", ")));
        s.push_str("    table.hline(),\n");
    }
    for row in &t.body {
        let cells: Vec<String> = row.iter().map(cell).collect();
        s.push_str(&format!("    {},\n", cells.join(", ")));
    }
    s.push_str("  )]\n");
    let cap = blocks_text(&t.caption).chomped();
    if !cap.is_empty() {
        s.push_str(&format!("  , caption: [{cap}]\n"));
    }
    s.push_str("  , kind: table\n  )");
    out.text(&s);
    out.cr();
    if !t.attr.id.is_empty() {
        out.text(&label(&t.attr.id));
    }
    out.blank();
}

fn columns(t: &Table, cols: usize) -> String {
    if t.widths.iter().all(Option::is_none) {
        return cols.to_string();
    }
    let ws: Vec<String> = t
        .widths
        .iter()
        .map(|w| match w {
            Some(w) => {
                let n = format!("{:.2}", w * 100.0);
                format!("{}%", n.trim_end_matches('0').trim_end_matches('.'))
            }
            None => "auto".into(),
        })
        .collect();
    format!("({})", ws.join(", "))
}

/// A number as pandoc writes it in Typst (always with a decimal point: 50.0).
pub fn fmt_num(x: f64) -> String {
    let s = format!("{x}");
    if s.contains('.') { s } else { format!("{s}.0") }
}

fn image_call(attr: &Attr, alt: &[Inline], src: &str) -> String {
    let mut s = format!("image(\"{}\"", esc_string(src));
    for k in ["width", "height"] {
        if let Some(v) = attr.get(k) {
            s.push_str(&format!(", {k}: {}", length(v)));
        }
    }
    let alt = plain_text(alt);
    if !alt.is_empty() {
        s.push_str(&format!(", alt: \"{}\"", esc_string(&alt)));
    }
    s.push(')');
    s
}

/// A width/height attribute as a Typst length (`50%` -> `50.0%`, `3cm` -> `3cm`).
fn length(v: &str) -> String {
    if let Some(n) = v.strip_suffix('%')
        && let Ok(x) = n.parse::<f64>()
    {
        return format!("{}%", fmt_num(x));
    }
    for unit in ["cm", "mm", "in", "pt", "em"] {
        if let Some(n) = v.strip_suffix(unit)
            && let Ok(x) = n.parse::<f64>()
        {
            return format!("{}{unit}", fmt_num(x));
        }
    }
    if let Some(n) = v.strip_suffix("px")
        && let Ok(x) = n.parse::<f64>()
    {
        return format!("{}pt", fmt_num(x * 0.75));
    }
    v.to_string()
}

/// Text inside a Typst string literal.
fn esc_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The text of inlines without markup (alt text).
pub fn plain_text(ils: &[Inline]) -> String {
    let mut s = String::new();
    for i in ils {
        match i {
            Inline::Str(t) => s.push_str(t),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => s.push(' '),
            Inline::Code(_, t) | Inline::Math(_, t) => s.push_str(t),
            Inline::Quoted(d, x) => {
                let (a, b) = if *d { ('\u{201c}', '\u{201d}') } else { ('\u{2018}', '\u{2019}') };
                s.push(a);
                s.push_str(&plain_text(x));
                s.push(b);
            }
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Span(_, x)
            | Inline::Link(_, x, _, _)
            | Inline::Image(_, x, _, _)
            | Inline::Cite(_, x) => s.push_str(&plain_text(x)),
            Inline::RawInline(..) | Inline::Note(_) => {}
        }
    }
    s
}

/// Inlines as Typst markup.
pub fn inlines(ils: &[Inline]) -> String {
    let mut w = InlineWriter { s: String::new(), opened: Some(0), nested: None };
    w.write(ils);
    trim_lines(&w.s)
}

/// Inlines after something on the same line (a heading's `= `): their start is not a line's.
fn inlines_after(ils: &[Inline]) -> String {
    let mut w = InlineWriter { s: String::new(), opened: None, nested: None };
    w.write(ils);
    trim_lines(&w.s)
}

/// No line ends in spaces (a space before something not written, like an HTML comment).
fn trim_lines(s: &str) -> String {
    if !s.contains(" \n") && !s.ends_with(' ') {
        return s.to_string();
    }
    s.split('\n').map(|l| l.trim_end_matches(' ')).collect::<Vec<_>>().join("\n")
}

struct InlineWriter {
    s: String,
    /// Where content in brackets (`#strong[`) last began: it is read like the start of a line.
    opened: Option<usize>,
    /// Where an unwrapped container (`Cite`, plain `Span`) last began: `(` there has no preceding
    /// space within the container, so pandoc escapes it (`\(`).
    nested: Option<usize>,
}

impl InlineWriter {
    fn at_line_start(&self) -> bool {
        self.s.ends_with('\n') || self.opened == Some(self.s.len())
    }

    fn write(&mut self, ils: &[Inline]) {
        for il in ils {
            self.one(il);
        }
    }

    fn wrapped(&mut self, f: &str, x: &[Inline]) {
        self.s.push_str(&format!("#{f}["));
        self.opened = Some(self.s.len());
        self.write(x);
        self.s.push(']');
    }

    fn one(&mut self, il: &Inline) {
        match il {
            Inline::Str(t) => {
                let start = self.at_line_start();
                let prev = if self.nested == Some(self.s.len()) {
                    None
                } else {
                    self.s.chars().last()
                };
                self.s.push_str(&escape(t, start, prev));
            }
            // as pandoc's layout does: no space at a line's start, none doubled, and one line
            // break where two meet (around something not written, like raw TeX)
            Inline::Space => {
                if !self.s.is_empty() && !self.s.ends_with([' ', '\n']) {
                    self.s.push(' ');
                }
            }
            Inline::SoftBreak => {
                while self.s.ends_with(' ') && !self.s.ends_with("\\ ") {
                    self.s.pop();
                }
                if !self.s.is_empty() && !self.s.ends_with('\n') {
                    self.s.push('\n');
                }
            }
            Inline::LineBreak => self.s.push_str(" \\ "),
            Inline::Emph(x) => self.wrapped("emph", x),
            Inline::Underline(x) => self.wrapped("underline", x),
            Inline::Strong(x) => self.wrapped("strong", x),
            Inline::Strikeout(x) => self.wrapped("strike", x),
            Inline::Superscript(x) => self.wrapped("super", x),
            Inline::Subscript(x) => self.wrapped("sub", x),
            Inline::SmallCaps(x) => self.wrapped("smallcaps", x),
            Inline::Quoted(double, x) => {
                let q = if *double { "\"" } else { "'" };
                self.s.push_str(q);
                self.write(x);
                self.s.push_str(q);
            }
            Inline::Cite(_, x) => {
                let saved = self.nested;
                self.nested = Some(self.s.len());
                self.write(x);
                if self.nested == Some(self.s.len()) {
                    self.nested = saved;
                }
            }
            Inline::Code(attr, t) => {
                if let Some(lang) = attr.classes.first() {
                    self.s.push_str(&format!("#raw(lang:\"{}\", \"{}\")", esc_string(lang), esc_string(t)));
                } else if t.contains('`') {
                    self.s.push_str(&format!("#raw(\"{}\")", esc_string(t)));
                } else {
                    self.s.push_str(&format!("`{t}`"));
                }
            }
            Inline::Math(display, tex) => match math::tex_to_typst(tex) {
                Ok((m, label)) => {
                    if *display {
                        self.s.push_str(&format!("$ {m} $"));
                    } else {
                        self.s.push_str(&format!("${m}$"));
                    }
                    if let Some(l) = label {
                        self.s.push_str(&format!("<{l}>"));
                    }
                }
                Err(why) => fail(why),
            },
            Inline::RawInline(fmt, t) => {
                if fmt == super::inlines::UNSUPPORTED {
                    fail(t.clone());
                } else if fmt == "typst" {
                    self.s.push_str(t);
                }
            }
            Inline::Link(_, x, url, _) => self.link(x, url),
            Inline::Image(attr, alt, src, _) => {
                self.s.push_str(&format!("#box({})", image_call(attr, alt, src)));
            }
            Inline::Note(bs) => {
                let body = blocks_after(bs).chomped();
                self.s.push_str(&format!("#footnote[{body}]"));
            }
            Inline::Span(attr, x) => {
                let mut wraps = Vec::new();
                for (class, f) in [("underline", "underline"), ("smallcaps", "smallcaps"), ("mark", "highlight")] {
                    if attr.has_class(class) {
                        wraps.push(f);
                    }
                }
                for f in &wraps {
                    self.s.push_str(&format!("#{f}["));
                    self.opened = Some(self.s.len());
                }
                let saved = self.nested;
                if wraps.is_empty() {
                    self.nested = Some(self.s.len());
                }
                self.write(x);
                if wraps.is_empty() && self.nested == Some(self.s.len()) {
                    self.nested = saved;
                }
                for _ in &wraps {
                    self.s.push(']');
                }
                if !attr.id.is_empty() {
                    self.s.push_str(&label(&attr.id));
                }
            }
        }
    }

    fn link(&mut self, x: &[Inline], url: &str) {
        let target = if let Some(id) = url.strip_prefix('#') {
            label(id)
        } else {
            format!("\"{}\"", esc_string(url))
        };
        // an autolink: its text is the address itself
        if matches!(x, [Inline::Str(t)] if t == url) {
            self.s.push_str(&format!("#link({target})"));
        } else {
            self.s.push_str(&format!("#link({target})["));
            self.opened = Some(self.s.len());
            self.write(x);
            self.s.push(']');
        }
    }
}

/// A Str escaped for Typst markup. `start`: it begins a line; `prev`: the character before it.
fn escape(t: &str, start: bool, prev: Option<char>) -> String {
    let mut out = String::with_capacity(t.len());
    let chars: Vec<char> = t.chars().collect();
    // at the start of a line: what would begin a heading, list or term
    if start && let Some(&c) = chars.first() {
        let lead = matches!(c, '=' | '+' | '-');
        let numbered = {
            let digits = chars.iter().take_while(|c| c.is_ascii_digit()).count();
            digits > 0 && chars.len() == digits + 1 && chars[digits] == '.'
        };
        if lead || numbered {
            out.push('\\');
        }
    }
    // `//` is escaped only inside one piece of text
    let mut last = None;
    for (i, &c) in chars.iter().enumerate() {
        match c {
            // `(` right after markup (`]`, `$`, a quote …) would be read as arguments
            '(' if i == 0 && prev.is_none_or(|p| !p.is_whitespace()) => {
                out.push('\\');
                out.push(c);
            }
            // `.` beginning a word before more text (it could be read as a field access)
            '.' if i == 0 && i + 1 < chars.len() => {
                out.push('\\');
                out.push(c);
            }
            // `;` only where it begins a word (it could end an expression before it)
            ';' if i == 0 => {
                out.push('\\');
                out.push(c);
            }
            '#' | '$' | '@' | '*' | '_' | '\\' | '<' | '>' | '[' | ']' | '`' | '~' | '"' | '\'' => {
                out.push('\\');
                out.push(c);
            }
            '/' => {
                if last == Some('/') || (i == 0 && start) {
                    out.push('\\');
                }
                out.push('/');
            }
            '\u{a0}' => out.push('~'),
            '\u{2013}' => out.push_str("--"),
            '\u{2014}' => out.push_str("---"),
            '\u{2019}' => out.push('\''),
            _ => out.push(c),
        }
        last = Some(c);
    }
    out
}
