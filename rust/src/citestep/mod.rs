//! The build's citation run without pandoc.
//!
//! Takes the same Markdown document and arguments Octavo's build passes to pandoc for formatting
//! citations (`-t typst-citations`, `--bibliography`, `--csl`, `-M`, and the citation Lua filters)
//! and returns pandoc's exact stdout, or `Err(Refused)` for anything it does not reproduce.

mod args;
#[cfg(test)]
mod cases;
mod japanese;
mod locators;
mod meta;
mod refs;

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::bibread;
use crate::citeproc::{
    self, Citation, CitationItem, CitationItemType, CiteprocOptions, ItemId, PandocInlines,
    Reference, unicode::parse_lang,
};
use crate::markdown::{
    self, Options as MdOptions,
    ast::{Attr, Block, CiteMode, Inline},
    typst,
};

use args::FilterMode;
use locators::LocatorMap;

/// Printed by `octavo cite-format --probe` (checked by Python `octavo/mdconvert.py`).
pub const PROBE: &str = "octavo cite-format 1";

/// Why a citation run was left to pandoc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl Refused {
    pub fn new(why: &str) -> Self {
        Self(why.to_string())
    }
}

/// Internal CLI command: `octavo cite-format --probe` or
/// `octavo cite-format <cwd> -- <pandoc args...>` (document on stdin, Typst on stdout;
/// exit 3 = refused, as `md2typst` does).
pub fn command(args: &[String]) -> std::process::ExitCode {
    use std::io::{Read, Write};
    if args.len() == 1 && args[0] == "--probe" {
        println!("{PROBE}");
        return std::process::ExitCode::SUCCESS;
    }
    if args.len() < 2 || args[1] != "--" {
        eprintln!("octavo cite-format: expected `<cwd> -- <args...>`");
        return std::process::ExitCode::from(3);
    }
    let cwd = Path::new(&args[0]);
    let pandoc_args = &args[2..];
    let mut doc = String::new();
    if std::io::stdin().read_to_string(&mut doc).is_err() {
        return std::process::ExitCode::FAILURE;
    }
    match run(&doc, pandoc_args, cwd) {
        Ok(out) => {
            let _ = std::io::stdout().write_all(out.as_bytes());
            std::process::ExitCode::SUCCESS
        }
        Err(Refused(why)) => {
            eprintln!("octavo cite-format: {why}");
            std::process::ExitCode::from(3)
        }
    }
}

fn refuse<T>(why: &str) -> Result<T, Refused> {
    Err(Refused::new(why))
}

