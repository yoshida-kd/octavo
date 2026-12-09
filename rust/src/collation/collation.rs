// Ported from unicode-collation 0.1.3.7 (Text.Collate.Collation),
// Copyright (c) 2021 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::trie::Trie;
use super::unicode_data::canonical_combining_class;
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollationElement {
    pub variable: bool,
    pub l1: u16,
    pub l2: u16,
    pub l3: u16,
    pub l4: u16,
}

impl Ord for CollationElement {
    fn cmp(&self, other: &Self) -> Ordering {
        self.l1
            .cmp(&other.l1)
            .then_with(|| self.l2.cmp(&other.l2))
            .then_with(|| self.l3.cmp(&other.l3))
            .then_with(|| self.l4.cmp(&other.l4))
    }
}

impl PartialOrd for CollationElement {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Collation {
    pub trie: Trie<Vec<CollationElement>>,
}

impl Collation {
    pub fn empty() -> Self {
        Self {
            trie: Trie::empty(),
        }
    }

    pub fn insert_elements(&mut self, codepoints: &[u32], els: Vec<CollationElement>) {
        self.trie.insert(codepoints, els);
    }

    pub fn suppress_contractions(&mut self, cps: &[u32]) {
        let keys: Vec<Vec<u32>> = self
            .trie
            .unfold_trie()
            .into_iter()
            .map(|(k, _)| k)
            .filter(|k| k.len() >= 2 && cps.contains(&k[0]))
            .collect();
        for k in keys {
            self.trie.alter(&k, |_| None);
        }
    }

    pub fn merge_from(&mut self, other: &Collation) {
        self.trie.merge_from(&other.trie);
    }

    /// Retrieve the collation elements defined by a collation for a sequence of code points.
    pub fn get_collation_elements(&self, cps: &[u32]) -> Vec<CollationElement> {
        let mut out = Vec::with_capacity(cps.len() * 2);
        // Work queue in reverse so we can pop from the end or just slice + small prefix vec.
        // To match Haskell `go (unblockedNonStarters' ++ is')` exactly and cleanly:
        let mut rest_idx = 0usize;
        let mut buf: Vec<u32> = Vec::new();

        loop {
            // Ensure we have a slice to inspect.
            let slice: &[u32] = if !buf.is_empty() {
                // If buf is non-empty, append remaining cps only if needed for matching across boundary.
                // Simplest exact approach: when buf is non-empty, extend buf with rest of cps once
                // (discontiguous matches are rare).
                if rest_idx < cps.len() {
                    buf.extend_from_slice(&cps[rest_idx..]);
                    rest_idx = cps.len();
                }
                &buf
            } else {
                &cps[rest_idx..]
            };

            if slice.is_empty() {
                break;
            }

            let Some((elts, consumed, sub_trie)) = self.trie.match_longest_prefix(slice) else {
                let c = slice[0];
                calculate_implicit_weight(c, &mut out);
                if !buf.is_empty() {
                    buf.remove(0);
                } else {
                    rest_idx += 1;
                }
                continue;
            };

            // Collect unblocked non-starters immediately after `consumed`.
            let after = &slice[consumed..];
            let mut ub_count = 0usize;
            let mut prev_ccc = 0u8;
            while ub_count < after.len() {
                let ccc = canonical_combining_class(after[ub_count]);
                if ccc > prev_ccc {
                    prev_ccc = ccc;
                    ub_count += 1;
                } else {
                    break;
                }
            }

            if ub_count == 0 {
                out.extend_from_slice(elts);
                if !buf.is_empty() {
                    buf.drain(0..consumed);
                } else {
                    rest_idx += consumed;
                }
                continue;
            }

            let mut cur_elts = elts;
            let mut cur_sub = sub_trie;
            let mut ubs: Vec<u32> = after[..ub_count].to_vec();
            let mut extended = false;

            loop {
                let mut found = None;
                for (i, &x) in ubs.iter().enumerate() {
                    if let Some((es2, sub2)) = cur_sub.lookup_non_empty_child(x) {
                        found = Some((i, es2, sub2));
                        break;
                    }
                }
                if let Some((i, es2, sub2)) = found {
                    ubs.remove(i);
                    cur_elts = es2;
                    cur_sub = sub2;
                    extended = true;
                } else {
                    break;
                }
            }

            out.extend_from_slice(cur_elts);

            if !extended {
                if !buf.is_empty() {
                    buf.drain(0..consumed);
                } else {
                    rest_idx += consumed;
                }
            } else {
                let tail_start = consumed + ub_count;
                if !buf.is_empty() {
                    buf.splice(0..tail_start, ubs);
                } else {
                    let mut next = ubs;
                    next.extend_from_slice(&cps[rest_idx + tail_start..]);
                    buf = next;
                    rest_idx = cps.len();
                }
            }
        }

        out
    }
}

fn is_unified_ideograph(cp: u32) -> bool {
    (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFC).contains(&cp)
        || (0xFA0E..=0xFA0F).contains(&cp)
        || cp == 0xFA11
        || (0xFA13..=0xFA14).contains(&cp)
        || cp == 0xFA1F
        || cp == 0xFA21
        || (0xFA23..=0xFA24).contains(&cp)
        || (0xFA27..=0xFA29).contains(&cp)
        || (0x20000..=0x2A6DD).contains(&cp)
        || (0x2A700..=0x2B734).contains(&cp)
        || (0x2B740..=0x2B81D).contains(&cp)
        || (0x2B820..=0x2CEA1).contains(&cp)
        || (0x2CEB0..=0x2EBE0).contains(&cp)
        || (0x30000..=0x3134A).contains(&cp)
}

fn is_cjk_compatibility_ideograph(cp: u32) -> bool {
    (0xF900..=0xFAFF).contains(&cp)
}

fn is_cjk_unified_ideograph(cp: u32) -> bool {
    (0x4E00..=0x9FFF).contains(&cp)
}

fn calculate_implicit_weight(cp: u32, out: &mut Vec<CollationElement>) {
    let (aaaa, bbbb) = if (0x17000..=0x18AFF).contains(&cp) || (0x18D00..=0x18D8F).contains(&cp) {
        (0xFB00u32, (cp - 0x17000) | 0x8000)
    } else if (0x1B170..=0x1B2FF).contains(&cp) {
        (0xFB01u32, (cp - 0x1B170) | 0x8000)
    } else if (0x18B00..=0x18CFF).contains(&cp) {
        (0xFB02u32, (cp - 0x18B00) | 0x8000)
    } else if is_unified_ideograph(cp)
        && (is_cjk_unified_ideograph(cp) || is_cjk_compatibility_ideograph(cp))
    {
        (0xFB40 + (cp >> 15), (cp & 0x7FFF) | 0x8000)
    } else if is_unified_ideograph(cp) {
        (0xFB80 + (cp >> 15), (cp & 0x7FFF) | 0x8000)
    } else {
        (0xFBC0 + (cp >> 15), (cp & 0x7FFF) | 0x8000)
    };

    out.push(CollationElement {
        variable: false,
        l1: aaaa as u16,
        l2: 0x0020,
        l3: 0x0002,
        l4: 0xFFFF,
    });
    out.push(CollationElement {
        variable: false,
        l1: bbbb as u16,
        l2: 0,
        l3: 0,
        l4: 0xFFFF,
    });
}
