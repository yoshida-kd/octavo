// Ported from citeproc 0.13.0.1 (Citeproc.Style),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::element::*;
use super::locale::{get_locale, get_primary_dialect};
use super::types::*;
use super::unicode::{Lang, parse_lang};
use roxmltree::Node;
use std::collections::BTreeMap;

/// Merge the locale specified by `lang`, if any, with the default locale of the style
/// and locale definitions in the style.
pub fn merge_locales(mblang: Option<&Lang>, style: &Style) -> Locale {
    let en_us = Lang {
        language: "en".into(),
        region: Some("US".into()),
        ..Default::default()
    };
    let lang = mblang
        .cloned()
        .or_else(|| style.options.default_locale.clone())
        .unwrap_or_else(|| en_us.clone());
    let def_locale = get_locale(&lang)
        .or_else(|_| get_locale(&en_us))
        .unwrap_or_default();
    let prim_lang = get_primary_dialect(&lang);

    let mut style_locales: Vec<&Locale> = Vec::new();
    // exact match to lang gets precedence
    for l in &style.locales {
        if l.language.as_ref() == Some(&lang) {
            style_locales.push(l);
        }
    }
    // then match to primary dialect, if different
    if prim_lang.as_ref() != Some(&lang) {
        for l in &style.locales {
            if l.language.is_some() && l.language == prim_lang {
                style_locales.push(l);
            }
        }
    }
    // then match to the two letter language (no region)
    for l in &style.locales {
        if let Some(ref ll) = l.language
            && ll.region.is_none()
            && ll.language == lang.language
        {
            style_locales.push(l);
        }
    }
    // then locale with no lang
    for l in &style.locales {
        if l.language.is_none() {
            style_locales.push(l);
        }
    }

    let mut combined = Locale::default();
    for l in style_locales {
        combined = combined.merge(l);
    }
    combined.merge(&def_locale)
}

/// Parse an XML stylesheet into a `Style`.
pub fn parse_style<F>(get_independent_parent: F, xml: &str) -> Result<Style, CiteprocError>
where
    F: FnOnce(&str) -> Option<String>,
{
    let opts = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml.trim_start(), opts)
        .map_err(|e| CiteprocError::XmlError(e.to_string()))?;
    let root = doc.root_element();
    let attr = get_attributes(root);
    let default_locale = attr
        .lookup("default-locale")
        .and_then(|l| parse_lang(l).ok());

    let mut parent_href: Option<String> = None;
    for info in get_children("info", root) {
        for link in get_children("link", info) {
            let lattr = get_attributes(link);
            if lattr.lookup("rel") == Some("independent-parent") {
                match lattr.lookup("href") {
                    Some(url) => {
                        parent_href = Some(url.to_string());
                        break;
                    }
                    None => {
                        return Err(CiteprocError::XmlError(
                            "No href attribute on link to parent style".into(),
                        ));
                    }
                }
            }
        }
        if parent_href.is_some() {
            break;
        }
    }

    if let Some(url) = parent_href {
        let parent_txt = get_independent_parent(&url).ok_or_else(|| {
            CiteprocError::ParseError("Could not fetch independent parent".into())
        })?;
        let parent_doc = roxmltree::Document::parse_with_options(
            parent_txt.trim_start(),
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
            .map_err(|e| CiteprocError::XmlError(e.to_string()))?;
        p_style(default_locale, parent_doc.root_element())
    } else {
        p_style(default_locale, root)
    }
}

