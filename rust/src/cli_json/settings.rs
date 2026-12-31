//! `octavo config [--doc NAME] --json`, and `KNOBS`: the settings the sidebar offers.

use super::*;

pub(crate) struct Knob {
    pub(crate) key: &'static str,
    pub(super) section: &'static str,
    pub(crate) kind: &'static str,
    pub(super) label: &'static str,
    pub(crate) choices: &'static [Option<&'static str>],
    pub(crate) docs: &'static [&'static str],
    pub(crate) project: bool,
}

pub(super) const SLIDE_DOCS: &[&str] = &["slides", "handout"];
pub(super) const SLIDE_AND_PAPER: &[&str] = &["slides", "handout", "paper"];
pub(super) const SLIDE_AND_POSTER: &[&str] = &["slides", "handout", "poster"];
pub(super) const ALL_DOCS: &[&str] = &["paper", "slides", "handout", "poster"];

pub(super) const CSL_CHOICES: &[Option<&str>] = &[
    Some("chicago-author-date"),
    Some("apa"),
    Some("american-political-science-association"),
    Some("american-sociological-association"),
    Some("modern-language-association"),
    Some("chicago-note-bibliography"),
    Some("american-medical-association"),
    Some("ieee"),
    Some("vancouver"),
    Some("nature"),
];

