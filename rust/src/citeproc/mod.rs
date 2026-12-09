// Ported from citeproc 0.13.0.1 (Citeproc),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

#![allow(dead_code, unused_imports)]

pub mod case_transform;
pub mod csl_json;
pub mod element;
pub mod eval;
pub mod locale;
pub mod pandoc;
pub mod style;
pub mod types;
pub mod unicode;

#[cfg(test)]
mod tests;

pub use csl_json::{CslJson, render_csl_json};
pub use locale::{get_locale, get_primary_dialect, parse_locale};
pub use pandoc::PandocInlines;
pub use style::{merge_locales, parse_style};
pub use types::*;

use std::collections::BTreeSet;

/// Process a list of `Citation`s, producing formatted citations and a bibliography
/// according to the rules of a CSL `Style`.
pub fn citeproc<A: CiteprocOutput>(
    opts: &CiteprocOptions,
    style: &Style,
    mblang: Option<&unicode::Lang>,
    refs: &[Reference<A>],
    citations: &[Citation<A>],
) -> ResultOutput<A> {
    let locale = merge_locales(mblang, style);
    let (citation_os, bibliography_os, mut warnings) =
        eval::eval_style(style, mblang, refs, citations);

    let move_punct = |x: A| -> A {
        if locale.punctuation_in_quote == Some(true) {
            x.move_punctuation_inside_quotes()
        } else {
            x
        }
    };

    let r_citations: Vec<A> = citation_os
        .iter()
        .map(|o| {
            move_punct(render_output(opts, &locale, o))
                .localize_quotes(&locale)
                .drop_text_while_end(|c| c == ' ')
        })
        .collect();

    let mut bib_opts = opts.clone();
    bib_opts.link_citations = false;
    let r_bibliography: Vec<(String, A)> = bibliography_os
        .iter()
        .map(|(id, o)| {
            let rendered = move_punct(render_output(&bib_opts, &locale, o))
                .localize_quotes(&locale)
                .drop_text_while_end(|c| c == ' ');
            (id.clone(), rendered)
        })
        .collect();

    let mut npf_warnings = BTreeSet::new();
    let empty = A::default();
    for (cit, res) in citations.iter().zip(r_citations.iter()) {
        if *res == empty {
            let ids: Vec<&str> = cit.items.iter().map(|i| i.id.as_str()).collect();
            npf_warnings.insert(format!(
                "Citation with no printed form: {}",
                ids.join(",")
            ));
        }
    }
    for (ident, out) in &r_bibliography {
        if *out == empty {
            npf_warnings.insert(format!("Bibliography entry with no printed form: {ident}"));
        }
    }
    warnings.extend(npf_warnings);

    ResultOutput {
        citations: r_citations,
        bibliography: r_bibliography,
        warnings,
    }
}