fn p_style(default_locale: Option<Lang>, node: Node<'_, '_>) -> Result<Style, CiteprocError> {
    let attr = get_attributes(node);
    let name_format = get_inheritable_name_format(&attr);

    let mut macros = BTreeMap::new();
    for mnode in get_children("macro", node) {
        let (mname, melms) = p_macro(mnode)?;
        macros.insert(mname, melms);
    }

    let citation_nodes = get_children("citation", node);
    let (cattr, citation) = match citation_nodes.as_slice() {
        [n] => (get_attributes(*n), p_layout(*n)?),
        [] => {
            return Err(CiteprocError::ParseError(
                "No citation element present".into(),
            ));
        }
        _ => {
            return Err(CiteprocError::ParseError(
                "More than one citation element present".into(),
            ));
        }
    };

    let bib_nodes = get_children("bibliography", node);
    let (battr, bibliography) = match bib_nodes.as_slice() {
        [n] => (get_attributes(*n), Some(p_layout(*n)?)),
        [] => (Attributes::default(), None),
        _ => {
            return Err(CiteprocError::ParseError(
                "More than one bibliography element present".into(),
            ));
        }
    };

    let disambig_given_rule = match cattr.lookup("givenname-disambiguation-rule") {
        Some("all-names") => GivenNameDisambiguationRule::AllNames,
        Some("all-names-with-initials") => GivenNameDisambiguationRule::AllNamesWithInitials,
        Some("primary-name") => GivenNameDisambiguationRule::PrimaryName,
        Some("primary-name-with-initials") => GivenNameDisambiguationRule::PrimaryNameWithInitials,
        _ => GivenNameDisambiguationRule::ByCite,
    };

    let disambiguation = DisambiguationStrategy {
        add_names: cattr.lookup("disambiguate-add-names") == Some("true"),
        add_given_names: match cattr.lookup("disambiguate-add-givenname") {
            Some("true") => Some(disambig_given_rule),
            _ => None,
        },
        add_year_suffix: cattr.lookup("disambiguate-add-year-suffix") == Some("true"),
    };

    let uses_year_suffix_variable = citation
        .elements
        .iter()
        .chain(
            bibliography
                .as_ref()
                .map(|b| b.elements.as_slice())
                .unwrap_or(&[])
                .iter(),
        )
        .any(|e| has_year_suffix_variable(e, &macros, 0));

    let options = StyleOptions {
        is_note_style: matches!(attr.lookup("class"), Some("note") | None),
        default_locale,
        demote_non_dropping_particle: match attr.lookup("demote-non-dropping-particle") {
            Some("never") => DemoteNonDroppingParticle::Never,
            Some("sort-only") => DemoteNonDroppingParticle::SortOnly,
            _ => DemoteNonDroppingParticle::DisplayAndSort,
        },
        initialize_with_hyphen: attr
            .lookup("initialize-with-hyphen")
            .map(|v| v == "true")
            .unwrap_or(true),
        page_range_format: match attr.lookup("page-range-format") {
            Some("chicago" | "chicago-15") => Some(PageRangeFormat::Chicago15),
            Some("chicago-16") => Some(PageRangeFormat::Chicago16),
            Some("expanded") => Some(PageRangeFormat::Expanded),
            Some("minimal") => Some(PageRangeFormat::Minimal),
            Some("minimal-two") => Some(PageRangeFormat::MinimalTwo),
            _ => None,
        },
        page_range_delimiter: attr.lookup("page-range-delimiter").map(str::to_string),
        disambiguation,
        near_note_distance: attr.lookup("near-note-distance").and_then(read_as_int),
        cite_group_delimiter: cattr
            .lookup("cite-group-delimiter")
            .map(str::to_string)
            .or_else(|| cattr.lookup("collapse").map(|_| ", ".to_string())),
        line_spacing: battr.lookup("line-spacing").and_then(read_as_int),
        entry_spacing: battr.lookup("entry-spacing").and_then(read_as_int),
        hanging_indent: battr.lookup("hanging-indent") == Some("true"),
        second_field_align: match battr.lookup("second-field-align") {
            Some("flush") => Some(SecondFieldAlign::Flush),
            Some("margin") => Some(SecondFieldAlign::Margin),
            _ => None,
        },
        subsequent_author_substitute: battr.lookup("subsequent-author-substitute").map(|t| {
            let rule = match battr.lookup("subsequent-author-substitute-rule") {
                Some("complete-each") => SubsequentAuthorSubstituteRule::CompleteEach,
                Some("partial-each") => SubsequentAuthorSubstituteRule::PartialEach,
                Some("partial-first") => SubsequentAuthorSubstituteRule::PartialFirst,
                _ => SubsequentAuthorSubstituteRule::CompleteAll,
            };
            SubsequentAuthorSubstitute {
                substitute: t.to_string(),
                rule,
            }
        }),
        uses_year_suffix_variable,
        name_format,
    };

    let mut locales = Vec::new();
    for lnode in get_children("locale", node) {
        locales.push(p_locale(lnode)?);
    }

    let csl_version = match attr.lookup("version") {
        None => (0, 0, 0),
        Some(t) => {
            let nums: Vec<Option<i32>> = t.split('.').map(read_as_int).collect();
            match nums.as_slice() {
                [Some(x), Some(y), Some(z), ..] => (*x, *y, *z),
                [Some(x), Some(y), ..] => (*x, *y, 0),
                [Some(x), ..] => (*x, 0, 0),
                _ => (0, 0, 0),
            }
        }
    };

    Ok(Style {
        csl_version,
        options,
        citation,
        bibliography,
        locales,
        abbreviations: None,
        macros,
    })
}