/// Run the citation step in Rust, returning pandoc's exact stdout or `Err(Refused)`.
pub fn run(doc: &str, args: &[String], cwd: &Path) -> Result<String, Refused> {
    let parsed = args::parse(args, cwd)?;

    // 1. Read Markdown document + front matter + later YAML blocks
    let md_opts = MdOptions {
        east_asian: parsed.east_asian,
        shift_headings: 0, // shifted after citeproc (so added bibliography heading is shifted too)
    };
    let parsed_doc = markdown::read_with_all_meta(doc, md_opts)
        .map_err(|e| Refused(format!("markdown: {e}")))?;
    let mut blocks = parsed_doc.blocks;

    // 2. Build metadata from front matter + later YAML blocks + `-M`
    let doc_meta = meta::build(
        parsed_doc.front_matter.as_deref(),
        &parsed_doc.later_yaml,
        &parsed.meta,
        parsed.east_asian,
    )?;

    // 3. Load and parse CSL style
    let Some(csl_path) = parsed.csl.as_ref() else {
        return refuse("csl: missing --csl");
    };
    let csl_xml = fs::read_to_string(csl_path)
        .map_err(|e| Refused(format!("csl: cannot read {}: {e}", csl_path.display())))?;
    let style = citeproc::parse_style(|_| None, &csl_xml)
        .map_err(|e| Refused(format!("csl: parse error: {e}")))?;
    if style.options.is_note_style {
        return refuse("csl: note style not handled");
    }

    // 4. Effective language for bibread + citeproc
    let use_octavo_filter = parsed.mode != FilterMode::Plain;
    let eff_lang_str: Option<&str> = match parsed.mode {
        FilterMode::Japanese => Some("en-US"),
        FilterMode::Plain | FilterMode::CiteprocLua => doc_meta.lang.as_deref(),
    };
    let mblang = match eff_lang_str {
        Some(l) => Some(
            parse_lang(l).map_err(|_| Refused(format!("lang: invalid language tag {l}")))?,
        ),
        None => None,
    };

    // 5. Collect citations in document order and build citeproc Citations
    let locale = citeproc::merge_locales(mblang.as_ref(), &style);
    let loc_map = LocatorMap::from_locale(&locale);

    let mut csl_citations: Vec<Citation<PandocInlines>> = Vec::new();
    let mut cited_ids: HashSet<String> = HashSet::new();
    collect_citations(&blocks, &loc_map, &mut csl_citations, &mut cited_ids)?;

    // 6. Determine which reference keys are needed (cited + nocite + octavo-cite-context).
    // Pandoc's `doc:walk({ Cite = ... })` walks `doc.meta` too, so explicit keys in `nocite`
    // (but not the wildcard `@*`) count as already cited and are not removed by
    // `octavo_after_citeproc`.
    let include_all = doc_meta.nocite.iter().any(|id| id == "*");
    let mut wanted_ids: HashSet<String> = cited_ids;
    for id in &doc_meta.nocite {
        if id != "*" {
            wanted_ids.insert(id.clone());
        }
    }
    let mut added_context: HashSet<String> = HashSet::new();
    if use_octavo_filter {
        for id in &doc_meta.cite_context {
            if !wanted_ids.contains(id) {
                added_context.insert(id.clone());
            }
        }
        for id in &added_context {
            wanted_ids.insert(id.clone());
        }
    }
    let only = if include_all { None } else { Some(&wanted_ids) };

    // 7. Read bibliographies with bibread (converting only needed entries and skipping fields
    //    never referenced by the CSL style or japanese.lua) and convert to citeproc References
    let mut skip_fields: Vec<&str> = Vec::new();
    if !style_uses_var(&style, "abstract") {
        skip_fields.push("abstract");
    }
    if !style_uses_var(&style, "keyword") {
        skip_fields.push("keywords");
    }
    let mut bib_texts: Vec<String> = Vec::with_capacity(parsed.bibliographies.len());
    for bib_path in &parsed.bibliographies {
        if bib_path.extension().and_then(|e| e.to_str()) != Some("bib") {
            return Err(Refused(format!(
                "bib: unsupported extension {}",
                bib_path.display()
            )));
        }
        bib_texts.push(
            fs::read_to_string(bib_path)
                .map_err(|e| Refused(format!("bib: cannot read {}: {e}", bib_path.display())))?,
        );
    }
    let mut raw_refs = Vec::new();
    let mut active_refs: Vec<Reference<PandocInlines>> = Vec::new();
    for bib_text in &bib_texts {
        let entries = bibread::read_selected(bib_text, eff_lang_str, only, &skip_fields)
            .map_err(|r| Refused(format!("bibread: {}", r.0)))?;
        for val in entries {
            active_refs.push(refs::from_bibread_json(&val)?);
            raw_refs.push(val);
        }
    }
    if use_octavo_filter
        && (doc_meta.hyphen_initials_first || !doc_meta.hyphen_initials_except.is_empty())
    {
        let changed = hide_given_hyphens(
            &mut active_refs,
            doc_meta.hyphen_initials_first,
            &doc_meta.hyphen_initials_except,
        );
        // In japanese.lua, octavo_before_citeproc calls pandoc.utils.references(doc) before
        // setting doc.meta.lang = 'en-US'. When any hyphen is replaced, it assigns
        // doc.meta.references and clears doc.meta.bibliography, so citeproc uses the references
        // parsed under the document's original lang.
        if changed
            && parsed.mode == FilterMode::Japanese
            && doc_meta.lang.as_deref() != eff_lang_str
        {
            active_refs.clear();
            for bib_text in &bib_texts {
                let entries =
                    bibread::read_selected(bib_text, doc_meta.lang.as_deref(), only, &skip_fields)
                        .map_err(|r| Refused(format!("bibread: {}", r.0)))?;
                for val in entries {
                    active_refs.push(refs::from_bibread_json(&val)?);
                }
            }
            hide_given_hyphens(
                &mut active_refs,
                doc_meta.hyphen_initials_first,
                &doc_meta.hyphen_initials_except,
            );
        }
    }

    // 8. Run citeproc
    let cp_opts = CiteprocOptions {
        link_citations: doc_meta.link_citations && !doc_meta.suppress_bibliography,
        link_bibliography: doc_meta.link_bibliography,
    };
    let result = citeproc::citeproc(
        &cp_opts,
        &style,
        mblang.as_ref(),
        &active_refs,
        &csl_citations,
    );

    // 9. Put formatted citations back into the AST
    let mut idx = 0usize;
    let formatted_cites: Vec<Vec<Inline>> = result
        .citations
        .into_iter()
        .map(|pi| clean_inlines(pi.0))
        .collect();
    replace_citations(&mut blocks, &formatted_cites, &mut idx);

    // 10. Insert bibliography (unless suppressed or empty)
    if !doc_meta.suppress_bibliography && !result.bibliography.is_empty() {
        let entries: Vec<Block> = result
            .bibliography
            .into_iter()
            .map(|(id, pi)| {
                let inls = clean_inlines(pi.0);
                Block::Div(
                    Attr {
                        id: format!("ref-{id}"),
                        classes: vec!["csl-entry".into()],
                        kv: Vec::new(),
                    },
                    entry_blocks(inls),
                )
            })
            .collect();

        if !fill_refs_div(&mut blocks, &entries) {
            if let Some(title_inls) = doc_meta.reference_section_title {
                blocks.push(Block::Header(
                    1,
                    Attr {
                        id: "bibliography".into(),
                        classes: vec!["unnumbered".into()],
                        kv: Vec::new(),
                    },
                    title_inls,
                ));
            }
            blocks.push(Block::Div(
                Attr {
                    id: "refs".into(),
                    classes: vec!["references".into(), "csl-bib-body".into()],
                    kv: Vec::new(),
                },
                entries,
            ));
        }
    }

    // 11. Apply japanese.lua post-processing if active, then octavo_after_citeproc
    if parsed.mode == FilterMode::Japanese {
        japanese::apply(&mut blocks, &raw_refs, &doc_meta.ja_parts);
    }
    if use_octavo_filter {
        after_citeproc_blocks(&mut blocks, &added_context);
    }

    // 12. Apply --shift-heading-level-by
    if parsed.shift_headings != 0 {
        blocks = shift_headings(blocks, parsed.shift_headings);
    }

    // 13. Write Typst
    typst::write(&blocks).map_err(|e| Refused(format!("typst: {e}")))
}

