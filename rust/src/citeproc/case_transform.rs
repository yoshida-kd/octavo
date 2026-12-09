// Ported from citeproc 0.13.0.1 (Citeproc.CaseTransform),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::unicode::{self, Lang};

/// Tracks context in textcase transformations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseTransformState {
    Start,
    StartSentence,
    AfterWordEnd,
    AfterWordChar,
    AfterSentenceEndingPunctuation,
    BeforeLastWord,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseTransformer {
    UppercaseAll,
    LowercaseAll,
    CapitalizeWords,
    CapitalizeFirst,
    SentenceCase,
    TitleCase,
}

impl CaseTransformer {
    pub fn apply(self, lang: Option<&Lang>, st: CaseTransformState, chunk: &str) -> String {
        match self {
            CaseTransformer::UppercaseAll => unicode::to_upper(lang, chunk),
            CaseTransformer::LowercaseAll => unicode::to_lower(lang, chunk),
            CaseTransformer::CapitalizeWords => {
                if is_mixed_case(chunk) {
                    chunk.to_string()
                } else if matches!(
                    st,
                    CaseTransformState::Start
                        | CaseTransformState::StartSentence
                        | CaseTransformState::AfterWordEnd
                        | CaseTransformState::BeforeLastWord
                ) {
                    if chunk.chars().all(char::is_lowercase) {
                        capitalize_text(lang, chunk)
                    } else {
                        chunk.to_string()
                    }
                } else {
                    chunk.to_string()
                }
            }
            CaseTransformer::CapitalizeFirst => {
                if is_mixed_case(chunk) {
                    chunk.to_string()
                } else if st == CaseTransformState::Start {
                    if chunk.chars().all(char::is_lowercase) {
                        capitalize_text(lang, chunk)
                    } else {
                        chunk.to_string()
                    }
                } else {
                    chunk.to_string()
                }
            }
            CaseTransformer::SentenceCase => {
                let at_start = matches!(
                    st,
                    CaseTransformState::Start | CaseTransformState::StartSentence
                );
                if is_capitalized(chunk) && !at_start {
                    unicode::to_lower(lang, chunk)
                } else if (is_capitalized(chunk) || chunk.chars().all(char::is_lowercase))
                    && at_start
                {
                    let lower = unicode::to_lower(lang, chunk);
                    capitalize_text(lang, &lower)
                } else {
                    chunk.to_string()
                }
            }
            CaseTransformer::TitleCase => {
                if is_mixed_case(chunk)
                    || chunk.chars().all(|c| c.is_uppercase() || !c.is_alphabetic())
                {
                    chunk.to_string()
                } else if matches!(
                    st,
                    CaseTransformState::StartSentence | CaseTransformState::Start
                ) || (st == CaseTransformState::AfterWordEnd
                    && !is_stop_word(chunk)
                    && chunk.chars().count() > 1)
                    || (st == CaseTransformState::BeforeLastWord && chunk.chars().count() > 1)
                {
                    let lower = unicode::to_lower(lang, chunk);
                    capitalize_text(lang, &lower)
                } else {
                    chunk.to_string()
                }
            }
        }
    }
}

fn is_capitalized(t: &str) -> bool {
    let mut chars = t.chars();
    match chars.next() {
        Some(c) => c.is_uppercase() && chars.all(char::is_lowercase),
        None => false,
    }
}

fn is_mixed_case(t: &str) -> bool {
    t.chars().any(char::is_uppercase) && t.chars().any(char::is_lowercase)
}

fn capitalize_text(lang: Option<&Lang>, x: &str) -> String {
    let mut chars = x.chars();
    match chars.next() {
        Some(c) => {
            let mut first = String::new();
            first.push(c);
            let mut out = unicode::to_upper(lang, &first);
            out.push_str(chars.as_str());
            out
        }
        None => String::new(),
    }
}

fn is_stop_word(w: &str) -> bool {
    matches!(
        w,
        "a" | "an"
            | "and"
            | "as"
            | "at"
            | "but"
            | "by"
            | "down"
            | "for"
            | "from"
            | "in"
            | "into"
            | "nor"
            | "of"
            | "on"
            | "onto"
            | "or"
            | "over"
            | "so"
            | "the"
            | "till"
            | "to"
            | "up"
            | "via"
            | "with"
            | "yet"
            | "about"
            | "van"
            | "von"
            | "de"
            | "d"
            | "l"
    )
}