fn has_year_suffix_variable(
    el: &Element,
    macros: &BTreeMap<String, Vec<Element>>,
    depth: usize,
) -> bool {
    if depth > 64 {
        return false;
    }
    match &el.element_type {
        ElementType::Text(TextType::Variable(_, v)) if v.folded() == "year-suffix" => true,
        ElementType::Text(TextType::Macro(name)) => macros
            .get(name)
            .is_some_and(|es| es.iter().any(|e| has_year_suffix_variable(e, macros, depth + 1))),
        ElementType::Group(_, es) => es
            .iter()
            .any(|e| has_year_suffix_variable(e, macros, depth + 1)),
        ElementType::Choose(conds) => conds.iter().any(|(_, _, es)| {
            es.iter()
                .any(|e| has_year_suffix_variable(e, macros, depth + 1))
        }),
        _ => false,
    }
}

fn p_element(node: Node<'_, '_>) -> Result<Element, CiteprocError> {
    match node.tag_name().name() {
        "date" => p_date(node),
        "text" => p_text(node),
        "group" => p_group(node),
        "choose" => p_choose(node),
        "number" => p_number(node),
        "label" => p_label(node),
        "names" => p_names(node),
        name => Err(CiteprocError::ParseError(format!(
            "unknown element {name:?}"
        ))),
    }
}

fn p_choose(node: Node<'_, '_>) -> Result<Element, CiteprocError> {
    let mut parts = Vec::new();
    for n in get_children("if", node) {
        parts.push(parse_if(n)?);
    }
    for n in get_children("else-if", node) {
        parts.push(parse_if(n)?);
    }
    for n in get_children("else", node) {
        parts.push(parse_if(n)?);
    }
    Ok(Element {
        element_type: ElementType::Choose(parts),
        formatting: Formatting::default(),
    })
}

fn parse_if(node: Node<'_, '_>) -> Result<(Match, Vec<Condition>, Vec<Element>), CiteprocError> {
    let attr = get_attributes(node);
    let m = match attr.lookup("match") {
        Some("any") => Match::Any,
        Some("none") => Match::None,
        _ => Match::All,
    };
    let mut conditions = Vec::new();
    if attr.lookup("disambiguate") == Some("true") {
        conditions.push(Condition::WouldDisambiguate);
    }
    if let Some(t) = attr.lookup("is-numeric") {
        for v in split_vars(t) {
            conditions.push(Condition::IsNumeric(v));
        }
    }
    if let Some(t) = attr.lookup("is-uncertain-date") {
        for v in split_vars(t) {
            conditions.push(Condition::IsUncertainDate(v));
        }
    }
    if let Some(t) = attr.lookup("locator") {
        for v in split_vars(t) {
            conditions.push(Condition::HasLocatorType(v));
        }
    }
    if let Some(t) = attr.lookup("position") {
        for v in split_vars(t) {
            match v.folded() {
                "first" => conditions.push(Condition::HasPosition(Position::FirstPosition)),
                "ibid" => conditions.push(Condition::HasPosition(Position::Ibid)),
                "ibid-with-locator" => {
                    conditions.push(Condition::HasPosition(Position::IbidWithLocator))
                }
                "subsequent" => conditions.push(Condition::HasPosition(Position::Subsequent)),
                "near-note" => conditions.push(Condition::HasPosition(Position::NearNote)),
                _ => {}
            }
        }
    }
    if let Some(t) = attr.lookup("type") {
        let types: Vec<String> = t.split_whitespace().map(str::to_string).collect();
        conditions.push(Condition::HasType(types));
    }
    if let Some(t) = attr.lookup("variable") {
        for v in split_vars(t) {
            conditions.push(Condition::HasVariable(v));
        }
    }
    let mut elts = Vec::new();
    for child in all_children(node) {
        elts.push(p_element(child)?);
    }
    Ok((m, conditions, elts))
}