const NB_HYPHEN: char = '\u{2011}';
const NAME_ROLES: &[&str] = &[
    "author",
    "editor",
    "translator",
    "container-author",
    "collection-editor",
    "composer",
    "director",
    "interviewer",
    "recipient",
    "reviewed-author",
    "editorial-director",
    "illustrator",
    "original-author",
];

fn hide_given_hyphens(
    refs: &mut [Reference<PandocInlines>],
    first: bool,
    except: &HashSet<String>,
) -> bool {
    let mut changed = false;
    for r in refs {
        if first != except.contains(&r.id.0) {
            for &role in NAME_ROLES {
                if let Some(citeproc::Val::Names(names)) =
                    r.variables.get_mut(&citeproc::Variable::new(role))
                {
                    for n in names {
                        if let Some(ref mut g) = n.given
                            && g.contains('-')
                        {
                            changed = true;
                            *g = g.replace('-', "\u{2011}");
                        }
                    }
                }
            }
        }
    }
    changed
}

fn after_citeproc_blocks(blocks: &mut Vec<Block>, added: &HashSet<String>) {
    blocks.retain_mut(|b| match b {
        Block::Div(attr, bs) => {
            if attr
                .id
                .strip_prefix("ref-")
                .is_some_and(|k| added.contains(k))
            {
                return false;
            }
            after_citeproc_blocks(bs, added);
            if attr.id == "refs" || attr.id.starts_with("ref-") {
                restore_nb_hyphen_blocks(bs);
            }
            true
        }
        Block::Plain(ils) | Block::Para(ils) | Block::Header(_, _, ils) => {
            after_citeproc_inlines(ils, added);
            true
        }
        Block::LineBlock(lines) => {
            for l in lines {
                after_citeproc_inlines(l, added);
            }
            true
        }
        Block::BlockQuote(bs) => {
            after_citeproc_blocks(bs, added);
            true
        }
        Block::BulletList(items) | Block::OrderedList(_, _, _, items) => {
            for it in items {
                after_citeproc_blocks(it, added);
            }
            true
        }
        Block::DefinitionList(items) => {
            for (t, defs) in items {
                after_citeproc_inlines(t, added);
                for d in defs {
                    after_citeproc_blocks(d, added);
                }
            }
            true
        }
        Block::Table(t) => {
            after_citeproc_blocks(&mut t.caption, added);
            for row in t.head.iter_mut().chain(t.body.iter_mut()) {
                for cell in row {
                    after_citeproc_blocks(&mut cell.blocks, added);
                }
            }
            true
        }
        Block::Figure(_, cap, body) => {
            after_citeproc_blocks(cap, added);
            after_citeproc_blocks(body, added);
            true
        }
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => true,
    });
}

