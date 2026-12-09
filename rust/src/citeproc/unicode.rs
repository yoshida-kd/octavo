// Ported from citeproc 0.13.0.1 (Citeproc.Unicode),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use crate::collation::{Collator, VariableWeighting};
pub use crate::collation::{Lang, lookup_lang, parse_lang, render_lang};
use std::cmp::Ordering;

pub fn to_upper(lang: Option<&Lang>, s: &str) -> String {
    if lang.is_some_and(|l| l.language == "tr") {
        let mapped: String = s
            .chars()
            .map(|c| match c {
                'i' => 'İ',
                'ı' => 'I',
                other => other,
            })
            .collect();
        mapped.to_uppercase()
    } else {
        s.to_uppercase()
    }
}

pub fn to_lower(lang: Option<&Lang>, s: &str) -> String {
    if lang.is_some_and(|l| l.language == "tr") {
        let mapped: String = s
            .chars()
            .map(|c| match c {
                'İ' => 'i',
                'I' => 'ı',
                other => other,
            })
            .collect();
        mapped.to_lowercase()
    } else {
        s.to_lowercase()
    }
}

pub fn comp(lang: Option<&Lang>, a: &str, b: &str) -> Ordering {
    let default_lang = Lang::default();
    let l = lang.unwrap_or(&default_lang);
    let coll = if l.extension_keyword("u", "ka").is_none() {
        Collator::for_lang(l).with_variable_weighting(VariableWeighting::Shifted)
    } else {
        Collator::for_lang(l)
    };
    coll.collate(a, b)
}
