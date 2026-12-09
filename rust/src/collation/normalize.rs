// Ported from unicode-collation 0.1.3.7 (Text.Collate.Normalize),
// Copyright (c) 2021 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::unicode_data::{canonical_combining_class, canonical_decomposition};

/// Normalize a sequence of Unicode code points to canonical decomposition (NFD).
pub fn to_nfd(cps: &[u32]) -> Vec<u32> {
    let mut decomp = Vec::with_capacity(cps.len());
    for &c in cps {
        recursively_decompose(c, &mut decomp);
    }
    rearrange_combining_marks(&mut decomp);
    decomp
}

fn is_hangul_syllable(cp: u32) -> bool {
    (0xAC00..=0xD7A3).contains(&cp)
}

fn decompose_hangul_syllable(c: u32, out: &mut Vec<u32>) {
    const SBASE: u32 = 0xAC00;
    const LBASE: u32 = 0x1100;
    const VBASE: u32 = 0x1161;
    const TBASE: u32 = 0x11A7;
    const TCOUNT: u32 = 28;
    const NCOUNT: u32 = 588;
    const SCOUNT: u32 = 11172;

    if c < SBASE || c - SBASE >= SCOUNT {
        out.push(c);
        return;
    }
    let sindex = c - SBASE;
    let l = LBASE + (sindex / NCOUNT);
    let v = VBASE + ((sindex % NCOUNT) / TCOUNT);
    let t = TBASE + (sindex % TCOUNT);
    out.push(l);
    out.push(v);
    if t != TBASE {
        out.push(t);
    }
}

fn recursively_decompose(c: u32, out: &mut Vec<u32>) {
    if c < 0xC0 {
        out.push(c);
    } else if is_hangul_syllable(c) {
        decompose_hangul_syllable(c, out);
    } else if let Some(ds) = canonical_decomposition(c) {
        for &d in ds {
            recursively_decompose(d, out);
        }
    } else {
        out.push(c);
    }
}

fn rearrange_combining_marks(cps: &mut [u32]) {
    let mut i = 0;
    let n = cps.len();
    while i < n {
        if canonical_combining_class(cps[i]) == 0 {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && canonical_combining_class(cps[i]) != 0 {
            i += 1;
        }
        let len = i - start;
        if len == 2 {
            if canonical_combining_class(cps[start]) > canonical_combining_class(cps[start + 1]) {
                cps.swap(start, start + 1);
            }
        } else if len > 2 {
            // Stable sort by canonical combining class (matches Haskell Data.List.sortOn).
            cps[start..i].sort_by_key(|&cp| canonical_combining_class(cp));
        }
    }
}