fn after_citeproc_inlines(ils: &mut [Inline], added: &HashSet<String>) {
    for il in ils.iter_mut() {
        match il {
            Inline::Cite(_, content) => {
                after_citeproc_inlines(content, added);
                restore_nb_hyphen_inlines(content);
            }
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Quoted(_, x)
            | Inline::Span(_, x)
            | Inline::Link(_, x, _, _)
            | Inline::Image(_, x, _, _) => after_citeproc_inlines(x, added),
            Inline::Note(bs) => after_citeproc_blocks(bs, added),
            _ => {}
        }
    }
}

fn restore_nb_hyphen_blocks(blocks: &mut [Block]) {
    for b in blocks.iter_mut() {
        match b {
            Block::Plain(ils) | Block::Para(ils) | Block::Header(_, _, ils) => {
                restore_nb_hyphen_inlines(ils);
            }
            Block::LineBlock(lines) => {
                for l in lines {
                    restore_nb_hyphen_inlines(l);
                }
            }
            Block::BlockQuote(bs) | Block::Div(_, bs) => restore_nb_hyphen_blocks(bs),
            Block::BulletList(items) | Block::OrderedList(_, _, _, items) => {
                for it in items {
                    restore_nb_hyphen_blocks(it);
                }
            }
            Block::DefinitionList(items) => {
                for (t, defs) in items {
                    restore_nb_hyphen_inlines(t);
                    for d in defs {
                        restore_nb_hyphen_blocks(d);
                    }
                }
            }
            Block::Table(t) => {
                restore_nb_hyphen_blocks(&mut t.caption);
                for row in t.head.iter_mut().chain(t.body.iter_mut()) {
                    for cell in row {
                        restore_nb_hyphen_blocks(&mut cell.blocks);
                    }
                }
            }
            Block::Figure(_, cap, body) => {
                restore_nb_hyphen_blocks(cap);
                restore_nb_hyphen_blocks(body);
            }
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        }
    }
}

