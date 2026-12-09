// Ported from citeproc 0.13.0.1 (Citeproc.Types),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::unicode::Lang;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

/// Options affecting the output in ways that go beyond what can be specified in styles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CiteprocOptions {
    pub link_citations: bool,
    pub link_bibliography: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CiteprocError {
    XmlError(String),
    ParseError(String),
    LocaleNotFound(String),
}

impl std::fmt::Display for CiteprocError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CiteprocError::XmlError(t) => write!(f, "CiteprocXMLError: {t}"),
            CiteprocError::ParseError(t) => write!(f, "CiteprocParseError: {t}"),
            CiteprocError::LocaleNotFound(t) => write!(f, "CiteprocLocaleNotFound: {t}"),
        }
    }
}

impl std::error::Error for CiteprocError {}

/// Trait for structured output formats supported by citeproc.
pub trait CiteprocOutput: Clone + PartialEq + Eq + PartialOrd + Ord + std::fmt::Debug + Default {
    fn to_text(&self) -> String;
    fn from_text(s: &str) -> Self;
    fn concat(self, other: Self) -> Self;
    fn concat_all(items: impl IntoIterator<Item = Self>) -> Self {
        items
            .into_iter()
            .fold(Self::default(), |acc, x| acc.concat(x))
    }
    fn drop_text_while<F: FnMut(char) -> bool>(self, f: F) -> Self;
    fn drop_text_while_end<F: FnMut(char) -> bool>(self, f: F) -> Self;
    fn add_font_variant(self, v: FontVariant) -> Self;
    fn add_font_style(self, s: FontStyle) -> Self;
    fn add_font_weight(self, w: FontWeight) -> Self;
    fn add_text_decoration(self, d: TextDecoration) -> Self;
    fn add_vertical_align(self, a: VerticalAlign) -> Self;
    fn add_text_case(self, lang: Option<&Lang>, c: TextCase) -> Self;
    fn add_display(self, d: DisplayStyle) -> Self;
    fn add_quotes(self) -> Self;
    fn move_punctuation_inside_quotes(self) -> Self;
    fn in_note(self) -> Self;
    fn map_text<F: FnMut(&str) -> String>(self, f: F) -> Self;
    fn add_hyperlink(self, url: &str) -> Self;
    fn localize_quotes(self, locale: &Locale) -> Self;

    fn from_csl_json_str(s: &str) -> Self {
        parse_csl_json(&Locale::default(), s)
    }
}

pub fn add_formatting<A: CiteprocOutput>(locale: &Locale, f: &Formatting, x: A) -> A {
    if x.to_text().is_empty() {
        return A::default();
    }
    let add_suffix = |z: A| -> A {
        if let Some(ref s) = f.suffix {
            A::concat_all(fix_punct(vec![z, parse_csl_json(locale, s)]))
        } else {
            z
        }
    };
    let add_prefix = |z: A| -> A {
        if let Some(ref s) = f.prefix {
            A::concat_all(fix_punct(vec![parse_csl_json(locale, s), z]))
        } else {
            z
        }
    };

    let mut cur = x;
    if f.strip_periods {
        cur = cur.map_text(|t| t.chars().filter(|&c| c != '.').collect());
    }
    if f.affixes_inside {
        cur = add_prefix(add_suffix(cur));
    }
    if let Some(fs) = f.font_style {
        cur = cur.add_font_style(fs);
    }
    if let Some(tc) = f.text_case {
        cur = cur.add_text_case(f.lang.as_ref(), tc);
    }
    if let Some(fv) = f.font_variant {
        cur = cur.add_font_variant(fv);
    }
    if let Some(fw) = f.font_weight {
        cur = cur.add_font_weight(fw);
    }
    if let Some(td) = f.text_decoration {
        cur = cur.add_text_decoration(td);
    }
    if let Some(va) = f.vertical_align {
        cur = cur.add_vertical_align(va);
    }
    if f.quotes {
        cur = cur.add_quotes();
    }
    if !f.affixes_inside {
        cur = add_prefix(add_suffix(cur));
    }
    if let Some(disp) = f.display {
        cur = cur.add_display(disp);
    }
    cur
}

/// The identifier used to identify a work in a bibliographic database.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemId(pub String);

impl ItemId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CitationItemType {
    AuthorOnly,
    SuppressAuthor,
    NormalCite,
}

impl Serialize for CitationItemType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let s = match self {
            CitationItemType::AuthorOnly => "author-only",
            CitationItemType::SuppressAuthor => "suppress-author",
            CitationItemType::NormalCite => "normal-cite",
        };
        serializer.serialize_str(s)
    }
}

