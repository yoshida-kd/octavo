// Ported from unicode-collation 0.1.3.7 (Text.Collate),
// Copyright (c) 2021 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

#![allow(dead_code, unused_imports)]

#[allow(clippy::module_inception)]
pub mod collation;
pub mod collator;
pub mod lang;
pub mod normalize;
pub mod tailorings;
pub mod trie;
pub mod unicode_data;

#[cfg(test)]
mod tests;

pub use collator::{Collator, CollatorOptions, SortKey, VariableWeighting};
pub use lang::{Lang, lookup_lang, parse_lang, render_lang};