fn restore_nb_hyphen_inlines(ils: &mut [Inline]) {
    for il in ils.iter_mut() {
        match il {
            Inline::Str(s) => {
                if s.contains(NB_HYPHEN) {
                    *s = s.replace(NB_HYPHEN, "-");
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
            | Inline::Span(_, x)
            | Inline::Cite(_, x)
            | Inline::Link(_, x, _, _)
            | Inline::Image(_, x, _, _) => restore_nb_hyphen_inlines(x),
            Inline::Note(bs) => restore_nb_hyphen_blocks(bs),
            _ => {}
        }
    }
}

fn collect_citations(
    blocks: &[Block],
    loc_map: &LocatorMap,
    out: &mut Vec<Citation<PandocInlines>>,
    cited_ids: &mut HashSet<String>,
) -> Result<(), Refused> {
    for b in blocks {
        match b {
            Block::Plain(ils) | Block::Para(ils) | Block::Header(_, _, ils) => {
                collect_inlines(ils, loc_map, out, cited_ids)?;
            }
            Block::LineBlock(lines) => {
                for l in lines {
                    collect_inlines(l, loc_map, out, cited_ids)?;
                }
            }
            Block::BlockQuote(bs) | Block::Div(_, bs) => {
                collect_citations(bs, loc_map, out, cited_ids)?;
            }
            Block::BulletList(items) | Block::OrderedList(_, _, _, items) => {
                for it in items {
                    collect_citations(it, loc_map, out, cited_ids)?;
                }
            }
            Block::DefinitionList(items) => {
                for (t, defs) in items {
                    collect_inlines(t, loc_map, out, cited_ids)?;
                    for d in defs {
                        collect_citations(d, loc_map, out, cited_ids)?;
                    }
                }
            }
            Block::Table(t) => {
                collect_citations(&t.caption, loc_map, out, cited_ids)?;
                for row in t.head.iter().chain(t.body.iter()) {
                    for cell in row {
                        collect_citations(&cell.blocks, loc_map, out, cited_ids)?;
                    }
                }
            }
            Block::Figure(_, cap, body) => {
                collect_citations(cap, loc_map, out, cited_ids)?;
                collect_citations(body, loc_map, out, cited_ids)?;
            }
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        }
    }
    Ok(())
}

fn collect_inlines(
    ils: &[Inline],
    loc_map: &LocatorMap,
    out: &mut Vec<Citation<PandocInlines>>,
    cited_ids: &mut HashSet<String>,
) -> Result<(), Refused> {
    for il in ils {
        match il {
            Inline::Cite(cs, _) => {
                let mut items = Vec::with_capacity(cs.len() + 1);
                for (pos, c) in cs.iter().enumerate() {
                    cited_ids.insert(c.id.clone());
                    let prefix = if c.prefix.is_empty() {
                        None
                    } else {
                        let mut p = c.prefix.clone();
                        if !matches!(p.last(), Some(Inline::Space)) {
                            p.push(Inline::Space);
                        }
                        Some(PandocInlines(p))
                    };
                    let (label, locator, suffix) = locators::parse_suffix(&c.suffix, loc_map);
                    match c.mode {
                        CiteMode::AuthorInText => {
                            if pos != 0 {
                                return refuse("cite: AuthorInText not first in citation");
                            }
                            let suffix = match (locator.is_some(), suffix) {
                                (false, Some(PandocInlines(mut inls))) if needs_author_in_text_comma(&inls) => {
                                    let mut with_comma = Vec::with_capacity(inls.len() + 2);
                                    with_comma.push(Inline::Str(",".into()));
                                    with_comma.push(Inline::Space);
                                    with_comma.append(&mut inls);
                                    Some(PandocInlines(with_comma))
                                }
                                (_, s) => s,
                            };
                            items.push(CitationItem {
                                id: ItemId(c.id.clone()),
                                label: None,
                                locator: None,
                                item_type: CitationItemType::AuthorOnly,
                                prefix,
                                suffix: None,
                                data: None,
                            });
                            items.push(CitationItem {
                                id: ItemId(c.id.clone()),
                                label,
                                locator,
                                item_type: CitationItemType::SuppressAuthor,
                                prefix: None,
                                suffix,
                                data: None,
                            });
                        }
                        CiteMode::SuppressAuthor => {
                            items.push(CitationItem {
                                id: ItemId(c.id.clone()),
                                label,
                                locator,
                                item_type: CitationItemType::SuppressAuthor,
                                prefix,
                                suffix,
                                data: None,
                            });
                        }
                        CiteMode::Normal => {
                            items.push(CitationItem {
                                id: ItemId(c.id.clone()),
                                label,
                                locator,
                                item_type: CitationItemType::NormalCite,
                                prefix,
                                suffix,
                                data: None,
                            });
                        }
                    }
                }
                out.push(Citation {
                    id: None,
                    reset_position: false,
                    note_number: None,
                    prefix: None,
                    suffix: None,
                    items,
                });
            }
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Quoted(_, x)
            | Inline::Span(_, x)
            | Inline::Link(_, x, _, _)
            | Inline::Image(_, x, _, _) => collect_inlines(x, loc_map, out, cited_ids)?,
            Inline::Note(bs) => collect_citations(bs, loc_map, out, cited_ids)?,
            _ => {}
        }
    }
    Ok(())
}

fn needs_author_in_text_comma(inls: &[Inline]) -> bool {
    match inls.first() {
        None | Some(Inline::Space | Inline::SoftBreak) => false,
        Some(Inline::Str(s)) => match s.chars().next() {
            None => false,
            Some(c) => !c.is_whitespace() && !c.is_ascii_punctuation() && !matches!(c, '–' | '—' | '…' | '、' | '。' | '，' | '；' | '：'),
        },
        _ => true,
    }
}

fn replace_citations(blocks: &mut [Block], formatted: &[Vec<Inline>], idx: &mut usize) {
    for b in blocks.iter_mut() {
        match b {
            Block::Plain(ils) | Block::Para(ils) | Block::Header(_, _, ils) => {
                replace_inlines(ils, formatted, idx);
            }
            Block::LineBlock(lines) => {
                for l in lines {
                    replace_inlines(l, formatted, idx);
                }
            }
            Block::BlockQuote(bs) | Block::Div(_, bs) => {
                replace_citations(bs, formatted, idx);
            }
            Block::BulletList(items) | Block::OrderedList(_, _, _, items) => {
                for it in items {
                    replace_citations(it, formatted, idx);
                }
            }
            Block::DefinitionList(items) => {
                for (t, defs) in items {
                    replace_inlines(t, formatted, idx);
                    for d in defs {
                        replace_citations(d, formatted, idx);
                    }
                }
            }
            Block::Table(t) => {
                replace_citations(&mut t.caption, formatted, idx);
                for row in t.head.iter_mut().chain(t.body.iter_mut()) {
                    for cell in row {
                        replace_citations(&mut cell.blocks, formatted, idx);
                    }
                }
            }
            Block::Figure(_, cap, body) => {
                replace_citations(cap, formatted, idx);
                replace_citations(body, formatted, idx);
            }
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        }
    }
}

fn replace_inlines(ils: &mut [Inline], formatted: &[Vec<Inline>], idx: &mut usize) {
    for il in ils.iter_mut() {
        match il {
            Inline::Cite(_, content) => {
                if let Some(new_content) = formatted.get(*idx) {
                    *content = new_content.clone();
                }
                *idx += 1;
            }
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Quoted(_, x)
            | Inline::Span(_, x)
            | Inline::Link(_, x, _, _)
            | Inline::Image(_, x, _, _) => replace_inlines(x, formatted, idx),
            Inline::Note(bs) => replace_citations(bs, formatted, idx),
            _ => {}
        }
    }
}

/// Remove empty `Str("")` artifacts left by `drop_text_while` and unwrap `csl-quoted` spans.
fn clean_inlines(ils: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(ils.len());
    for il in ils {
        let cleaned = match il {
            Inline::Str(s) if s.is_empty() => continue,
            Inline::Emph(x) => Inline::Emph(clean_inlines(x)),
            Inline::Underline(x) => Inline::Underline(clean_inlines(x)),
            Inline::Strong(x) => Inline::Strong(clean_inlines(x)),
            Inline::Strikeout(x) => Inline::Strikeout(clean_inlines(x)),
            Inline::Superscript(x) => Inline::Superscript(clean_inlines(x)),
            Inline::Subscript(x) => Inline::Subscript(clean_inlines(x)),
            Inline::SmallCaps(x) => Inline::SmallCaps(clean_inlines(x)),
            Inline::Quoted(d, x) => Inline::Quoted(d, clean_inlines(x)),
            Inline::Cite(cs, x) => Inline::Cite(cs, clean_inlines(x)),
            Inline::Link(a, x, u, t) => Inline::Link(a, clean_inlines(x), u, t),
            Inline::Image(a, x, u, t) => Inline::Image(a, clean_inlines(x), u, t),
            Inline::Span(mut a, x) => {
                let is_left_margin = a.has_class("csl-left-margin");
                a.classes.retain(|c| c != "csl-quoted" && c != "nocase");
                let mut inner = clean_inlines(x);
                if is_left_margin
                    && !inner.is_empty()
                    && !matches!(inner.last(), Some(Inline::Space))
                {
                    inner.push(Inline::Space);
                }
                Inline::Span(a, inner)
            }
            other => other,
        };
        // Merge adjacent Strs? Wait: keep pandoc's Str boundaries for `japanese.lua` join_names!
        // Only drop empty Strs.
        out.push(cleaned);
    }
    out
}

/// Turn a bibliography entry's inlines into blocks (splitting `csl-block` / `csl-indent` spans
/// into `Div`s if present, otherwise wrapping in `Para`).
fn entry_blocks(inls: Vec<Inline>) -> Vec<Block> {
    let has_block_span = inls.iter().any(|il| {
        matches!(
            il,
            Inline::Span(a, _) if a.has_class("csl-block") || a.has_class("csl-indent")
        )
    });
    if !has_block_span {
        return vec![Block::Para(inls)];
    }
    let mut blocks = Vec::new();
    let mut cur = Vec::new();
    for il in inls {
        match il {
            Inline::Span(a, inner) if a.has_class("csl-block") || a.has_class("csl-indent") => {
                if !cur.is_empty() {
                    blocks.push(Block::Para(std::mem::take(&mut cur)));
                }
                blocks.push(Block::Div(a, vec![Block::Para(inner)]));
            }
            other => cur.push(other),
        }
    }
    if !cur.is_empty() {
        blocks.push(Block::Para(cur));
    }
    blocks
}

fn fill_refs_div(blocks: &mut [Block], entries: &[Block]) -> bool {
    for b in blocks.iter_mut() {
        match b {
            Block::Div(attr, bs) => {
                if attr.id == "refs" {
                    *bs = entries.to_vec();
                    return true;
                }
                if fill_refs_div(bs, entries) {
                    return true;
                }
            }
            Block::BlockQuote(bs) => {
                if fill_refs_div(bs, entries) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Return whether `style` references CSL variable `name` anywhere in its layouts, sort keys, or macros.
fn style_uses_var(style: &citeproc::Style, name: &str) -> bool {
    let target = citeproc::Variable::new(name);
    let check_layout = |l: &citeproc::Layout| {
        elements_use_var(&l.elements, &target)
            || l.sort_keys.iter().any(|sk| match sk {
                citeproc::SortKey::Variable(_, v) => *v == target,
                citeproc::SortKey::Macro(..) => false,
            })
    };
    check_layout(&style.citation)
        || style.bibliography.as_ref().is_some_and(check_layout)
        || style
            .macros
            .values()
            .any(|els| elements_use_var(els, &target))
}

fn elements_use_var(els: &[citeproc::Element], target: &citeproc::Variable) -> bool {
    els.iter().any(|el| match &el.element_type {
        citeproc::ElementType::Text(citeproc::TextType::Variable(_, v))
        | citeproc::ElementType::Date(v, ..)
        | citeproc::ElementType::Number(v, _)
        | citeproc::ElementType::Label(v, ..) => v == target,
        citeproc::ElementType::Names(vs, _, sub) => {
            vs.iter().any(|v| v == target) || elements_use_var(sub, target)
        }
        citeproc::ElementType::Group(_, sub) => elements_use_var(sub, target),
        citeproc::ElementType::Choose(branches) => branches.iter().any(|(_, conds, sub)| {
            conds.iter().any(|c| match c {
                citeproc::Condition::HasVariable(v)
                | citeproc::Condition::IsUncertainDate(v)
                | citeproc::Condition::IsNumeric(v)
                | citeproc::Condition::HasLocatorType(v) => v == target,
                _ => false,
            }) || elements_use_var(sub, target)
        }),
        citeproc::ElementType::Text(_) => false,
    })
}

/// Apply `--shift-heading-level-by=N`: a heading shifted to <= 0 is dropped only if it is the
/// very first block of the document, otherwise it becomes a `Para`.
fn shift_headings(blocks: Vec<Block>, by: i32) -> Vec<Block> {
    let mut at_doc_start = true;
    shift_blocks(blocks, by, &mut at_doc_start)
}

fn shift_blocks(blocks: Vec<Block>, by: i32, at_doc_start: &mut bool) -> Vec<Block> {
    let mut out = Vec::with_capacity(blocks.len());
    for b in blocks {
        match b {
            Block::Header(level, a, ils) => {
                let first_block = std::mem::replace(at_doc_start, false);
                let n = level as i32 + by;
                if n >= 1 {
                    out.push(Block::Header(n as usize, a, ils));
                } else if !first_block {
                    out.push(Block::Para(ils));
                }
            }
            Block::Div(a, x) => {
                *at_doc_start = false;
                out.push(Block::Div(a, shift_blocks(x, by, at_doc_start)));
            }
            Block::BlockQuote(x) => {
                *at_doc_start = false;
                out.push(Block::BlockQuote(shift_blocks(x, by, at_doc_start)));
            }
            other => {
                *at_doc_start = false;
                out.push(other);
            }
        }
    }
    out
}