fn p_number(node: Node<'_, '_>) -> Result<Element, CiteprocError> {
    let attr = get_attributes(node);
    let formatting = get_formatting(&attr);
    let var = attr.lookup("variable").ok_or_else(|| {
        CiteprocError::ParseError("number element without required variable attribute".into())
    })?;
    let numform = match attr.lookup("form") {
        Some("ordinal") => NumberForm::Ordinal,
        Some("long-ordinal") => NumberForm::LongOrdinal,
        Some("roman") => NumberForm::Roman,
        _ => NumberForm::Numeric,
    };
    Ok(Element {
        element_type: ElementType::Number(to_variable(var), numform),
        formatting,
    })
}

fn p_label(node: Node<'_, '_>) -> Result<Element, CiteprocError> {
    let attr = get_attributes(node);
    let formatting = get_formatting(&attr);
    let var = to_variable(attr.lookup("variable").unwrap_or(""));
    let form = match attr.lookup("form") {
        Some("short") => TermForm::Short,
        Some("verb") => TermForm::Verb,
        Some("verb-short") => TermForm::VerbShort,
        Some("symbol") => TermForm::Symbol,
        _ => TermForm::Long,
    };
    let pluralize = match attr.lookup("plural") {
        Some("always") => Pluralize::Always,
        Some("never") => Pluralize::Never,
        _ => Pluralize::Contextual,
    };
    Ok(Element {
        element_type: ElementType::Label(var, form, pluralize),
        formatting,
    })
}

fn p_names(node: Node<'_, '_>) -> Result<Element, CiteprocError> {
    let attr = get_attributes(node);
    let formatting = get_formatting(&attr);
    let variables = attr
        .lookup("variable")
        .map(split_vars)
        .unwrap_or_default();
    let mut nf = NamesFormat::default();
    let mut subst = Vec::new();
    for child in all_children(node) {
        match child.tag_name().name() {
            "label" => {
                let e = p_label(child)?;
                if let ElementType::Label(_, form, pluralize) = e.element_type {
                    nf.label = Some((form, pluralize, e.formatting));
                    nf.label_before_name = nf.name.is_none();
                } else {
                    return Err(CiteprocError::ParseError(
                        "pLabel returned something other than ELabel".into(),
                    ));
                }
            }
            "substitute" => {
                let mut els = Vec::new();
                for sub_child in all_children(child) {
                    els.push(p_element(sub_child)?);
                }
                subst = els;
            }
            "et-al" => {
                nf.et_al = Some(p_et_al(child));
            }
            "name" => {
                nf.name = Some(p_name(child));
            }
            name => {
                return Err(CiteprocError::ParseError(format!(
                    "element {name:?} not a valid child of names"
                )));
            }
        }
    }
    Ok(Element {
        element_type: ElementType::Names(variables, Box::new(nf), subst),
        formatting,
    })
}

fn p_et_al(node: Node<'_, '_>) -> (String, Formatting) {
    let attr = get_attributes(node);
    let formatting = get_formatting(&attr);
    let term = attr.lookup("term").unwrap_or("et-al").to_string();
    (term, formatting)
}

fn parse_delimiter_precedes(v: Option<&str>) -> Option<DelimiterPrecedes> {
    match v {
        Some("after-inverted-name") => Some(DelimiterPrecedes::AfterInvertedName),
        Some("always") => Some(DelimiterPrecedes::Always),
        Some("never") => Some(DelimiterPrecedes::Never),
        Some("contextual") => Some(DelimiterPrecedes::Contextual),
        _ => None,
    }
}