pub(crate) const KNOBS: &[Knob] = &[
    Knob {
        key: "lang",
        section: "document",
        kind: "choice",
        label: "Language of the documents",
        choices: &[Some("ja"), Some("en")],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "reference_section_title",
        section: "citations",
        kind: "text",
        label: "Heading of the reference list",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "csl",
        section: "citations",
        kind: "suggest",
        label: "Citation style (CSL)",
        choices: CSL_CHOICES,
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "zotero_collection",
        section: "literature",
        kind: "collections",
        label: "Main Zotero collection (the .bib)",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "zotero_linked",
        section: "literature",
        kind: "collections",
        label: "Linked Zotero collections (surveys)",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "zotero_write",
        section: "literature",
        kind: "bool",
        label: "Let octavo bib tidy change the Zotero collection",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "ai_url",
        section: "ai",
        kind: "text",
        label: "AI address (OpenAI-compatible, e.g. http://localhost:11434/v1)",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "ai_model",
        section: "ai",
        kind: "text",
        label: "AI model",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "writing",
        section: "writing",
        kind: "packs",
        label: "Writing rule packs (general first)",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "writing_off",
        section: "writing",
        kind: "list",
        label: "Writing rules turned off",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "outputs",
        section: "document",
        kind: "multi",
        label: "What to make",
        choices: &[], // filled from config::output_names()
        docs: ALL_DOCS,
        project: false,
    },
    Knob {
        key: "sessions",
        section: "document",
        kind: "bool",
        label: "Made of sessions (one deck each)",
        choices: &[],
        docs: ALL_DOCS,
        project: false,
    },
    Knob {
        key: "slides_select",
        section: "slides",
        kind: "choice",
        label: "What goes on the slides",
        choices: &[Some("all"), Some("marked")],
        docs: SLIDE_AND_PAPER,
        project: false,
    },
    Knob {
        key: "appendix_separate",
        section: "document",
        kind: "bool",
        label: "Appendix as a separate PDF",
        choices: &[],
        docs: &["paper", "handout"],
        project: true,
    },
    Knob {
        key: "appendix_after_references",
        section: "document",
        kind: "bool",
        label: "Appendix after the reference list",
        choices: &[],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "crossref_numbering",
        section: "document",
        kind: "choice",
        label: "Numbers of figures and tables",
        choices: &[None, Some("document"), Some("section")],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "slides_bibliography",
        section: "slides",
        kind: "choice",
        label: "References of the slides",
        choices: &[None, Some("slide"), Some("sheet"), Some("both"), Some("off")],
        docs: SLIDE_AND_PAPER,
        project: true,
    },
    Knob {
        key: "slides_aspect",
        section: "slides",
        kind: "choice",
        label: "Aspect ratio",
        choices: &[Some("16-9"), Some("4-3")],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slides_accent",
        section: "slides",
        kind: "color",
        label: "Accent colour",
        choices: &[],
        docs: SLIDE_AND_POSTER,
        project: true,
    },
    Knob {
        key: "slides_running_header",
        section: "slides",
        kind: "bool",
        label: "Section name in the top-left corner",
        choices: &[],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slides_section_slides",
        section: "slides",
        kind: "bool",
        label: "Divider slide for each section",
        choices: &[],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slides_numbering",
        section: "slides",
        kind: "choice",
        label: "Heading numbers",
        choices: &[None, Some("1."), Some("1.1")],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slide_level",
        section: "slides",
        kind: "int",
        label: "Heading level of one slide (# count; empty = from the manuscript)",
        choices: &[],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slide_deeper_headings",
        section: "slides",
        kind: "choice",
        label: "Headings deeper than a slide (subheading = inside it, slide = one each)",
        choices: &[Some("subheading"), Some("slide")],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "citations_by_language",
        section: "citations",
        kind: "bool",
        label: "Japanese and English works in their own forms",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "japanese_citation_form",
        section: "citations",
        kind: "choice",
        label: "Form of Japanese works",
        choices: &[], // the forms (jaforms.rs)
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "date_format",
        section: "document",
        kind: "suggest",
        label: "Date format",
        choices: &[
            Some("%Y年%-m月%-d日"),
            Some("%Y-%m-%d"),
            Some("%B %-d, %Y"),
            Some("%-d %B %Y"),
        ],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "first_section",
        section: "handout",
        kind: "int",
        label: "Number of the first section",
        choices: &[],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "toc",
        section: "handout",
        kind: "bool",
        label: "Table of contents",
        choices: &[],
        docs: &["handout"],
        project: false,
    },
    Knob {
        key: "pagebreak",
        section: "handout",
        kind: "choice",
        label: "New page at",
        choices: &[Some("session"), Some("section"), None],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "font",
        section: "handout",
        kind: "text",
        label: "Body font",
        choices: &[],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "fontsize",
        section: "handout",
        kind: "choice",
        label: "Font size",
        choices: &[Some("10pt"), Some("10.5pt"), Some("11pt"), Some("12pt")],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "poster_size",
        section: "poster",
        kind: "suggest",
        label: "Paper size",
        choices: &[Some("a0"), Some("a1"), Some("a2"), Some("b0"), Some("b1")],
        docs: &["poster"],
        project: true,
    },
    Knob {
        key: "poster_select",
        section: "poster",
        kind: "choice",
        label: "What goes on the poster",
        choices: &[Some("all"), Some("marked")],
        docs: &["poster", "paper", "handout"],
        project: false,
    },
    Knob {
        key: "poster_orientation",
        section: "poster",
        kind: "choice",
        label: "Orientation",
        choices: &[Some("portrait"), Some("landscape")],
        docs: &["poster"],
        project: true,
    },
    Knob {
        key: "poster_grid",
        section: "poster",
        kind: "suggest",
        label: "Grid (columns x rows)",
        choices: &[Some("2x3"), Some("3x2"), Some("3x3"), Some("2x4")],
        docs: &["poster"],
        project: true,
    },
    Knob {
        key: "word_limit",
        section: "limits",
        kind: "int",
        label: "Word limit (text)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
    Knob {
        key: "char_limit",
        section: "limits",
        kind: "int",
        label: "Character limit (text)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
    Knob {
        key: "abstract_word_limit",
        section: "limits",
        kind: "int",
        label: "Word limit (abstract)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
    Knob {
        key: "abstract_char_limit",
        section: "limits",
        kind: "int",
        label: "Character limit (abstract)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
];

pub(super) fn section_label(section: &str) -> &'static str {
    match section {
        "document" => "Documents",
        "citations" => "Citations",
        "handout" => "PDF (built-in layout)",
        "slides" => "Slides",
        "poster" => "Poster",
        "limits" => "Submission limits",
        "writing" => "Writing",
        "ai" => "AI",
        "literature" => "Zotero",
        _ => "",
    }
}

pub(super) fn choices_and_samples(k: &Knob, cfg: &Config) -> (Vec<Value>, Vec<Value>) {
    if k.key == "japanese_citation_form" {
        // (the settings were read, so the forms are sound)
        let extra = cfg.values.get("japanese_citation_forms").unwrap_or(&Value::Null);
        let forms = jaforms::forms(&cfg.root, extra).unwrap_or_default();
        let choices = forms.keys().cloned().map(Value::String).collect();
        let samples = forms.values().map(|f| Value::String(jaforms::sample(f))).collect();
        return (choices, samples);
    }
    if k.key == "outputs" {
        let choices = config::output_names()
            .into_iter()
            .map(|s| Value::String(s.to_string()))
            .collect();
        return (choices, Vec::new());
    }
    let choices = k
        .choices
        .iter()
        .map(|c| c.map_or(Value::Null, |s| Value::String(s.to_string())))
        .collect();
    (choices, Vec::new())
}

pub(crate) fn confedit_show(cfg: &Config, doc: Option<&Document>, lang: &str) -> Result<Vec<Value>, &'static str> {
    let mut rows = Vec::new();
    if let Some(doc) = doc {
        let view = cfg
            .for_document(doc)
            .map_err(|_| "config::for_document refused")?;
        for k in KNOBS {
            if !k.docs.contains(&doc.profile.as_str()) {
                continue;
            }
            let (mut value, mut default) = match k.key {
                "outputs" => (
                    Value::Array(doc.outputs().into_iter().map(Value::String).collect()),
                    Value::Array(
                        doc.config_outputs()
                            .into_iter()
                            .map(Value::String)
                            .collect(),
                    ),
                ),
                "sessions" => (Value::Bool(doc.sessions), Value::Bool(false)),
                _ => (
                    view.values.get(k.key).cloned().unwrap_or(Value::Null),
                    cfg.values.get(k.key).cloned().unwrap_or(Value::Null),
                ),
            };
            if k.key == "toc" {
                if value.is_null() {
                    value = Value::Bool(doc.sessions);
                }
                if default.is_null() {
                    default = Value::Bool(doc.sessions);
                }
            }
            let (choices, samples) = choices_and_samples(k, cfg);
            let explicit = view.doc_explicit.contains(k.key)
                || (k.key == "outputs" && view.doc_explicit.contains("targets"));

            let mut row = Map::new();
            row.insert("key".into(), Value::String(k.key.into()));
            row.insert("section".into(), Value::String(k.section.into()));
            row.insert(
                "section_label".into(),
                Value::String(tr(section_label(k.section), lang).into()),
            );
            row.insert("label".into(), Value::String(tr(k.label, lang).into()));
            row.insert("kind".into(), Value::String(k.kind.into()));
            row.insert("choices".into(), Value::Array(choices));
            row.insert("samples".into(), Value::Array(samples));
            row.insert("value".into(), value);
            row.insert("default".into(), default);
            row.insert("explicit".into(), Value::Bool(explicit));
            rows.push(Value::Object(row));
        }
        return Ok(rows);
    }

    for k in KNOBS {
        if !k.project {
            continue;
        }
        let (choices, samples) = choices_and_samples(k, cfg);
        let value = cfg
            .values
            .get(k.key)
            .cloned()
            .ok_or("missing project config key")?;
        let default = config::default_value(k.key).cloned().unwrap_or(Value::Null);
        let explicit = cfg.explicit.contains(k.key);

        let mut row = Map::new();
        row.insert("key".into(), Value::String(k.key.into()));
        row.insert("section".into(), Value::String(k.section.into()));
        row.insert(
            "section_label".into(),
            Value::String(tr(section_label(k.section), lang).into()),
        );
        row.insert("label".into(), Value::String(tr(k.label, lang).into()));
        row.insert("kind".into(), Value::String(k.kind.into()));
        row.insert("choices".into(), Value::Array(choices));
        row.insert("samples".into(), Value::Array(samples));
        row.insert("value".into(), value);
        row.insert("default".into(), default);
        row.insert("explicit".into(), Value::Bool(explicit));
        rows.push(Value::Object(row));
    }
    Ok(rows)
}

pub(super) fn run_config(
    config_arg: Option<&Path>,
    doc_name: Option<&str>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let doc = match doc_name {
        Some(name) => Some(cfg.document(name).map_err(|_| "config::document refused")?),
        None => None,
    };
    let path = match &doc {
        Some(d) => d.src.clone(),
        None => cfg.source.clone().ok_or("missing config source")?,
    };
    let rows = confedit_show(&cfg, doc.as_ref(), lang)?;

    let mut top = Map::new();
    top.insert("config".into(), Value::String(path_str(&path)));
    top.insert(
        "document".into(),
        doc.map_or(Value::Null, |d| Value::String(d.name)),
    );
    top.insert("settings".into(), Value::Array(rows));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}
