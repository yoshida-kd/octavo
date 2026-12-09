//! The document tree: the same shape as pandoc's (so a document read here and one read by pandoc
//! can be compared), only the parts Octavo's Markdown uses.

/// Identifier, classes, key-value pairs (`{#id .class key=value}`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attr {
    pub id: String,
    pub classes: Vec<String>,
    pub kv: Vec<(String, String)>,
}

impl Attr {
    pub fn has_class(&self, c: &str) -> bool {
        self.classes.iter().any(|x| x == c)
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.kv.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ListStyle {
    Default,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ListDelim {
    Default,
    Period,
    OneParen,
    TwoParens,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Default,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub align: Align,
    pub rowspan: usize,
    pub colspan: usize,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub attr: Attr,
    pub caption: Vec<Block>,
    pub aligns: Vec<Align>,
    /// Relative column widths (None = left to the writer).
    pub widths: Vec<Option<f64>>,
    pub head: Vec<Vec<Cell>>,
    pub body: Vec<Vec<Cell>>,
}

// The names are pandoc's.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Plain(Vec<Inline>),
    Para(Vec<Inline>),
    LineBlock(Vec<Vec<Inline>>),
    CodeBlock(Attr, String),
    RawBlock(String, String),
    BlockQuote(Vec<Block>),
    OrderedList(usize, ListStyle, ListDelim, Vec<Vec<Block>>),
    BulletList(Vec<Vec<Block>>),
    DefinitionList(Vec<(Vec<Inline>, Vec<Vec<Block>>)>),
    Header(usize, Attr, Vec<Inline>),
    HorizontalRule,
    Table(Box<Table>),
    Figure(Attr, Vec<Block>, Vec<Block>),
    Div(Attr, Vec<Block>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CiteMode {
    AuthorInText,
    SuppressAuthor,
    Normal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Citation {
    pub id: String,
    pub prefix: Vec<Inline>,
    pub suffix: Vec<Inline>,
    pub mode: CiteMode,
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Str(String),
    Emph(Vec<Inline>),
    Underline(Vec<Inline>),
    Strong(Vec<Inline>),
    Strikeout(Vec<Inline>),
    Superscript(Vec<Inline>),
    Subscript(Vec<Inline>),
    SmallCaps(Vec<Inline>),
    /// true = double quotes
    Quoted(bool, Vec<Inline>),
    Cite(Vec<Citation>, Vec<Inline>),
    Code(Attr, String),
    Space,
    SoftBreak,
    LineBreak,
    /// true = display math
    Math(bool, String),
    RawInline(String, String),
    Link(Attr, Vec<Inline>, String, String),
    Image(Attr, Vec<Inline>, String, String),
    Note(Vec<Block>),
    Span(Attr, Vec<Inline>),
}
