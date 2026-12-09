// Ported from unicode-collation 0.1.3.7 (Text.Collate.Collator),
// Copyright (c) 2021 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::collation::{Collation, CollationElement};
use super::lang::Lang;
use super::normalize::to_nfd;
use super::tailorings::{ducet_collation, lookup_merged_tailoring};
use std::cmp::Ordering;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum VariableWeighting {
    NonIgnorable,
    Blanked,
    Shifted,
    ShiftTrimmed,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CollatorOptions {
    pub lang: Option<Lang>,
    pub variable_weighting: VariableWeighting,
    pub french_accents: bool,
    pub upper_before_lower: bool,
    pub normalize: bool,
}

impl Default for CollatorOptions {
    fn default() -> Self {
        Self {
            lang: None,
            variable_weighting: VariableWeighting::NonIgnorable,
            french_accents: false,
            upper_before_lower: false,
            normalize: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SortKey(pub Vec<u16>);

impl SortKey {
    /// Render sort key in the manner used in the CLDR collation test data.
    pub fn render(&self) -> String {
        let parts: Vec<String> = self
            .0
            .iter()
            .map(|&w| {
                if w == 0 {
                    "|".to_string()
                } else {
                    format!("{w:04X}")
                }
            })
            .collect();
        format!("[{}]", parts.join(" "))
    }
}

#[derive(Clone)]
pub struct Collator {
    pub options: CollatorOptions,
    pub collation: Arc<Collation>,
}

impl Collator {
    /// Default collator based on DUCET table (`allkeys.txt`).
    pub fn root() -> Self {
        Self {
            options: CollatorOptions::default(),
            collation: ducet_collation(),
        }
    }

    /// Returns a collator based on a BCP 47 language tag.
    pub fn for_lang(lang: &Lang) -> Self {
        let french_accents = match lang.extension_keyword("u", "kb") {
            Some("" | "true") => true,
            Some(_) => false,
            None => {
                lang.language == "cu"
                    || (lang.language == "fr" && lang.region.as_deref() == Some("CA"))
            }
        };

        let variable_weighting = match lang.extension_keyword("u", "ka") {
            Some("" | "noignore") => VariableWeighting::NonIgnorable,
            Some("shifted") => VariableWeighting::Shifted,
            None if lang.language == "th" => VariableWeighting::Shifted,
            _ => VariableWeighting::NonIgnorable,
        };

        let upper_before_lower = match lang.extension_keyword("u", "kf") {
            Some("" | "upper") => true,
            Some(_) => false,
            None => matches!(lang.language.as_str(), "mt" | "da" | "cu"),
        };

        let normalize = match lang.extension_keyword("u", "kk") {
            Some("" | "true") => true,
            Some("false") => false,
            _ => true,
        };

        let (lang_used, collation) = match lookup_merged_tailoring(lang) {
            None => (None, ducet_collation()),
            Some((l, c)) => (Some(l), c),
        };

        Self {
            options: CollatorOptions {
                lang: lang_used,
                variable_weighting,
                french_accents,
                upper_before_lower,
                normalize,
            },
            collation,
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        Self::for_lang(&Lang::from_tag_lossy(tag))
    }

    pub fn with_variable_weighting(mut self, w: VariableWeighting) -> Self {
        self.options.variable_weighting = w;
        self
    }

    pub fn with_normalization(mut self, normalize: bool) -> Self {
        self.options.normalize = normalize;
        self
    }

    pub fn with_french_accents(mut self, french_accents: bool) -> Self {
        self.options.french_accents = french_accents;
        self
    }

    pub fn with_upper_before_lower(mut self, upper_before_lower: bool) -> Self {
        self.options.upper_before_lower = upper_before_lower;
        self
    }

    pub fn sort_key(&self, s: &str) -> SortKey {
        let cps: Vec<u32> = s.chars().map(|c| c as u32).collect();
        self.sort_key_from_codepoints(&cps)
    }

    pub fn sort_key_from_codepoints(&self, cps: &[u32]) -> SortKey {
        let normalized;
        let input = if self.options.normalize {
            normalized = to_nfd(cps);
            &normalized[..]
        } else {
            cps
        };
        let mut elts = self.collation.get_collation_elements(input);
        handle_variable(self.options.variable_weighting, &mut elts);
        mk_sort_key(&self.options, &elts)
    }

    pub fn collate(&self, x: &str, y: &str) -> Ordering {
        if x == y {
            return Ordering::Equal;
        }
        self.sort_key(x).cmp(&self.sort_key(y))
    }
}

fn handle_variable(weighting: VariableWeighting, elts: &mut [CollationElement]) {
    match weighting {
        VariableWeighting::NonIgnorable => {}
        VariableWeighting::Blanked => do_variable(false, elts),
        VariableWeighting::Shifted | VariableWeighting::ShiftTrimmed => do_variable(true, elts),
    }
}

fn do_variable(use_l4: bool, elts: &mut [CollationElement]) {
    let mut after_variable = false;
    for e in elts.iter_mut() {
        if e.variable {
            let l4 = if use_l4 {
                if e.l1 != 0 {
                    e.l1
                } else if e.l3 != 0 && !after_variable {
                    0xFFFF
                } else {
                    0
                }
            } else {
                0
            };
            e.l1 = 0;
            e.l2 = 0;
            e.l3 = 0;
            e.l4 = l4;
            after_variable = true;
        } else if e.l1 == 0 && after_variable {
            e.l1 = 0;
            e.l2 = 0;
            e.l3 = 0;
            e.l4 = 0;
        } else if e.l1 != 0 && !e.variable && use_l4 {
            e.l4 = 0xFFFF;
            after_variable = false;
        } else {
            after_variable = false;
        }
    }
}

fn switch_upper_and_lower(x: u16) -> u16 {
    match x {
        0x0002 => 0x0008,
        0x0008 => 0x0002,
        other => other,
    }
}

fn mk_sort_key(opts: &CollatorOptions, elts: &[CollationElement]) -> SortKey {
    let mut key = Vec::with_capacity(elts.len() * 3 + 4);
    for e in elts {
        if e.l1 != 0 {
            key.push(e.l1);
        }
    }
    key.push(0);
    let l2_start = key.len();
    for e in elts {
        if e.l2 != 0 {
            key.push(e.l2);
        }
    }
    if opts.french_accents {
        key[l2_start..].reverse();
    }
    key.push(0);
    for e in elts {
        let l3 = if opts.upper_before_lower {
            switch_upper_and_lower(e.l3)
        } else {
            e.l3
        };
        if l3 != 0 {
            key.push(l3);
        }
    }

    match opts.variable_weighting {
        VariableWeighting::NonIgnorable | VariableWeighting::Blanked => {}
        VariableWeighting::Shifted => {
            let mut has_l4 = false;
            for e in elts {
                if e.l4 != 0 {
                    if !has_l4 {
                        key.push(0);
                        has_l4 = true;
                    }
                    key.push(e.l4);
                }
            }
        }
        VariableWeighting::ShiftTrimmed => {
            let mut l4s: Vec<u16> = elts
                .iter()
                .map(|e| e.l4)
                .filter(|&w| w != 0)
                .collect();
            while l4s.last() == Some(&0xFFFF) {
                l4s.pop();
            }
            if !l4s.is_empty() {
                key.push(0);
                key.extend_from_slice(&l4s);
            }
        }
    }

    SortKey(key)
}