fn p_name(node: Node<'_, '_>) -> (NameFormat, Formatting) {
    let attr = get_attributes(node);
    let formatting = get_formatting(&attr);
    let name_parts: Vec<Attributes> = get_children("name-part", node)
        .into_iter()
        .map(get_attributes)
        .collect();
    let given_formatting = name_parts
        .iter()
        .find(|a| a.lookup("name") == Some("given"))
        .map(get_formatting);
    let family_formatting = name_parts
        .iter()
        .find(|a| a.lookup("name") == Some("family"))
        .map(get_formatting);

    let nf = NameFormat {
        given_formatting,
        family_formatting,
        and_style: match attr.lookup("and") {
            Some("text") => Some(TermForm::Long),
            Some("symbol") => Some(TermForm::Symbol),
            _ => None,
        },
        delimiter: attr.lookup("delimiter").map(str::to_string),
        delimiter_precedes_et_al: parse_delimiter_precedes(attr.lookup("delimiter-precedes-et-al")),
        delimiter_precedes_last: parse_delimiter_precedes(attr.lookup("delimiter-precedes-last")),
        et_al_min: attr.lookup("et-al-min").and_then(read_as_int),
        et_al_use_first: attr.lookup("et-al-use-first").and_then(read_as_int),
        et_al_subsequent_use_first: attr
            .lookup("et-al-subsequent-use-first")
            .and_then(read_as_int),
        et_al_subsequent_min: attr.lookup("et-al-subsequent-min").and_then(read_as_int),
        et_al_use_last: match attr.lookup("et-al-use-last") {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        },
        form: match attr.lookup("form") {
            Some("short") => Some(NameForm::Short),
            Some("count") => Some(NameForm::Count),
            Some("long") => Some(NameForm::Long),
            _ => None,
        },
        initialize: match attr.lookup("initialize") {
            Some("false") => Some(false),
            Some("true") => Some(true),
            _ => None,
        },
        initialize_with: attr.lookup("initialize-with").map(str::to_string),
        as_sort_order: match attr.lookup("name-as-sort-order") {
            Some("all") => Some(NameAsSortOrder::All),
            Some("first") => Some(NameAsSortOrder::First),
            _ => None,
        },
        sort_separator: attr.lookup("sort-separator").map(str::to_string),
    };
    (nf, formatting)
}

fn p_group(node: Node<'_, '_>) -> Result<Element, CiteprocError> {
    let attr = get_attributes(node);
    let formatting = get_formatting(&attr);
    let mut es = Vec::new();
    for child in all_children(node) {
        es.push(p_element(child)?);
    }
    Ok(Element {
        element_type: ElementType::Group(false, es),
        formatting,
    })
}

fn p_text(node: Node<'_, '_>) -> Result<Element, CiteprocError> {
    let attr = get_attributes(node);
    let formatting = get_formatting(&attr);
    let varform = match attr.lookup("form") {
        Some("short") => VariableForm::Short,
        _ => VariableForm::Long,
    };
    let termform = match attr.lookup("form") {
        Some("short") => TermForm::Short,
        Some("verb") => TermForm::Verb,
        Some("verb-short") => TermForm::VerbShort,
        Some("symbol") => TermForm::Symbol,
        _ => TermForm::Long,
    };
    let termnumber = match attr.lookup("plural") {
        Some("true") => Some(TermNumber::Plural),
        Some("false") => Some(TermNumber::Singular),
        _ => None,
    };
    let elt = if let Some(var) = attr.lookup("variable") {
        ElementType::Text(TextType::Variable(varform, to_variable(var)))
    } else if let Some(m) = attr.lookup("macro") {
        ElementType::Text(TextType::Macro(m.to_string()))
    } else if let Some(t) = attr.lookup("term") {
        ElementType::Text(TextType::Term(Term {
            name: t.to_string(),
            form: termform,
            number: termnumber,
            gender: None,
            gender_form: None,
            term_match: None,
        }))
    } else if let Some(val) = attr.lookup("value") {
        ElementType::Text(TextType::Value(val.to_string()))
    } else {
        return Err(CiteprocError::ParseError(
            "text element lacks needed attribute".into(),
        ));
    };
    Ok(Element {
        element_type: elt,
        formatting,
    })
}

fn p_macro(node: Node<'_, '_>) -> Result<(String, Vec<Element>), CiteprocError> {
    let attr = get_attributes(node);
    let name = attr
        .lookup("name")
        .ok_or_else(|| CiteprocError::ParseError("macro element missing name attribute".into()))?
        .to_string();
    let mut elts = Vec::new();
    for child in all_children(node) {
        elts.push(p_element(child)?);
    }
    Ok((name, elts))
}