impl<'de> Deserialize<'de> for CitationItemType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        match s.as_str() {
            "author-only" => Ok(CitationItemType::AuthorOnly),
            "suppress-author" => Ok(CitationItemType::SuppressAuthor),
            "normal-cite" => Ok(CitationItemType::NormalCite),
            other => Err(serde::de::Error::custom(format!("Unknown type {other}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CitationItem<A> {
    pub id: ItemId,
    pub label: Option<String>,
    pub locator: Option<String>,
    pub item_type: CitationItemType,
    pub prefix: Option<A>,
    pub suffix: Option<A>,
    pub data: Option<Reference<A>>,
}

impl<A: CiteprocOutput> CitationItem<A> {
    pub fn from_json_value(v: &Value) -> Result<Self, String> {
        let obj = v.as_object().ok_or("CitationItem must be an object")?;
        let id = ItemId(as_text(
            obj.get("id").ok_or("CitationItem missing id")?,
        )?);
        let label = match obj.get("label") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Null) | None => None,
            Some(other) => return Err(format!("CitationItem label not string: {other}")),
        };
        let locator = match obj.get("locator") {
            Some(val) => as_text(val).ok(),
            None => None,
        };
        let item_type = match obj.get("type").and_then(|v| v.as_str()) {
            Some("author-only") => CitationItemType::AuthorOnly,
            Some("suppress-author") => CitationItemType::SuppressAuthor,
            Some("normal-cite") => CitationItemType::NormalCite,
            _ => {
                let suppress = obj
                    .get("suppress-author")
                    .and_then(|x| as_bool(x).ok())
                    .unwrap_or(false);
                let author_only = obj
                    .get("author-only")
                    .and_then(|x| as_bool(x).ok())
                    .unwrap_or(false);
                if suppress {
                    CitationItemType::SuppressAuthor
                } else if author_only {
                    CitationItemType::AuthorOnly
                } else {
                    CitationItemType::NormalCite
                }
            }
        };
        let prefix = match obj.get("prefix") {
            Some(Value::String(s)) => Some(A::from_csl_json_str(s)),
            Some(Value::Null) | None => None,
            Some(other) => return Err(format!("CitationItem prefix not string: {other}")),
        };
        let suffix = match obj.get("suffix") {
            Some(Value::String(s)) => Some(A::from_csl_json_str(s)),
            Some(Value::Null) | None => None,
            Some(other) => return Err(format!("CitationItem suffix not string: {other}")),
        };
        let data = match obj.get("itemData") {
            Some(Value::Null) | None => None,
            Some(val) => Some(Reference::from_json_value(val)?),
        };
        Ok(CitationItem {
            id,
            label,
            locator,
            item_type,
            prefix,
            suffix,
            data,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Citation<A> {
    pub id: Option<String>,
    pub reset_position: bool,
    pub note_number: Option<i32>,
    pub prefix: Option<A>,
    pub suffix: Option<A>,
    pub items: Vec<CitationItem<A>>,
}

impl<A: CiteprocOutput> Citation<A> {
    pub fn from_json_value(v: &Value) -> Result<Self, String> {
        if let Some(arr) = v.as_array() {
            if let Some(first) = arr.first() {
                if let Some(obj) = first.as_object()
                    && obj.contains_key("citationItems")
                {
                    let id = obj
                        .get("citationID")
                        .and_then(|x| x.as_str())
                        .map(str::to_string);
                    let reset_position = obj
                        .get("citationResetPosition")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false);
                    let note_number = obj
                        .get("properties")
                        .and_then(|p| p.as_object())
                        .and_then(|p| p.get("noteIndex"))
                        .and_then(|n| as_i32(n).ok());
                    let prefix = obj
                        .get("citationPrefix")
                        .and_then(|x| x.as_str())
                        .map(A::from_csl_json_str);
                    let suffix = obj
                        .get("citationSuffix")
                        .and_then(|x| x.as_str())
                        .map(A::from_csl_json_str);
                    let items_arr = obj
                        .get("citationItems")
                        .and_then(|x| x.as_array())
                        .ok_or("citationItems must be an array")?;
                    let items = items_arr
                        .iter()
                        .map(CitationItem::from_json_value)
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok(Citation {
                        id,
                        reset_position,
                        note_number,
                        prefix,
                        suffix,
                        items,
                    });
                }
                if first.is_array()
                    && let Ok(items) = first
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(CitationItem::from_json_value)
                        .collect::<Result<Vec<_>, _>>()
                {
                    return Ok(Citation {
                        id: None,
                        reset_position: false,
                        note_number: None,
                        prefix: None,
                        suffix: None,
                        items,
                    });
                }
            }
            // Fallback: array of CitationItems directly (CITATION-ITEMS format)
            let items = arr
                .iter()
                .map(CitationItem::from_json_value)
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(Citation {
                id: None,
                reset_position: false,
                note_number: None,
                prefix: None,
                suffix: None,
                items,
            });
        }
        if let Some(obj) = v.as_object() {
            let id = obj
                .get("citationID")
                .and_then(|x| x.as_str())
                .map(str::to_string);
            let reset_position = obj
                .get("citationResetPosition")
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            let note_number = obj
                .get("citationNoteNumber")
                .and_then(|n| as_i32(n).ok());
            let prefix = obj
                .get("citationPrefix")
                .and_then(|x| x.as_str())
                .map(A::from_csl_json_str);
            let suffix = obj
                .get("citationSuffix")
                .and_then(|x| x.as_str())
                .map(A::from_csl_json_str);
            let items_arr = obj
                .get("citationItems")
                .and_then(|x| x.as_array())
                .ok_or("Citation object missing citationItems array")?;
            let items = items_arr
                .iter()
                .map(CitationItem::from_json_value)
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(Citation {
                id,
                reset_position,
                note_number,
                prefix,
                suffix,
                items,
            });
        }
        Err(format!("Invalid Citation JSON: {v}"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    All,
    Any,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Condition {
    HasVariable(Variable),
    HasType(Vec<String>),
    IsUncertainDate(Variable),
    IsNumeric(Variable),
    HasLocatorType(Variable),
    HasPosition(Position),
    WouldDisambiguate,
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Position {
    FirstPosition,
    IbidWithLocator,
    Ibid,
    NearNote,
    Subsequent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DateType {
    LocalizedNumeric,
    LocalizedText,
    NonLocalized,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowDateParts {
    YearMonthDay,
    YearMonth,
    Year,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DPName {
    Year,
    Month,
    Day,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DPForm {
    Numeric,
    NumericLeadingZeros,
    Ordinal,
    Long,
    Short,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DP {
    pub name: DPName,
    pub form: DPForm,
    pub range_delimiter: String,
    pub formatting: Formatting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableForm {
    Short,
    Long,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextType {
    Variable(VariableForm, Variable),
    Macro(String),
    Term(Term),
    Value(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberForm {
    Numeric,
    Ordinal,
    LongOrdinal,
    Roman,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pluralize {
    Contextual,
    Always,
    Never,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NamesFormat {
    pub label: Option<(TermForm, Pluralize, Formatting)>,
    pub et_al: Option<(String, Formatting)>,
    pub name: Option<(NameFormat, Formatting)>,
    pub label_before_name: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DelimiterPrecedes {
    Contextual,
    AfterInvertedName,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameForm {
    Long,
    Short,
    Count,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameAsSortOrder {
    First,
    All,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NameFormat {
    pub given_formatting: Option<Formatting>,
    pub family_formatting: Option<Formatting>,
    pub and_style: Option<TermForm>,
    pub delimiter: Option<String>,
    pub delimiter_precedes_et_al: Option<DelimiterPrecedes>,
    pub delimiter_precedes_last: Option<DelimiterPrecedes>,
    pub et_al_min: Option<i32>,
    pub et_al_use_first: Option<i32>,
    pub et_al_subsequent_use_first: Option<i32>,
    pub et_al_subsequent_min: Option<i32>,
    pub et_al_use_last: Option<bool>,
    pub form: Option<NameForm>,
    pub initialize: Option<bool>,
    pub initialize_with: Option<String>,
    pub as_sort_order: Option<NameAsSortOrder>,
    pub sort_separator: Option<String>,
}

impl NameFormat {
    /// Combine two `NameFormat`s, with `other` filling `None` fields in `self`.
    pub fn combine(&self, other: &NameFormat) -> NameFormat {
        NameFormat {
            given_formatting: self
                .given_formatting
                .clone()
                .or_else(|| other.given_formatting.clone()),
            family_formatting: self
                .family_formatting
                .clone()
                .or_else(|| other.family_formatting.clone()),
            and_style: self.and_style.or(other.and_style),
            delimiter: self.delimiter.clone().or_else(|| other.delimiter.clone()),
            delimiter_precedes_et_al: self
                .delimiter_precedes_et_al
                .or(other.delimiter_precedes_et_al),
            delimiter_precedes_last: self
                .delimiter_precedes_last
                .or(other.delimiter_precedes_last),
            et_al_min: self.et_al_min.or(other.et_al_min),
            et_al_use_first: self.et_al_use_first.or(other.et_al_use_first),
            et_al_subsequent_use_first: self
                .et_al_subsequent_use_first
                .or(other.et_al_subsequent_use_first),
            et_al_subsequent_min: self.et_al_subsequent_min.or(other.et_al_subsequent_min),
            et_al_use_last: self.et_al_use_last.or(other.et_al_use_last),
            form: self.form.or(other.form),
            initialize: self.initialize.or(other.initialize),
            initialize_with: self
                .initialize_with
                .clone()
                .or_else(|| other.initialize_with.clone()),
            as_sort_order: self.as_sort_order.or(other.as_sort_order),
            sort_separator: self
                .sort_separator
                .clone()
                .or_else(|| other.sort_separator.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ElementType {
    Text(TextType),
    Date(Variable, DateType, Option<ShowDateParts>, Vec<DP>),
    Number(Variable, NumberForm),
    Names(Vec<Variable>, Box<NamesFormat>, Vec<Element>),
    Label(Variable, TermForm, Pluralize),
    Group(bool, Vec<Element>),
    Choose(Vec<(Match, Vec<Condition>, Vec<Element>)>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Formatting {
    pub lang: Option<Lang>,
    pub font_style: Option<FontStyle>,
    pub font_variant: Option<FontVariant>,
    pub font_weight: Option<FontWeight>,
    pub text_decoration: Option<TextDecoration>,
    pub vertical_align: Option<VerticalAlign>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    pub display: Option<DisplayStyle>,
    pub text_case: Option<TextCase>,
    pub delimiter: Option<String>,
    pub strip_periods: bool,
    pub quotes: bool,
    pub affixes_inside: bool,
}

impl Formatting {
    pub fn combine(&self, other: &Formatting) -> Formatting {
        Formatting {
            lang: self.lang.clone().or_else(|| other.lang.clone()),
            font_style: self.font_style.or(other.font_style),
            font_variant: self.font_variant.or(other.font_variant),
            font_weight: self.font_weight.or(other.font_weight),
            text_decoration: self.text_decoration.or(other.text_decoration),
            vertical_align: self.vertical_align.or(other.vertical_align),
            prefix: self.prefix.clone().or_else(|| other.prefix.clone()),
            suffix: self.suffix.clone().or_else(|| other.suffix.clone()),
            display: self.display.or(other.display),
            text_case: self.text_case.or(other.text_case),
            delimiter: self.delimiter.clone().or_else(|| other.delimiter.clone()),
            strip_periods: self.strip_periods || other.strip_periods,
            quotes: self.quotes || other.quotes,
            affixes_inside: self.affixes_inside || other.affixes_inside,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextCase {
    Lowercase,
    Uppercase,
    CapitalizeFirst,
    CapitalizeAll,
    SentenceCase,
    TitleCase,
    PreserveCase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayStyle {
    Block,
    LeftMargin,
    RightInline,
    Indent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontStyle {
    Normal,
    Italic,
    Oblique,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontVariant {
    Normal,
    SmallCaps,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontWeight {
    Normal,
    Bold,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextDecoration {
    None,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalAlign {
    Baseline,
    Sup,
    Sub,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub element_type: ElementType,
    pub formatting: Formatting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SortKey {
    Variable(SortDirection, Variable),
    Macro(SortDirection, Box<NameFormat>, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortKeyValue(pub SortDirection, pub Option<Vec<String>>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub options: LayoutOptions,
    pub formatting: Formatting,
    pub elements: Vec<Element>,
    pub sort_keys: Vec<SortKey>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutOptions {
    pub collapse: Option<Collapsing>,
    pub year_suffix_delimiter: Option<String>,
    pub after_collapse_delimiter: Option<String>,
    pub name_format: NameFormat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collapsing {
    CitationNumber,
    Year,
    YearSuffix,
    YearSuffixRanged,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DisambiguationStrategy {
    pub add_names: bool,
    pub add_given_names: Option<GivenNameDisambiguationRule>,
    pub add_year_suffix: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GivenNameDisambiguationRule {
    AllNames,
    AllNamesWithInitials,
    PrimaryName,
    PrimaryNameWithInitials,
    ByCite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoteNonDroppingParticle {
    DisplayAndSort,
    SortOnly,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleOptions {
    pub is_note_style: bool,
    pub default_locale: Option<Lang>,
    pub demote_non_dropping_particle: DemoteNonDroppingParticle,
    pub initialize_with_hyphen: bool,
    pub page_range_format: Option<PageRangeFormat>,
    pub page_range_delimiter: Option<String>,
    pub disambiguation: DisambiguationStrategy,
    pub near_note_distance: Option<i32>,
    pub cite_group_delimiter: Option<String>,
    pub line_spacing: Option<i32>,
    pub entry_spacing: Option<i32>,
    pub hanging_indent: bool,
    pub second_field_align: Option<SecondFieldAlign>,
    pub subsequent_author_substitute: Option<SubsequentAuthorSubstitute>,
    pub uses_year_suffix_variable: bool,
    pub name_format: NameFormat,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubsequentAuthorSubstitute {
    pub substitute: String,
    pub rule: SubsequentAuthorSubstituteRule,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubsequentAuthorSubstituteRule {
    CompleteAll,
    CompleteEach,
    PartialEach,
    PartialFirst,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecondFieldAlign {
    Flush,
    Margin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PageRangeFormat {
    Chicago15,
    Chicago16,
    Expanded,
    Minimal,
    MinimalTwo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    pub csl_version: (i32, i32, i32),
    pub options: StyleOptions,
    pub citation: Layout,
    pub bibliography: Option<Layout>,
    pub locales: Vec<Locale>,
    pub abbreviations: Option<Abbreviations>,
    pub macros: BTreeMap<String, Vec<Element>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TermForm {
    Long,
    Short,
    Verb,
    VerbShort,
    Symbol,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TermNumber {
    Singular,
    Plural,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TermGender {
    Masculine,
    Feminine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TermMatch {
    LastDigit,
    LastTwoDigits,
    WholeNumber,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    pub name: String,
    pub form: TermForm,
    pub number: Option<TermNumber>,
    pub gender: Option<TermGender>,
    pub gender_form: Option<TermGender>,
    pub term_match: Option<TermMatch>,
}

impl Default for Term {
    fn default() -> Self {
        Self::empty()
    }
}

impl Term {
    pub fn empty() -> Self {
        Self {
            name: String::new(),
            form: TermForm::Long,
            number: None,
            gender: None,
            gender_form: None,
            term_match: None,
        }
    }

    /// Mirrors Haskell's custom `Ord Term` `(<=)` predicate in `Citeproc.Types`.
    pub fn matches_term(&self, other: &Term) -> bool {
        self.name == other.name
            && self.form == other.form
            && (self.number.is_none() || other.number.is_none() || self.number == other.number)
            && (self.gender.is_none() || other.gender.is_none() || self.gender == other.gender)
            && (self.gender_form.is_none()
                || other.gender_form.is_none()
                || self.gender_form == other.gender_form)
            && (self.term_match.is_none()
                || other.term_match.is_none()
                || self.term_match == other.term_match)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Locale {
    pub language: Option<Lang>,
    pub punctuation_in_quote: Option<bool>,
    pub limit_day_ordinals_to_day_1: Option<bool>,
    pub date: BTreeMap<DateType, Element>,
    pub terms: BTreeMap<String, Vec<(Term, String)>>,
}

impl Locale {
    /// Left-biased union (`self <> other` in Haskell).
    pub fn merge(&self, other: &Locale) -> Locale {
        let mut date = other.date.clone();
        for (k, v) in &self.date {
            date.insert(*k, v.clone());
        }
        let mut terms = other.terms.clone();
        for (k, v) in &self.terms {
            terms
                .entry(k.clone())
                .and_modify(|existing| {
                    let mut combined = v.clone();
                    combined.extend(existing.iter().cloned());
                    *existing = combined;
                })
                .or_insert_with(|| v.clone());
        }
        Locale {
            language: self.language.clone().or_else(|| other.language.clone()),
            punctuation_in_quote: self.punctuation_in_quote.or(other.punctuation_in_quote),
            limit_day_ordinals_to_day_1: self
                .limit_day_ordinals_to_day_1
                .or(other.limit_day_ordinals_to_day_1),
            date,
            terms,
        }
    }
}

/// Case-insensitive variable name (mirrors `Data.CaseInsensitive.CI Text`).
#[derive(Clone, Debug)]
pub struct Variable {
    original: String,
    folded: String,
}

impl Variable {
    pub fn new(s: impl Into<String>) -> Self {
        let original = s.into();
        let folded = original.to_lowercase();
        Self { original, folded }
    }

    pub fn original(&self) -> &str {
        &self.original
    }

    pub fn folded(&self) -> &str {
        &self.folded
    }

    pub fn is_empty(&self) -> bool {
        self.original.is_empty()
    }
}

impl Default for Variable {
    fn default() -> Self {
        Self::new("")
    }
}

impl From<&str> for Variable {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl From<String> for Variable {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}

impl PartialEq for Variable {
    fn eq(&self, other: &Self) -> bool {
        self.folded == other.folded
    }
}

impl Eq for Variable {}

impl PartialEq<&str> for Variable {
    fn eq(&self, other: &&str) -> bool {
        self.folded == other.to_lowercase()
    }
}

impl PartialOrd for Variable {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Variable {
    fn cmp(&self, other: &Self) -> Ordering {
        self.folded.cmp(&other.folded)
    }
}

impl Hash for Variable {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.folded.hash(state);
    }
}

pub fn to_variable(s: &str) -> Variable {
    Variable::new(s)
}

pub fn from_variable(v: &Variable) -> &str {
    v.original()
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reference<A> {
    pub id: ItemId,
    pub ref_type: String,
    pub disambiguation: Option<DisambiguationData>,
    pub variables: BTreeMap<Variable, Val<A>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DisambiguationData {
    pub year_suffix: Option<i32>,
    pub name_map: BTreeMap<Name, NameHints>,
    pub et_al_names: Option<i32>,
    pub condition: bool,
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NameHints {
    AddInitials,
    AddGivenName,
    AddInitialsIfPrimary,
    AddGivenNameIfPrimary,
}

impl<A: CiteprocOutput> Reference<A> {
    pub fn lookup_variable(&self, v: &Variable) -> Option<Val<A>> {
        if v.folded() == "id" {
            return if self.id.0.is_empty() {
                None
            } else {
                Some(Val::Text(self.id.0.clone()))
            };
        }
        if v.folded() == "type" {
            return if self.ref_type.is_empty() {
                None
            } else {
                Some(Val::Text(self.ref_type.clone()))
            };
        }
        if v.folded() == "page-first" {
            if let Some(val) = self.variables.get(v) {
                return Some(val.clone());
            }
            return match self.variables.get(&Variable::new("pages")) {
                Some(Val::Num(n)) => Some(Val::Num(*n)),
                Some(Val::Text(t)) => {
                    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
                    digits.parse::<i32>().ok().map(Val::Num)
                }
                Some(Val::Fancy(x)) => {
                    let t = x.to_text();
                    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
                    digits.parse::<i32>().ok().map(Val::Num)
                }
                _ => None,
            };
        }
        self.variables.get(v).cloned()
    }

    pub fn from_json_value(v: &Value) -> Result<Self, String> {
        let obj = v.as_object().ok_or("Reference must be a JSON object")?;
        // Use BTreeMap<Variable, Value> to match Haskell's M.toList sorted order.
        let mut raw_map: BTreeMap<Variable, Value> = BTreeMap::new();
        for (k, val) in obj {
            raw_map.insert(Variable::new(k.as_str()), val.clone());
        }
        let mut ref_item = Reference {
            id: ItemId(String::new()),
            ref_type: String::new(),
            disambiguation: None,
            variables: BTreeMap::new(),
        };
        for (k, val) in raw_map {
            apply_ref_field(&mut ref_item, k, &val)?;
        }
        Ok(ref_item)
    }
}

fn read_string_val(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i.to_string())
            } else {
                Err(format!("expected int number, got {n}"))
            }
        }
        other => Err(format!("expected String or Number, got {other}")),
    }
}

fn apply_ref_field<A: CiteprocOutput>(
    r: &mut Reference<A>,
    k: Variable,
    v: &Value,
) -> Result<(), String> {
    if k.folded() == "id" {
        r.id = ItemId(read_string_val(v)?);
        return Ok(());
    }
    if k.folded() == "type" {
        r.ref_type = read_string_val(v)?;
        return Ok(());
    }
    if k.folded() == "journalabbreviation" || k.folded() == "shorttitle" {
        return apply_ref_field(r, Variable::new("container-title-short"), v);
    }
    if k.folded() == "note" {
        let t = v
            .as_str()
            .ok_or_else(|| format!("note field must be string, got {v}"))?;
        let (kvs, rest) = parse_note(t);
        for (nk, nv) in consolidate_name_variables(kvs) {
            apply_ref_field(r, nk, &nv)?;
        }
        if !rest.is_empty() {
            r.variables
                .insert(Variable::new("note"), Val::Text(rest));
        }
        return Ok(());
    }

    match variable_type(&k) {
        VariableType::String => {
            let s = read_string_val(v)?;
            r.variables.insert(k, Val::Text(s));
        }
        VariableType::Standard => {
            if let Some(s) = v.as_str() {
                r.variables.insert(k, Val::Fancy(A::from_csl_json_str(s)));
            } else {
                let s = read_string_val(v)?;
                r.variables.insert(k, Val::Text(s));
            }
        }
        VariableType::Number => match v {
            Value::String(s) => {
                r.variables.insert(k, Val::Fancy(A::from_csl_json_str(s)));
            }
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    r.variables.insert(k, Val::Num(i as i32));
                } else {
                    return Err(format!("NumberVariable non-integer {n}"));
                }
            }
            other => return Err(format!("expected String or Number for {k:?}, got {other}")),
        },
        VariableType::Date => {
            let d = Date::from_json_value(v)?;
            r.variables.insert(k, Val::Date(d));
        }
        VariableType::Name => {
            let arr = v
                .as_array()
                .ok_or_else(|| format!("NameVariable {k:?} must be array, got {v}"))?;
            let names = arr
                .iter()
                .map(Name::from_json_value)
                .collect::<Result<Vec<_>, _>>()?;
            r.variables.insert(k, Val::Names(names));
        }
        VariableType::Unknown => match v {
            Value::String(s) => {
                r.variables.insert(k, Val::Fancy(A::from_csl_json_str(s)));
            }
            Value::Number(_) => {
                if let Ok(s) = read_string_val(v) {
                    r.variables.insert(k, Val::Text(s));
                }
            }
            _ => {}
        },
    }
    Ok(())
}

fn consolidate_name_variables(kvs: Vec<(Variable, String)>) -> Vec<(Variable, Value)> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut remaining = kvs;
    while !remaining.is_empty() {
        let (k, v) = remaining.remove(0);
        if variable_type(&k) == VariableType::Name {
            let mut vals = vec![Value::String(v)];
            let mut rest = Vec::new();
            for (k2, v2) in remaining {
                if k2 == k {
                    vals.push(Value::String(v2));
                } else {
                    rest.push((k2, v2));
                }
            }
            remaining = rest;
            out.push((k, Value::Array(vals)));
        } else {
            out.push((k, Value::String(v)));
        }
        i += 1;
        let _ = i;
    }
    out
}

pub fn parse_note(t: &str) -> (Vec<(Variable, String)>, String) {
    let mut rest = t;
    let mut kvs = Vec::new();
    loop {
        if let Some(after) = rest.strip_prefix("{:") {
            let name_len = after
                .char_indices()
                .take_while(|&(_, c)| c.is_alphabetic() || c == '-')
                .last()
                .map(|(idx, c)| idx + c.len_utf8())
                .unwrap_or(0);
            if name_len > 0 && after[name_len..].starts_with(':') {
                let name = &after[..name_len];
                let after_colon = &after[name_len + 1..];
                if let Some(close_idx) = after_colon.find('}') {
                    let val = after_colon[..close_idx].trim().to_string();
                    kvs.push((Variable::new(name), val));
                    rest = &after_colon[close_idx + 1..];
                    continue;
                }
            }
        }
        // Try pLineField: pVarname ':' takeWhile(/='\n') ('\n' | EOF)
        let name_len = rest
            .char_indices()
            .take_while(|&(_, c)| c.is_alphabetic() || c == '-')
            .last()
            .map(|(idx, c)| idx + c.len_utf8())
            .unwrap_or(0);
        if name_len > 0 && rest[name_len..].starts_with(':') {
            let name = &rest[..name_len];
            let after_colon = &rest[name_len + 1..];
            if let Some(nl_idx) = after_colon.find('\n') {
                let val = after_colon[..nl_idx].trim().to_string();
                kvs.push((Variable::new(name), val));
                rest = &after_colon[nl_idx + 1..];
                continue;
            } else {
                let val = after_colon.trim().to_string();
                kvs.push((Variable::new(name), val));
                rest = "";
                break;
            }
        }
        break;
    }
    (kvs, rest.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableType {
    Date,
    Name,
    Number,
    String,
    Standard,
    Unknown,
}

pub fn variable_type(v: &Variable) -> VariableType {
    match v.folded() {
        "accessed" | "available-date" | "container" | "event-date" | "issued"
        | "original-date" | "submitted" => VariableType::Date,

        "author"
        | "chair"
        | "collection-editor"
        | "composer"
        | "compiler"
        | "container-author"
        | "contributor"
        | "curator"
        | "director"
        | "editor"
        | "editor-translator"
        | "editorial-director"
        | "executive-producer"
        | "guest"
        | "host"
        | "illustrator"
        | "interviewer"
        | "narrator"
        | "original-author"
        | "organizer"
        | "performer"
        | "producer"
        | "recipient"
        | "reviewed-author"
        | "script-writer"
        | "series-creator"
        | "translator" => VariableType::Name,

        "chapter-number"
        | "citation-number"
        | "collection-number"
        | "edition"
        | "first-reference-note-number"
        | "issue"
        | "locator"
        | "number"
        | "number-of-pages"
        | "number-of-volumes"
        | "page"
        | "page-first"
        | "part-number"
        | "printing-number"
        | "section"
        | "supplement-number"
        | "version"
        | "volume" => VariableType::Number,

        "doi" | "isbn" | "issn" | "pmid" | "pmcid" | "url" => VariableType::String,

        "abstract"
        | "annote"
        | "archive"
        | "archive_collection"
        | "archive_location"
        | "archive-place"
        | "authority"
        | "call-number"
        | "citation-key"
        | "citation-label"
        | "collection-title"
        | "container-title"
        | "container-title-short"
        | "dimensions"
        | "division"
        | "event"
        | "event-place"
        | "event-title"
        | "genre"
        | "jurisdiction"
        | "keyword"
        | "language"
        | "license"
        | "medium"
        | "note"
        | "original-publisher"
        | "original-publisher-place"
        | "original-title"
        | "part-title"
        | "publisher"
        | "publisher-place"
        | "references"
        | "reviewed-genre"
        | "reviewed-title"
        | "scale"
        | "source"
        | "status"
        | "title"
        | "title-short"
        | "volume-title"
        | "year-suffix" => VariableType::Standard,

        _ => VariableType::Unknown,
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReferenceMap<A>(pub BTreeMap<ItemId, Reference<A>>);

/// Returns `(cleaned_refs, ref_map)`. Duplicate ids keep the LAST occurrence.
pub fn make_reference_map<A: Clone>(refs: &[Reference<A>]) -> (Vec<Reference<A>>, ReferenceMap<A>) {
    let mut seen = BTreeSet::new();
    let mut rev_rs = Vec::new();
    let mut map = BTreeMap::new();
    for r in refs.iter().rev() {
        if !seen.contains(&r.id) {
            seen.insert(r.id.clone());
            map.insert(r.id.clone(), r.clone());
            rev_rs.push(r.clone());
        }
    }
    rev_rs.reverse();
    (rev_rs, ReferenceMap(map))
}

impl<A> ReferenceMap<A> {
    pub fn lookup(&self, id: &ItemId) -> Option<&Reference<A>> {
        self.0.get(id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Val<A> {
    Text(String),
    Fancy(A),
    Num(i32),
    Names(Vec<Name>),
    Date(Date),
    Substituted,
}

impl<A: CiteprocOutput> Val<A> {
    pub fn to_text(&self) -> Option<String> {
        match self {
            Val::Text(t) => Some(t.clone()),
            Val::Fancy(x) => Some(x.to_text()),
            Val::Num(n) => Some(n.to_string()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Name {
    pub family: Option<String>,
    pub given: Option<String>,
    pub dropping_particle: Option<String>,
    pub non_dropping_particle: Option<String>,
    pub suffix: Option<String>,
    pub comma_suffix: bool,
    pub static_ordering: bool,
    pub literal: Option<String>,
}

fn fix_apos(s: &str) -> String {
    s.replace('\'', "\u{2019}")
}

impl Name {
    pub fn from_json_value(v: &Value) -> Result<Self, String> {
        if let Some(t) = v.as_str() {
            return Ok(parse_cheater_name(t));
        }
        let obj = v.as_object().ok_or("Name must be object or string")?;
        let get_str = |key: &str| -> Result<Option<String>, String> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(fix_apos(s))),
                Some(other) => Err(format!("Name.{key} expected string, got {other}")),
            }
        };
        let get_bool = |key: &str| -> Result<bool, String> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(false),
                Some(val) => as_bool(val),
            }
        };
        let raw = Name {
            family: get_str("family")?,
            given: get_str("given")?,
            dropping_particle: get_str("dropping-particle")?,
            non_dropping_particle: get_str("non-dropping-particle")?,
            suffix: get_str("suffix")?,
            comma_suffix: get_bool("comma-suffix")?,
            static_ordering: get_bool("static-ordering")?,
            literal: get_str("literal")?,
        };
        Ok(extract_particles(raw))
    }
}

fn is_particle_punct(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '-' | '\u{2013}' | '.')
}

fn is_particle_char(c: char) -> bool {
    c.is_lowercase() || is_particle_punct(c)
}

pub fn extract_particles(name: Name) -> Name {
    extract_non_dropping_particle(extract_dropping_particle(extract_suffix(name)))
}

fn extract_suffix(mut name: Name) -> Name {
    if name.suffix.is_none()
        && let Some(ref t) = name.given.clone()
    {
        if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
            name.given = Some(t[1..t.len() - 1].to_string());
        } else if let Some(comma_idx) = t.find(',')
            && comma_idx > 0
        {
            let a = &t[..comma_idx];
            let b = &t[comma_idx..];
            if let Some(rest) = b.strip_prefix(",!") {
                name.given = Some(a.to_string());
                name.suffix = Some(rest.trim().to_string());
                name.comma_suffix = true;
            } else {
                name.given = Some(a.to_string());
                name.suffix = Some(b[1..].trim().to_string());
            }
        }
    }
    name
}

fn extract_dropping_particle(mut name: Name) -> Name {
    if name.dropping_particle.is_none()
        && let Some(ref t) = name.given.clone()
    {
        let words: Vec<&str> = t.split_whitespace().collect();
        if let Some(idx) = words
            .iter()
            .position(|w| w.chars().all(is_particle_char))
            && idx > 0
            && words[idx..]
                .iter()
                .all(|w| w.chars().all(is_particle_char))
        {
            name.given = Some(words[..idx].join(" "));
            name.dropping_particle = Some(words[idx..].join(" "));
        }
    }
    name
}

fn extract_non_dropping_particle(mut name: Name) -> Name {
    if name.non_dropping_particle.is_none()
        && let Some(ref t) = name.family.clone()
    {
        if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
            name.family = Some(t[1..t.len() - 1].to_string());
        } else {
            let words: Vec<&str> = t.split_whitespace().collect();
            let prefix_len = words
                .iter()
                .take_while(|w| w.chars().all(is_particle_char))
                .count();
            if prefix_len == 0 {
                let parts: Vec<&str> = t.split(is_particle_punct).collect();
                if parts.len() == 2 && parts[0].chars().all(is_particle_char) {
                    let punct = t
                        .chars()
                        .find(|&c| is_particle_punct(c))
                        .map(|c| c.to_string())
                        .unwrap_or_default();
                    name.family = Some(parts[1].to_string());
                    name.non_dropping_particle = Some(format!("{}{punct}", parts[0]));
                }
            } else if prefix_len < words.len() {
                name.family = Some(words[prefix_len..].join(" "));
                name.non_dropping_particle = Some(words[..prefix_len].join(" "));
            }
        }
    }
    name
}

fn parse_cheater_name(t: &str) -> Name {
    let mut split = t.split("||");
    let (family, given) = match (split.next(), split.next()) {
        (Some(f), Some(g)) => (Some(f.trim().to_string()), Some(g.trim().to_string())),
        (Some(f), None) => (Some(f.trim().to_string()), None),
        _ => (None, None),
    };
    let literal = if family.is_none() && given.is_none() {
        Some(t.to_string())
    } else {
        None
    };
    extract_particles(Name {
        family,
        given,
        literal,
        ..Default::default()
    })
}

pub fn is_byzantine_name(name: &Name) -> bool {
    name.family.as_deref().is_some_and(is_byzantine)
}

fn is_byzantine_char(c: char) -> bool {
    c == '-'
        || c.is_ascii_alphanumeric()
        || ('\u{0e01}'..='\u{0e5b}').contains(&c)
        || ('\u{00c0}'..='\u{017f}').contains(&c)
        || ('\u{0370}'..='\u{03ff}').contains(&c)
        || ('\u{0400}'..='\u{052f}').contains(&c)
        || ('\u{0590}'..='\u{05d4}').contains(&c)
        || ('\u{05d6}'..='\u{05ff}').contains(&c)
        || ('\u{1f00}'..='\u{1fff}').contains(&c)
        || ('\u{0600}'..='\u{06ff}').contains(&c)
        || ('\u{200c}'..='\u{200e}').contains(&c)
        || ('\u{2018}'..='\u{2019}').contains(&c)
        || ('\u{021a}'..='\u{021b}').contains(&c)
        || ('\u{202a}'..='\u{202e}').contains(&c)
}

fn is_byzantine(t: &str) -> bool {
    t.chars().any(is_byzantine_char)
}

fn as_bool(v: &Value) -> Result<bool, String> {
    match v {
        Value::String(t) => Ok(t == "true"),
        Value::Bool(b) => Ok(*b),
        Value::Number(n) => Ok(n.as_i64() == Some(1) || n.as_f64() == Some(1.0)),
        other => Err(format!("expected Bool, got {other}")),
    }
}

fn as_text(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i.to_string())
            } else if let Some(u) = n.as_u64() {
                Ok(u.to_string())
            } else if let Some(f) = n.as_f64() {
                Ok(f.to_string())
            } else {
                Ok(n.to_string())
            }
        }
        other => Err(format!("expected String or Number, got {other}")),
    }
}

fn as_i32(v: &Value) -> Result<i32, String> {
    match v {
        Value::String(t) => read_as_int(t).ok_or_else(|| format!("not a number: {t:?}")),
        Value::Number(n) => n
            .as_i64()
            .map(|x| x as i32)
            .ok_or_else(|| format!("not an int: {n}")),
        other => Err(format!("expected Number, got {other}")),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateParts(pub Vec<i32>);

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub parts: Vec<DateParts>,
    pub circa: bool,
    pub season: Option<i32>,
    pub literal: Option<String>,
}

impl Date {
    pub fn from_json_value(v: &Value) -> Result<Self, String> {
        if let Some(t) = v.as_str() {
            return Ok(raw_date(t));
        }
        let obj = v.as_object().ok_or("Date must be object or string")?;
        if let Some(Value::String(raw)) = obj.get("raw") {
            return Ok(raw_date(raw));
        }
        let parts = match obj.get("date-parts") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(outer)) => {
                let mut dps = Vec::with_capacity(outer.len());
                for item in outer {
                    let inner = item
                        .as_array()
                        .ok_or("date-parts element must be an array")?;
                    let mut nums = Vec::new();
                    for elem in inner {
                        if let Value::String(s) = elem
                            && s.is_empty()
                        {
                            continue;
                        }
                        nums.push(as_i32(elem)?);
                    }
                    dps.push(DateParts(nums));
                }
                dps
            }
            Some(other) => return Err(format!("date-parts must be array, got {other}")),
        };
        let circa = obj
            .get("circa")
            .and_then(|x| as_bool(x).ok())
            .unwrap_or(false);
        let season = obj.get("season").and_then(|x| as_i32(x).ok());
        let literal = match obj.get("literal") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Null) | None => None,
            Some(other) => return Err(format!("date literal not string: {other}")),
        };
        Ok(Date {
            parts,
            circa,
            season,
            literal,
        })
    }
}

pub fn raw_date(t: &str) -> Date {
    raw_date_edtf(t)
        .or_else(|| raw_date_old(t))
        .unwrap_or_else(|| Date {
            parts: Vec::new(),
            circa: false,
            season: None,
            literal: Some(t.to_string()),
        })
}

pub fn raw_date_edtf(t: &str) -> Option<Date> {
    let parts: Vec<&str> = t.split('/').collect();
    let handled = match parts.as_slice() {
        [x] if x.contains('u') => {
            let lo = x.replace('u', "0");
            let hi = x.replace('u', "9");
            format!("{lo}/{hi}")
        }
        [x, "open"] | [x, "unknown"] => format!("{x}/"),
        _ => t.to_string(),
    };
    raw_date_iso(&handled)
}

fn raw_date_iso(raw: &str) -> Option<Date> {
    let ranges: Vec<&str> = raw.split('/').map(str::trim).collect();
    let circa = ranges.iter().any(|r| r.ends_with('~'));
    let is_special = |c: char| matches!(c, '~' | '?' | '%' | 'T');
    let mut dps = Vec::with_capacity(ranges.len());
    for t in ranges {
        let (has_y, t1) = match t.strip_prefix('y') {
            Some(rest) => (true, rest),
            None => (false, t),
        };
        let (is_neg, t2) = match t1.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, t1),
        };
        let t3 = match t2.find(is_special) {
            Some(idx) => &t2[..idx],
            None => t2,
        };
        let segs: Vec<&str> = t3.split('-').collect();
        let dp = match segs.as_slice() {
            [""] => DateParts(vec![0]),
            [y_s, m_s, d_s] => {
                if !(y_s.len() == 4 || (has_y && y_s.len() >= 4))
                    || m_s.len() != 2
                    || d_s.len() != 2
                {
                    return None;
                }
                let mut y = read_as_int(y_s)?;
                if is_neg {
                    y = -y - 1;
                }
                let m = read_as_int(m_s)?;
                let d = read_as_int(d_s)?;
                DateParts(vec![y, m, d])
            }
            [y_s, m_s] => {
                if !(y_s.len() == 4 || (has_y && y_s.len() >= 4)) || m_s.len() != 2 {
                    return None;
                }
                let mut y = read_as_int(y_s)?;
                if is_neg {
                    y = -y - 1;
                }
                let m = read_as_int(m_s)?;
                DateParts(vec![y, m])
            }
            [y_s] => {
                if !(y_s.len() == 4 || (has_y && y_s.len() >= 4)) {
                    return None;
                }
                let mut y = read_as_int(y_s)?;
                if is_neg {
                    y = -y - 1;
                }
                DateParts(vec![y])
            }
            _ => return None,
        };
        dps.push(dp);
    }
    Some(Date {
        parts: dps,
        circa,
        season: None,
        literal: None,
    })
}

fn raw_date_old(raw: &str) -> Option<Date> {
    const MONTHS: &[&str] = &[
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    const SEASONS: &[&str] = &["spr", "sum", "fal", "win"];

    let read_text_month = |t: &str| -> Option<i32> {
        let key: String = t.chars().take(3).collect::<String>().to_lowercase();
        if let Some(n) = MONTHS.iter().position(|&m| m == key) {
            Some((n + 1) as i32)
        } else {
            SEASONS
                .iter()
                .position(|&s| s == key)
                .map(|n| (n + 13) as i32)
        }
    };

    let mut dps = Vec::new();
    for range in raw.split('-') {
        let trimmed = range.trim();
        let segs: Vec<&str> = trimmed.split([' ', '/', ',']).collect();
        let dp = match segs.as_slice() {
            [m_s, d_s, y_s] => {
                let y = read_as_int(y_s)?;
                let m = read_as_int(m_s).or_else(|| read_text_month(m_s))?;
                let d = read_as_int(d_s)?;
                DateParts(vec![y, m, d])
            }
            [m_s, y_s] => {
                let y = read_as_int(y_s)?;
                let m = read_as_int(m_s).or_else(|| read_text_month(m_s))?;
                DateParts(vec![y, m])
            }
            [y_s] => {
                let y = read_as_int(y_s)?;
                DateParts(vec![y])
            }
            [] => DateParts(Vec::new()),
            _ => return None,
        };
        dps.push(dp);
    }
    Some(Date {
        parts: dps,
        circa: false,
        season: None,
        literal: None,
    })
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output<A> {
    Formatted(Formatting, Vec<Output<A>>),
    Linked(String, Vec<Output<A>>),
    InNote(Box<Output<A>>),
    Literal(A),
    Tagged(Tag, Box<Output<A>>),
    NullOutput,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Identifier {
    Doi(String),
    Pmcid(String),
    Pmid(String),
    Url(String),
}

pub fn identifier_to_url(ident: &Identifier) -> String {
    let tolink = |pref: &str, x: &str| -> String {
        if x.is_empty() || x.contains("://") {
            x.to_string()
        } else {
            format!("{pref}{x}")
        }
    };
    match ident {
        Identifier::Doi(t) => tolink("https://doi.org/", t),
        Identifier::Pmcid(t) => tolink("https://www.ncbi.nlm.nih.gov/pmc/articles/", t),
        Identifier::Pmid(t) => tolink("https://www.ncbi.nlm.nih.gov/pubmed/", t),
        Identifier::Url(t) => tolink("https://", t),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tag {
    Term(Term),
    CitationNumber(i32),
    CitationLabel,
    Title,
    Item(CitationItemType, ItemId),
    Name(Name),
    Names(Variable, Box<NamesFormat>, Vec<Name>),
    Date(Date),
    YearSuffix(i32),
    Locator,
    Prefix,
    Suffix,
}

pub fn output_to_text<A: CiteprocOutput>(out: &Output<A>) -> String {
    match out {
        Output::NullOutput => String::new(),
        Output::Literal(x) => x.to_text(),
        Output::Tagged(_, x) => output_to_text(x),
        Output::Formatted(_, xs) | Output::Linked(_, xs) => xs
            .iter()
            .map(output_to_text)
            .collect::<Vec<_>>()
            .join(" "),
        Output::InNote(x) => output_to_text(x),
    }
}

pub fn render_output<A: CiteprocOutput>(opts: &CiteprocOptions, locale: &Locale, out: &Output<A>) -> A {
    match out {
        Output::NullOutput => A::default(),
        Output::Literal(x) => x.clone(),
        Output::Tagged(Tag::Item(item_type, ident), x)
            if opts.link_citations && *item_type != CitationItemType::AuthorOnly =>
        {
            render_output(opts, locale, x).add_hyperlink(&format!("#ref-{}", ident.0))
        }
        Output::Tagged(Tag::Names(_, _, ns), x) if ns.iter().any(has_nonstandard_case) => {
            render_output(opts, locale, x).add_text_case(None, TextCase::PreserveCase)
        }
        Output::Tagged(_, x) => render_output(opts, locale, x),
        Output::Formatted(f, xs)
            if opts.link_bibliography
                && xs.len() == 1
                && matches!(&xs[0], Output::Linked(url, inner) if *url == format!("{}{}", f.prefix.as_deref().unwrap_or(""), inner.iter().map(output_to_text).collect::<String>())) =>
        {
            let Output::Linked(url, inner) = &xs[0] else {
                unreachable!()
            };
            render_output(
                opts,
                locale,
                &Output::Linked(
                    url.clone(),
                    vec![Output::Formatted(f.clone(), inner.clone())],
                ),
            )
        }
        Output::Formatted(formatting, xs) => {
            let empty = A::default();
            let rendered: Vec<A> = xs
                .iter()
                .map(|child| render_output(opts, locale, child))
                .filter(|r| *r != empty)
                .collect();
            let delimited = if let Some(ref d) = formatting.delimiter {
                add_delimiters(A::from_text(d), rendered)
            } else {
                rendered
            };
            let joined = A::concat_all(fix_punct(delimited));
            add_formatting(locale, formatting, joined)
        }
        Output::Linked(url, xs) => {
            let rendered: Vec<A> = xs
                .iter()
                .map(|child| render_output(opts, locale, child))
                .collect();
            let joined = A::concat_all(fix_punct(rendered));
            if opts.link_bibliography {
                joined.add_hyperlink(url)
            } else {
                joined
            }
        }
        Output::InNote(x) => render_output(opts, locale, x)
            .drop_text_while(|c| matches!(c, ',' | ';' | '.' | ':'))
            .drop_text_while(char::is_whitespace)
            .in_note(),
    }
}

fn has_nonstandard_case(name: &Name) -> bool {
    let starts_with_lower = |t: &str| -> bool {
        for c in t.chars() {
            if c.is_alphabetic() {
                return c.is_lowercase();
            }
        }
        false
    };
    name.given.as_deref().is_some_and(starts_with_lower)
        || name.family.as_deref().is_some_and(starts_with_lower)
        || name.literal.as_deref().is_some_and(starts_with_lower)
}

fn add_delimiters<A: CiteprocOutput>(delim: A, items: Vec<A>) -> Vec<A> {
    let mut out = Vec::new();
    let mut iter = items.into_iter().peekable();
    while let Some(x) = iter.next() {
        out.push(x);
        if let Some(next) = iter.peek() {
            let first = next.to_text().chars().next();
            if !matches!(first, Some(',' | ';' | '.')) {
                out.push(delim.clone());
            }
        }
    }
    out
}

fn is_final_quote(c: char) -> bool {
    matches!(
        c,
        '\u{00BB}'
            | '\u{2019}'
            | '\u{201D}'
            | '\u{203A}'
            | '\u{2E03}'
            | '\u{2E05}'
            | '\u{2E0A}'
            | '\u{2E0D}'
            | '\u{2E1D}'
            | '\u{2E21}'
    )
}

fn is_quote_like(c: char) -> bool {
    c == '"' || c == '\'' || is_final_quote(c)
}

fn is_trailing_closer(c: char) -> bool {
    c.is_whitespace() || is_quote_like(c)
}

fn terminal_char_before_quote(t: &str) -> Option<char> {
    let trimmed = t.trim_end_matches(char::is_whitespace);
    let last = trimmed.chars().next_back()?;
    if is_quote_like(last) {
        trimmed.trim_end_matches(is_trailing_closer).chars().next_back()
    } else {
        None
    }
}

pub fn fix_punct<A: CiteprocOutput>(mut items: Vec<A>) -> Vec<A> {
    let mut out = Vec::with_capacity(items.len());
    items.reverse();
    while let Some(x) = items.pop() {
        let Some(y) = items.pop() else {
            out.push(x);
            break;
        };
        let x_text = x.to_text();
        let y_text = y.to_text();
        let y_start = y_text.chars().next().unwrap_or('\u{FFFD}');
        let x_last = x_text.chars().next_back().unwrap_or('\u{FFFD}');
        let x_end = if y_start == '.' {
            terminal_char_before_quote(&x_text).unwrap_or(x_last)
        } else {
            x_last
        };

        enum Action {
            First,
            Second,
            Both,
        }
        let action = match (x_end, y_start) {
            ('!', '.')
            | ('!', ':')
            | ('?', '.')
            | ('?', ':')
            | (':', '.')
            | (';', ':')
            | (';', '.')
            | ('!', '!')
            | ('?', '?')
            | ('.', '.')
            | (':', ':')
            | (';', ';')
            | (',', ',') => Action::First,
            (':', '!') | (':', '?') | (';', '!') | (';', '?') | (' ', ' ') | (' ', ',')
            | (' ', '.') => Action::Second,
            _ => Action::Both,
        };

        match action {
            Action::First => {
                let y_trimmed = y.clone().drop_text_while(|c| c == y_start);
                if y_trimmed == y {
                    out.push(x);
                    items.push(y);
                } else {
                    items.push(y_trimmed);
                    items.push(x);
                }
            }
            Action::Second => {
                let x_trimmed = x.clone().drop_text_while_end(|c| c == x_end);
                if x_trimmed == x {
                    out.push(x);
                    items.push(y);
                } else {
                    items.push(y);
                    items.push(x_trimmed);
                }
            }
            Action::Both => {
                out.push(x);
                items.push(y);
            }
        }
    }
    out
}

pub fn grouped<A>(xs: Vec<Output<A>>) -> Output<A> {
    formatted(Formatting::default(), xs)
}

pub fn formatted<A>(formatting: Formatting, xs: Vec<Output<A>>) -> Output<A> {
    let mut filtered: Vec<Output<A>> = xs
        .into_iter()
        .filter(|x| !matches!(x, Output::NullOutput))
        .collect();
    if filtered.is_empty() {
        Output::NullOutput
    } else if filtered.len() == 1 && formatting == Formatting::default() {
        filtered.pop().unwrap()
    } else {
        Output::Formatted(formatting, filtered)
    }
}

pub fn read_as_int(t: &str) -> Option<i32> {
    let bytes = t.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let (neg, digits) = if let Some(rest) = t.strip_prefix('-') {
        (true, rest)
    } else {
        (false, t)
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val = digits.parse::<i64>().ok()?;
    let signed = if neg { -val } else { val };
    i32::try_from(signed).ok()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Abbreviations(pub BTreeMap<Variable, BTreeMap<Variable, String>>);

impl Abbreviations {
    pub fn from_json_value(v: &Value) -> Result<Self, String> {
        let obj = v.as_object().ok_or("Abbreviations must be object")?;
        let def = obj
            .get("default")
            .and_then(|x| x.as_object())
            .ok_or("Abbreviations missing 'default' object")?;
        let mut outer = BTreeMap::new();
        for (var_k, inner_v) in def {
            let inner_obj = inner_v
                .as_object()
                .ok_or("Abbreviations entry must be object")?;
            let mut inner = BTreeMap::new();
            for (k, val) in inner_obj {
                if let Some(s) = val.as_str() {
                    inner.insert(Variable::new(k.as_str()), s.to_string());
                }
            }
            outer.insert(Variable::new(var_k.as_str()), inner);
        }
        Ok(Abbreviations(outer))
    }

    pub fn lookup<A: CiteprocOutput>(&self, var: &Variable, val: &Val<A>) -> Option<Val<A>> {
        let key = if variable_type(var) == VariableType::Number {
            Variable::new("number")
        } else {
            var.clone()
        };
        let abbrvs = self.0.get(&key)?;
        let val_key = match val {
            Val::Text(t) => Variable::new(t.as_str()),
            Val::Fancy(x) => Variable::new(x.to_text()),
            Val::Num(n) => Variable::new(n.to_string()),
            _ => return None,
        };
        abbrvs.get(&val_key).map(|s| Val::Text(s.clone()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultOutput<A> {
    pub citations: Vec<A>,
    pub bibliography: Vec<(String, A)>,
    pub warnings: Vec<String>,
}

pub fn lookup_locale_term<'a>(locale: &'a Locale, term_name: &str) -> Option<&'a str> {
    locale
        .terms
        .get(term_name)
        .and_then(|xs| xs.first())
        .map(|(_, t)| t.as_str())
}

pub fn lookup_quotes(locale: &Locale) -> ((String, String), (String, String)) {
    let outer_open = lookup_locale_term(locale, "open-quote")
        .unwrap_or("\u{201C}")
        .to_string();
    let outer_close = lookup_locale_term(locale, "close-quote")
        .unwrap_or("\u{201D}")
        .to_string();
    let inner_open = lookup_locale_term(locale, "open-inner-quote")
        .unwrap_or("\u{2018}")
        .to_string();
    let inner_close = lookup_locale_term(locale, "close-inner-quote")
        .unwrap_or("\u{2019}")
        .to_string();
    ((outer_open, outer_close), (inner_open, inner_close))
}

pub fn lookup_superscript_char(c: char) -> Option<&'static str> {
    match c {
        '\u{00AA}' => Some("\u{0061}"),
        '\u{00B2}' => Some("\u{0032}"),
        '\u{00B3}' => Some("\u{0033}"),
        '\u{00B9}' => Some("\u{0031}"),
        '\u{00BA}' => Some("\u{006F}"),
        '\u{02B0}' => Some("\u{0068}"),
        '\u{02B1}' => Some("\u{0266}"),
        '\u{02B2}' => Some("\u{006A}"),
        '\u{02B3}' => Some("\u{0072}"),
        '\u{02B4}' => Some("\u{0279}"),
        '\u{02B5}' => Some("\u{027B}"),
        '\u{02B6}' => Some("\u{0281}"),
        '\u{02B7}' => Some("\u{0077}"),
        '\u{02B8}' => Some("\u{0079}"),
        '\u{02E0}' => Some("\u{0263}"),
        '\u{02E1}' => Some("\u{006C}"),
        '\u{02E2}' => Some("\u{0073}"),
        '\u{02E3}' => Some("\u{0078}"),
        '\u{02E4}' => Some("\u{0295}"),
        '\u{1D2C}' => Some("\u{0041}"),
        '\u{1D2D}' => Some("\u{00C6}"),
        '\u{1D2E}' => Some("\u{0042}"),
        '\u{1D30}' => Some("\u{0044}"),
        '\u{1D31}' => Some("\u{0045}"),
        '\u{1D32}' => Some("\u{018E}"),
        '\u{1D33}' => Some("\u{0047}"),
        '\u{1D34}' => Some("\u{0048}"),
        '\u{1D35}' => Some("\u{0049}"),
        '\u{1D36}' => Some("\u{004A}"),
        '\u{1D37}' => Some("\u{004B}"),
        '\u{1D38}' => Some("\u{004C}"),
        '\u{1D39}' => Some("\u{004D}"),
        '\u{1D3A}' => Some("\u{004E}"),
        '\u{1D3C}' => Some("\u{004F}"),
        '\u{1D3D}' => Some("\u{0222}"),
        '\u{1D3E}' => Some("\u{0050}"),
        '\u{1D3F}' => Some("\u{0052}"),
        '\u{1D40}' => Some("\u{0054}"),
        '\u{1D41}' => Some("\u{0055}"),
        '\u{1D42}' => Some("\u{0057}"),
        '\u{1D43}' => Some("\u{0061}"),
        '\u{1D44}' => Some("\u{0250}"),
        '\u{1D45}' => Some("\u{0251}"),
        '\u{1D46}' => Some("\u{1D02}"),
        '\u{1D47}' => Some("\u{0062}"),
        '\u{1D48}' => Some("\u{0064}"),
        '\u{1D49}' => Some("\u{0065}"),
        '\u{1D4A}' => Some("\u{0259}"),
        '\u{1D4B}' => Some("\u{025B}"),
        '\u{1D4C}' => Some("\u{025C}"),
        '\u{1D4D}' => Some("\u{0067}"),
        '\u{1D4F}' => Some("\u{006B}"),
        '\u{1D50}' => Some("\u{006D}"),
        '\u{1D51}' => Some("\u{014B}"),
        '\u{1D52}' => Some("\u{006F}"),
        '\u{1D53}' => Some("\u{0254}"),
        '\u{1D54}' => Some("\u{1D16}"),
        '\u{1D55}' => Some("\u{1D17}"),
        '\u{1D56}' => Some("\u{0070}"),
        '\u{1D57}' => Some("\u{0074}"),
        '\u{1D58}' => Some("\u{0075}"),
        '\u{1D59}' => Some("\u{1D1D}"),
        '\u{1D5A}' => Some("\u{026F}"),
        '\u{1D5B}' => Some("\u{0076}"),
        '\u{1D5C}' => Some("\u{1D25}"),
        '\u{1D5D}' => Some("\u{03B2}"),
        '\u{1D5E}' => Some("\u{03B3}"),
        '\u{1D5F}' => Some("\u{03B4}"),
        '\u{1D60}' => Some("\u{03C6}"),
        '\u{1D61}' => Some("\u{03C7}"),
        '\u{2070}' => Some("\u{0030}"),
        '\u{2071}' => Some("\u{0069}"),
        '\u{2074}' => Some("\u{0034}"),
        '\u{2075}' => Some("\u{0035}"),
        '\u{2076}' => Some("\u{0036}"),
        '\u{2077}' => Some("\u{0037}"),
        '\u{2078}' => Some("\u{0038}"),
        '\u{2079}' => Some("\u{0039}"),
        '\u{207A}' => Some("\u{002B}"),
        '\u{207B}' => Some("\u{2212}"),
        '\u{207C}' => Some("\u{003D}"),
        '\u{207D}' => Some("\u{0028}"),
        '\u{207E}' => Some("\u{0029}"),
        '\u{207F}' => Some("\u{006E}"),
        '\u{2120}' => Some("\u{0053}\u{004D}"),
        '\u{2122}' => Some("\u{0054}\u{004D}"),
        '\u{3192}' => Some("\u{4E00}"),
        '\u{3193}' => Some("\u{4E8C}"),
        '\u{3194}' => Some("\u{4E09}"),
        '\u{3195}' => Some("\u{56DB}"),
        '\u{3196}' => Some("\u{4E0A}"),
        '\u{3197}' => Some("\u{4E2D}"),
        '\u{3198}' => Some("\u{4E0B}"),
        '\u{3199}' => Some("\u{7532}"),
        '\u{319A}' => Some("\u{4E59}"),
        '\u{319B}' => Some("\u{4E19}"),
        '\u{319C}' => Some("\u{4E01}"),
        '\u{319D}' => Some("\u{5929}"),
        '\u{319E}' => Some("\u{5730}"),
        '\u{319F}' => Some("\u{4EBA}"),
        '\u{02C0}' => Some("\u{0294}"),
        '\u{02C1}' => Some("\u{0295}"),
        '\u{06E5}' => Some("\u{0648}"),
        '\u{06E6}' => Some("\u{064A}"),
        _ => None,
    }
}

/// Parse CSL JSON pseudo-HTML markup into any `CiteprocOutput`.
pub fn parse_csl_json<A: CiteprocOutput>(locale: &Locale, t: &str) -> A {
    let ((outer_open, outer_close), (inner_open, inner_close)) = lookup_quotes(locale);
    let quote_chars: Vec<char> = outer_open
        .chars()
        .chain(outer_close.chars())
        .chain(inner_open.chars())
        .chain(inner_close.chars())
        .collect();
    let parser = CslJsonParser {
        locale,
        outer_open,
        outer_close,
        inner_open,
        inner_close,
        quote_chars,
    };
    let mut pos = 0;
    let mut out = Vec::new();
    while pos < t.len() {
        match parser.parse_one::<A>(t, &mut pos) {
            Some(item) => out.push(item),
            None => return A::from_text(t),
        }
    }
    A::concat_all(out)
}

struct CslJsonParser<'a> {
    locale: &'a Locale,
    outer_open: String,
    outer_close: String,
    inner_open: String,
    inner_close: String,
    quote_chars: Vec<char>,
}

impl<'a> CslJsonParser<'a> {
    fn is_special_char(&self, c: char) -> bool {
        c == '<'
            || c == '>'
            || c == '\''
            || c == '"'
            || c == '\u{2019}'
            || (!c.is_ascii()
                && (self.quote_chars.contains(&c) || lookup_superscript_char(c).is_some()))
    }

    fn is_apostrophe(c: char) -> bool {
        c == '\'' || c == '\u{2019}'
    }

    fn is_space_char(c: char) -> bool {
        matches!(c, ' ' | '\t' | '\n' | '\r')
    }

    fn add_narrow_space(s: &str) -> String {
        s.replace(" ;", "\u{202F};")
            .replace(" ?", "\u{202F}?")
            .replace(" !", "\u{202F}!")
            .replace(" \u{00BB}", "\u{202F}\u{00BB}")
            .replace("\u{00AB} ", "\u{00AB}\u{202F}")
    }

    fn parse_one<A: CiteprocOutput>(&self, s: &str, pos: &mut usize) -> Option<A> {
        let start = *pos;
        if start >= s.len() {
            return None;
        }
        if let Some(x) = self.p_csl_text::<A>(s, pos) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_csl_quoted::<A>(s, pos) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_tag_simple::<A>(s, pos, "<i>", "</i>", |a| {
            a.add_font_style(FontStyle::Italic)
        }) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_tag_simple::<A>(s, pos, "<b>", "</b>", |a| {
            a.add_font_weight(FontWeight::Bold)
        }) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_tag_simple::<A>(s, pos, "<u>", "</u>", |a| {
            a.add_text_decoration(TextDecoration::Underline)
        }) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_csl_no_decoration::<A>(s, pos) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_csl_small_caps::<A>(s, pos) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_tag_simple::<A>(s, pos, "<sup>", "</sup>", |a| {
            a.add_vertical_align(VerticalAlign::Sup)
        }) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_tag_simple::<A>(s, pos, "<sub>", "</sub>", |a| {
            a.add_vertical_align(VerticalAlign::Sub)
        }) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_csl_baseline::<A>(s, pos) {
            return Some(x);
        }
        *pos = start;
        if let Some(x) = self.p_csl_no_case::<A>(s, pos) {
            return Some(x);
        }
        *pos = start;
        self.p_csl_symbol::<A>(s, pos)
    }

    fn p_csl_text<A: CiteprocOutput>(&self, s: &str, pos: &mut usize) -> Option<A> {
        let rest = &s[*pos..];
        let first = rest.chars().next()?;
        if first.is_alphanumeric() && !self.is_special_char(first) {
            let mut end = 0;
            for (idx, c) in rest.char_indices() {
                if c.is_alphanumeric() && !self.is_special_char(c) {
                    end = idx + c.len_utf8();
                } else {
                    break;
                }
            }
            let t1 = &rest[..end];
            let after1 = &rest[end..];
            if let Some(apos) = after1.chars().next()
                && Self::is_apostrophe(apos)
            {
                let after_apos = &after1[apos.len_utf8()..];
                let mut end2 = 0;
                for (idx, c) in after_apos.char_indices() {
                    if c.is_alphanumeric() {
                        end2 = idx + c.len_utf8();
                    } else {
                        break;
                    }
                }
                if end2 > 0 {
                    let t2 = &after_apos[..end2];
                    *pos += end + apos.len_utf8() + end2;
                    let combined = format!("{t1}\u{2019}{t2}");
                    return Some(A::from_text(&Self::add_narrow_space(&combined)));
                }
            }
            *pos += end;
            return Some(A::from_text(&Self::add_narrow_space(t1)));
        }
        if !first.is_alphanumeric() && !self.is_special_char(first) {
            let mut end = 0;
            for (idx, c) in rest.char_indices() {
                if !c.is_alphanumeric() && !self.is_special_char(c) {
                    end = idx + c.len_utf8();
                } else {
                    break;
                }
            }
            *pos += end;
            return Some(A::from_text(&Self::add_narrow_space(&rest[..end])));
        }
        None
    }

    fn p_open_quote<'b>(&'b self, s: &str, pos: &mut usize) -> Option<&'b str> {
        let rest = &s[*pos..];
        let (matched_len, close_str) = if rest.starts_with('"') {
            (1, "\"")
        } else if rest.starts_with('\'') {
            (1, "'")
        } else if !self.outer_open.is_empty() && rest.starts_with(&self.outer_open) {
            (self.outer_open.len(), self.outer_close.as_str())
        } else if !self.inner_open.is_empty() && rest.starts_with(&self.inner_open) {
            (self.inner_open.len(), self.inner_close.as_str())
        } else {
            return None;
        };
        let next_char = rest[matched_len..].chars().next()?;
        if Self::is_space_char(next_char) {
            return None;
        }
        *pos += matched_len;
        Some(close_str)
    }

    fn p_csl_quoted<A: CiteprocOutput>(&self, s: &str, pos: &mut usize) -> Option<A> {
        let close = self.p_open_quote(s, pos)?;
        if let Some(next_c) = s[*pos..].chars().next() {
            let mut buf = [0u8; 4];
            if next_c.encode_utf8(&mut buf) == close {
                return None;
            }
        }
        let inner = self.many_till::<A>(s, pos, close)?;
        Some(inner.add_quotes())
    }

    fn p_csl_symbol<A: CiteprocOutput>(&self, s: &str, pos: &mut usize) -> Option<A> {
        let c = s[*pos..].chars().next()?;
        if !self.is_special_char(c) {
            return None;
        }
        *pos += c.len_utf8();
        if Self::is_apostrophe(c) {
            Some(A::from_text("\u{2019}"))
        } else {
            let mut buf = [0u8; 4];
            Some(A::from_text(c.encode_utf8(&mut buf)))
        }
    }

    fn many_till<A: CiteprocOutput>(&self, s: &str, pos: &mut usize, end: &str) -> Option<A> {
        let mut items = Vec::new();
        loop {
            if s[*pos..].starts_with(end) {
                *pos += end.len();
                return Some(A::concat_all(items));
            }
            if *pos >= s.len() {
                return None;
            }
            let item = self.parse_one::<A>(s, pos)?;
            items.push(item);
        }
    }

    fn skip_spaces(s: &str, pos: &mut usize) {
        while let Some(c) = s[*pos..].chars().next() {
            if Self::is_space_char(c) {
                *pos += c.len_utf8();
            } else {
                break;
            }
        }
    }

    fn eat_str(s: &str, pos: &mut usize, lit: &str) -> bool {
        if s[*pos..].starts_with(lit) {
            *pos += lit.len();
            true
        } else {
            false
        }
    }

    fn p_tag_simple<A: CiteprocOutput>(
        &self,
        s: &str,
        pos: &mut usize,
        open: &str,
        close: &str,
        wrap: impl FnOnce(A) -> A,
    ) -> Option<A> {
        if !Self::eat_str(s, pos, open) {
            return None;
        }
        let inner = self.many_till::<A>(s, pos, close)?;
        Some(wrap(inner))
    }

    fn p_csl_no_decoration<A: CiteprocOutput>(&self, s: &str, pos: &mut usize) -> Option<A> {
        if !Self::eat_str(s, pos, "<span") {
            return None;
        }
        Self::skip_spaces(s, pos);
        if !Self::eat_str(s, pos, "class=\"nodecor\"") {
            return None;
        }
        Self::skip_spaces(s, pos);
        if !Self::eat_str(s, pos, ">") {
            return None;
        }
        let inner = self.many_till::<A>(s, pos, "</span>")?;
        Some(inner.add_text_decoration(TextDecoration::None))
    }

    fn p_csl_baseline<A: CiteprocOutput>(&self, s: &str, pos: &mut usize) -> Option<A> {
        if !Self::eat_str(s, pos, "<span") {
            return None;
        }
        Self::skip_spaces(s, pos);
        if !Self::eat_str(s, pos, "style=\"baseline\">") {
            return None;
        }
        let inner = self.many_till::<A>(s, pos, "</span>")?;
        Some(inner.add_vertical_align(VerticalAlign::Baseline))
    }

    fn p_csl_small_caps<A: CiteprocOutput>(&self, s: &str, pos: &mut usize) -> Option<A> {
        let start = *pos;
        if Self::eat_str(s, pos, "<span") {
            Self::skip_spaces(s, pos);
            if Self::eat_str(s, pos, "style=\"font-variant:") {
                Self::skip_spaces(s, pos);
                if Self::eat_str(s, pos, "small-caps;") {
                    Self::skip_spaces(s, pos);
                    if Self::eat_str(s, pos, "\"") {
                        Self::skip_spaces(s, pos);
                        if Self::eat_str(s, pos, ">")
                            && let Some(inner) = self.many_till::<A>(s, pos, "</span>")
                        {
                            return Some(inner.add_font_variant(FontVariant::SmallCaps));
                        }
                    }
                }
            }
        }
        *pos = start;
        self.p_tag_simple::<A>(s, pos, "<sc>", "</sc>", |a| {
            a.add_font_variant(FontVariant::SmallCaps)
        })
    }

    fn p_csl_no_case<A: CiteprocOutput>(&self, s: &str, pos: &mut usize) -> Option<A> {
        if !Self::eat_str(s, pos, "<span") {
            return None;
        }
        Self::skip_spaces(s, pos);
        if !Self::eat_str(s, pos, "class=\"nocase\"") {
            return None;
        }
        Self::skip_spaces(s, pos);
        if !Self::eat_str(s, pos, ">") {
            return None;
        }
        let inner = self.many_till::<A>(s, pos, "</span>")?;
        Some(inner.add_text_case(self.locale.language.as_ref(), TextCase::PreserveCase))
    }
}

/// Helper for `isPunctuation` matching Unicode general category P* (Pc, Pd, Ps, Pe, Pi, Pf, Po).
pub fn is_unicode_punctuation(c: char) -> bool {
    if c.is_ascii() {
        return matches!(
            c,
            '!' | '"'
                | '#'
                | '%'
                | '&'
                | '\''
                | '('
                | ')'
                | '*'
                | ','
                | '-'
                | '.'
                | '/'
                | ':'
                | ';'
                | '?'
                | '@'
                | '['
                | '\\'
                | ']'
                | '_'
                | '{'
                | '}'
        );
    }
    matches!(
        c as u32,
        0x00A1
            | 0x00A7
            | 0x00AB
            | 0x00B6..=0x00B7
            | 0x00BB
            | 0x00BF
            | 0x037E
            | 0x0387
            | 0x055A..=0x055F
            | 0x0589..=0x058A
            | 0x05BE
            | 0x05C0
            | 0x05C3
            | 0x05C6
            | 0x05F3..=0x05F4
            | 0x0609..=0x060A
            | 0x060C..=0x060D
            | 0x061B
            | 0x061E..=0x061F
            | 0x066A..=0x066D
            | 0x06D4
            | 0x2010..=0x2027
            | 0x2030..=0x2043
            | 0x2045..=0x2051
            | 0x2053..=0x205E
            | 0x207D..=0x207E
            | 0x208D..=0x208E
            | 0x2308..=0x230B
            | 0x2329..=0x232A
            | 0x2E00..=0x2E52
            | 0x3001..=0x3003
            | 0x3008..=0x3011
            | 0x3014..=0x301F
            | 0x3030
            | 0x303D
            | 0x30A0
            | 0x30FB
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE52
            | 0xFE54..=0xFE61
            | 0xFE63
            | 0xFE68
            | 0xFE6A..=0xFE6B
            | 0xFF01..=0xFF03
            | 0xFF05..=0xFF0A
            | 0xFF0C..=0xFF0F
            | 0xFF1A..=0xFF1B
            | 0xFF1F..=0xFF20
            | 0xFF3B..=0xFF3D
            | 0xFF3F
            | 0xFF5B
            | 0xFF5D
            | 0xFF5F..=0xFF65
    )
}


