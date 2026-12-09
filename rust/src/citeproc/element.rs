// Ported from citeproc 0.13.0.1 (Citeproc.Element),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::types::*;
use super::unicode::parse_lang;
use roxmltree::Node;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attributes(pub BTreeMap<String, String>);

impl Attributes {
    pub fn lookup(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// Left-biased merge (first attribute wins, matching Haskell `Data.Map.union`).
    pub fn merge_from(&mut self, other: Attributes) {
        for (k, v) in other.0 {
            self.0.entry(k).or_insert(v);
        }
    }
}

pub fn get_children<'a, 'input>(name: &str, el: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    el.children()
        .filter(|n| n.is_element() && n.tag_name().name() == name)
        .collect()
}

pub fn all_children<'a, 'input>(el: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    el.children().filter(|n| n.is_element()).collect()
}

pub fn get_attributes(el: Node<'_, '_>) -> Attributes {
    let mut map = BTreeMap::new();
    for attr in el.attributes() {
        map.insert(attr.name().to_string(), attr.value().to_string());
    }
    Attributes(map)
}

pub fn get_text_content(el: Node<'_, '_>) -> String {
    let mut out = String::new();
    for child in el.children() {
        if child.is_text()
            && let Some(t) = child.text()
        {
            out.push_str(t);
        }
    }
    out
}

pub fn get_formatting(attr: &Attributes) -> Formatting {
    Formatting {
        lang: None,
        font_style: match attr.lookup("font-style") {
            Some("italic") => Some(FontStyle::Italic),
            Some("oblique") => Some(FontStyle::Oblique),
            Some("normal") => Some(FontStyle::Normal),
            _ => None,
        },
        font_variant: match attr.lookup("font-variant") {
            Some("small-caps") => Some(FontVariant::SmallCaps),
            Some("normal") => Some(FontVariant::Normal),
            _ => None,
        },
        font_weight: match attr.lookup("font-weight") {
            Some("bold") => Some(FontWeight::Bold),
            Some("light") => Some(FontWeight::Light),
            Some("normal") => Some(FontWeight::Normal),
            _ => None,
        },
        text_decoration: match attr.lookup("text-decoration") {
            Some("underline") => Some(TextDecoration::Underline),
            Some("none") => Some(TextDecoration::None),
            _ => None,
        },
        vertical_align: match attr.lookup("vertical-align") {
            Some("sup") => Some(VerticalAlign::Sup),
            Some("sub") => Some(VerticalAlign::Sub),
            Some("baseline") => Some(VerticalAlign::Baseline),
            _ => None,
        },
        prefix: attr.lookup("prefix").map(str::to_string),
        suffix: attr.lookup("suffix").map(str::to_string),
        display: match attr.lookup("display") {
            Some("block") => Some(DisplayStyle::Block),
            Some("left-margin") => Some(DisplayStyle::LeftMargin),
            Some("right-inline") => Some(DisplayStyle::RightInline),
            Some("indent") => Some(DisplayStyle::Indent),
            _ => None,
        },
        text_case: match attr.lookup("text-case") {
            Some("lowercase") => Some(TextCase::Lowercase),
            Some("uppercase") => Some(TextCase::Uppercase),
            Some("capitalize-first") => Some(TextCase::CapitalizeFirst),
            Some("capitalize-all") => Some(TextCase::CapitalizeAll),
            Some("sentence") => Some(TextCase::SentenceCase),
            Some("title") => Some(TextCase::TitleCase),
            _ => None,
        },
        delimiter: attr.lookup("delimiter").map(str::to_string),
        strip_periods: attr.lookup("strip-periods") == Some("true"),
        quotes: attr.lookup("quotes") == Some("true"),
        affixes_inside: false,
    }
}

pub fn p_locale(node: Node<'_, '_>) -> Result<Locale, CiteprocError> {
    let attr = get_attributes(node);
    let language = match attr.lookup("lang") {
        None => None,
        Some(l) => Some(parse_lang(l).map_err(CiteprocError::ParseError)?),
    };
    let mut style_opts = Attributes::default();
    for so in get_children("style-options", node) {
        style_opts.merge_from(get_attributes(so));
    }

    let mut date_elts = BTreeMap::new();
    // Haskell uses `foldr addDateElt mempty` so earlier <date> overrides later on same DateType.
    for dnode in get_children("date", node) {
        let elt = p_date(dnode)?;
        if let ElementType::Date(_, date_type, _, _) = elt.element_type {
            date_elts.entry(date_type).or_insert(elt);
        }
    }

    let mut terms: BTreeMap<String, Vec<(Term, String)>> = BTreeMap::new();
    for terms_node in get_children("terms", node) {
        for term_node in get_children("term", terms_node) {
            parse_term(&mut terms, term_node)?;
        }
    }

    Ok(Locale {
        language,
        punctuation_in_quote: style_opts
            .lookup("punctuation-in-quote")
            .map(|v| v == "true"),
        limit_day_ordinals_to_day_1: style_opts
            .lookup("limit-day-ordinals-to-day-1")
            .map(|v| v == "true"),
        date: date_elts,
        terms,
    })
}

fn parse_term(
    map: &mut BTreeMap<String, Vec<(Term, String)>>,
    node: Node<'_, '_>,
) -> Result<(), CiteprocError> {
    let attr = get_attributes(node);
    let name = attr
        .lookup("name")
        .ok_or_else(|| CiteprocError::ParseError("Text node has no name attribute".into()))?
        .to_string();
    let single: String = get_children("single", node)
        .into_iter()
        .map(get_text_content)
        .collect();
    let multiple: String = get_children("multiple", node)
        .into_iter()
        .map(get_text_content)
        .collect();
    let txt = get_text_content(node);
    let form = match attr.lookup("form") {
        Some("short") => TermForm::Short,
        Some("verb") => TermForm::Verb,
        Some("verb-short") => TermForm::VerbShort,
        Some("symbol") => TermForm::Symbol,
        _ => TermForm::Long,
    };
    let gender = match attr.lookup("gender") {
        Some("masculine") => Some(TermGender::Masculine),
        Some("feminine") => Some(TermGender::Feminine),
        _ => None,
    };
    let gender_form = match attr.lookup("gender-form") {
        Some("masculine") => Some(TermGender::Masculine),
        Some("feminine") => Some(TermGender::Feminine),
        _ => None,
    };
    let term_match = match attr.lookup("match") {
        Some("last-digit") => Some(TermMatch::LastDigit),
        Some("last-two-digits") => Some(TermMatch::LastTwoDigits),
        Some("whole-number") => Some(TermMatch::WholeNumber),
        _ => None,
    };
    let term = Term {
        name: name.clone(),
        form,
        number: None,
        gender,
        gender_form,
        term_match,
    };
    let entry = map.entry(name).or_default();
    if single.is_empty() {
        entry.insert(0, (term, txt));
    } else {
        let mut term_plural = term.clone();
        term_plural.number = Some(TermNumber::Plural);
        let mut term_single = term;
        term_single.number = Some(TermNumber::Singular);
        entry.insert(0, (term_plural, multiple));
        entry.insert(0, (term_single, single));
    }
    Ok(())
}

pub fn p_date(node: Node<'_, '_>) -> Result<Element, CiteprocError> {
    let attr = get_attributes(node);
    let formatting = get_formatting(&attr);
    let form = attr.lookup("form");
    let var = to_variable(attr.lookup("variable").unwrap_or(""));
    let show_date_parts = match attr.lookup("date-parts") {
        Some("year-month-day") => Some(ShowDateParts::YearMonthDay),
        Some("year-month") => Some(ShowDateParts::YearMonth),
        Some("year") => Some(ShowDateParts::Year),
        _ => None,
    };
    let mut dps = Vec::new();
    for dp_node in get_children("date-part", node) {
        dps.push(parse_date_part_element(dp_node)?);
    }
    let date_type = match form {
        Some("numeric") => DateType::LocalizedNumeric,
        Some("text") => DateType::LocalizedText,
        _ => DateType::NonLocalized,
    };
    Ok(Element {
        element_type: ElementType::Date(var, date_type, show_date_parts, dps),
        formatting,
    })
}

fn parse_date_part_element(node: Node<'_, '_>) -> Result<DP, CiteprocError> {
    let attr = get_attributes(node);
    let formatting = get_formatting(&attr);
    let name = match attr.lookup("name") {
        Some("day") => DPName::Day,
        Some("month") => DPName::Month,
        _ => DPName::Year,
    };
    let form = match attr.lookup("form") {
        Some("numeric") => DPForm::Numeric,
        Some("numeric-leading-zeros") => DPForm::NumericLeadingZeros,
        Some("ordinal") => DPForm::Ordinal,
        Some("long") => DPForm::Long,
        Some("short") => DPForm::Short,
        _ if name == DPName::Day => DPForm::Numeric,
        _ => DPForm::Long,
    };
    let range_delimiter = attr
        .lookup("range-delimiter")
        .unwrap_or("\u{2013}")
        .to_string();
    Ok(DP {
        name,
        form,
        range_delimiter,
        formatting,
    })
}