fn get_inheritable_name_format(attr: &Attributes) -> NameFormat {
    NameFormat {
        given_formatting: None,
        family_formatting: None,
        and_style: match attr.lookup("and") {
            Some("text") => Some(TermForm::Long),
            Some("symbol") => Some(TermForm::Symbol),
            _ => None,
        },
        delimiter: attr
            .lookup("name-delimiter")
            .or_else(|| attr.lookup("names-delimiter"))
            .map(str::to_string),
        delimiter_precedes_et_al: parse_delimiter_precedes(attr.lookup("delimiter-precedes-et-al")),
        delimiter_precedes_last: parse_delimiter_precedes(attr.lookup("delimiter-precedes-last")),
        et_al_min: attr.lookup("et-al-min").and_then(read_as_int),
        et_al_use_first: attr.lookup("et-al-use-first").and_then(read_as_int),
        et_al_subsequent_use_first: attr
            .lookup("et-al-subsequent-use-first")
            .and_then(read_as_int),
        et_al_subsequent_min: attr.lookup("et-al-subsequent-min").and_then(read_as_int),
        et_al_use_last: match attr.lookup("et-al-use-last") {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        },
        form: match attr.lookup("name-form") {
            Some("short") => Some(NameForm::Short),
            Some("count") => Some(NameForm::Count),
            Some("long") => Some(NameForm::Long),
            _ => None,
        },
        initialize: match attr.lookup("initialize") {
            Some("false") => Some(false),
            Some("true") => Some(true),
            _ => None,
        },
        initialize_with: attr.lookup("initialize-with").map(str::to_string),
        as_sort_order: match attr.lookup("name-as-sort-order") {
            Some("all") => Some(NameAsSortOrder::All),
            Some("first") => Some(NameAsSortOrder::First),
            _ => None,
        },
        sort_separator: attr.lookup("sort-separator").map(str::to_string),
    }
}

fn p_layout(node: Node<'_, '_>) -> Result<Layout, CiteprocError> {
    let attr = get_attributes(node);
    let name_format = get_inheritable_name_format(&attr);
    let layouts = get_children("layout", node);
    let elname = node.tag_name().name();
    let layout = match layouts.as_slice() {
        [] => {
            return Err(CiteprocError::ParseError(format!(
                "No layout element present in {elname}"
            )));
        }
        [l] => *l,
        _ => {
            return Err(CiteprocError::ParseError(format!(
                "Multiple layout elements present in {elname}"
            )));
        }
    };
    let mut formatting = get_formatting(&get_attributes(layout));
    let mut elements = Vec::new();
    for child in all_children(layout) {
        elements.push(p_element(child)?);
    }
    let options = LayoutOptions {
        collapse: match attr.lookup("collapse") {
            Some("citation-number") => Some(Collapsing::CitationNumber),
            Some("year") => Some(Collapsing::Year),
            Some("year-suffix") => Some(Collapsing::YearSuffix),
            Some("year-suffix-ranged") => Some(Collapsing::YearSuffixRanged),
            _ => None,
        },
        year_suffix_delimiter: attr
            .lookup("year-suffix-delimiter")
            .or_else(|| attr.lookup("cite-group-delimiter"))
            .map(str::to_string)
            .or_else(|| formatting.delimiter.clone()),
        after_collapse_delimiter: attr
            .lookup("after-collapse-delimiter")
            .map(str::to_string)
            .or_else(|| formatting.delimiter.clone()),
        name_format,
    };

    let mut sort_keys = Vec::new();
    for snode in get_children("sort", node) {
        for knode in get_children("key", snode) {
            sort_keys.push(p_sort_key(knode));
        }
    }
    formatting.affixes_inside = true;
    Ok(Layout {
        options,
        formatting,
        elements,
        sort_keys,
    })
}

fn p_sort_key(node: Node<'_, '_>) -> SortKey {
    let attr = get_attributes(node);
    let direction = match attr.lookup("sort") {
        Some("descending") => SortDirection::Descending,
        _ => SortDirection::Ascending,
    };
    let mut mapped = BTreeMap::new();
    for (k, v) in &attr.0 {
        let new_k = match k.as_str() {
            "names-min" => "et-al-min",
            "names-use-first" => "et-al-use-first",
            "names-use-last" => "et-al-use-last",
            "names-subsequent-min" => "et-al-subsequent-min",
            "names-subsequent-use-first" => "et-al-subsequent-use-first",
            other => other,
        };
        mapped.insert(new_k.to_string(), v.clone());
    }
    let name_format = get_inheritable_name_format(&Attributes(mapped));
    if let Some(m) = attr.lookup("macro") {
        SortKey::Macro(direction, Box::new(name_format), m.to_string())
    } else {
        SortKey::Variable(direction, to_variable(attr.lookup("variable").unwrap_or("")))
    }
}

fn split_vars(t: &str) -> Vec<Variable> {
    t.split_whitespace().map(to_variable).collect()
}
