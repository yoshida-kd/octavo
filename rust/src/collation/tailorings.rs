// Ported from unicode-collation 0.1.3.7 (Text.Collate.Tailorings),
// Copyright (c) 2021 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::collation::{Collation, CollationElement};
use super::lang::{Lang, lookup_lang};
use flate2::read::GzDecoder;
use std::io::Read;
use std::sync::{Arc, OnceLock};

const ALLKEYS_GZ: &[u8] = include_bytes!("data/allkeys.bin.gz");
const TAILORINGS_GZ: &[u8] = include_bytes!("data/tailorings.bin.gz");

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn read_u8(&mut self) -> u8 {
        let v = self.buf[self.pos];
        self.pos += 1;
        v
    }

    fn read_u16(&mut self) -> u16 {
        let v = u16::from_le_bytes(self.buf[self.pos..self.pos + 2].try_into().unwrap());
        self.pos += 2;
        v
    }

    fn read_u32(&mut self) -> u32 {
        let v = u32::from_le_bytes(self.buf[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        v
    }

    fn read_bytes(&mut self, len: usize) -> &'a [u8] {
        let s = &self.buf[self.pos..self.pos + len];
        self.pos += len;
        s
    }

    fn read_collation(&mut self) -> Collation {
        let entry_count = self.read_u32() as usize;
        let mut coll = Collation::empty();
        let mut cps = Vec::new();
        for _ in 0..entry_count {
            let cp_len = self.read_u8() as usize;
            cps.clear();
            for _ in 0..cp_len {
                cps.push(self.read_u32());
            }
            let ce_len = self.read_u8() as usize;
            let mut ces = Vec::with_capacity(ce_len);
            for _ in 0..ce_len {
                let variable = self.read_u8() != 0;
                let l1 = self.read_u16();
                let l2 = self.read_u16();
                let l3 = self.read_u16();
                let l4 = self.read_u16();
                ces.push(CollationElement {
                    variable,
                    l1,
                    l2,
                    l3,
                    l4,
                });
            }
            coll.insert_elements(&cps, ces);
        }
        coll
    }
}

fn gunzip(data: &[u8]) -> Vec<u8> {
    let mut dec = GzDecoder::new(data);
    let mut out = Vec::new();
    dec.read_to_end(&mut out)
        .expect("decompress embedded collation data");
    out
}

static DUCET: OnceLock<Arc<Collation>> = OnceLock::new();

/// The DUCET collation defined in `allkeys.txt`.
pub fn ducet_collation() -> Arc<Collation> {
    Arc::clone(DUCET.get_or_init(|| {
        let raw = gunzip(ALLKEYS_GZ);
        let mut cur = Cursor::new(&raw);
        Arc::new(cur.read_collation())
    }))
}

struct TailoringEntry {
    raw_tailoring: Collation,
    merged: OnceLock<Arc<Collation>>,
}

static TAILORINGS: OnceLock<Vec<(Lang, TailoringEntry)>> = OnceLock::new();

fn apply_cjk_overrides(cps: &[u32], coll: &mut Collation) {
    // Haskell: foldr addElt coll (zip cps [0x8000..])
    // Applying in reverse order matches foldr so earlier entries take precedence on duplicates.
    for (idx, &cp) in cps.iter().enumerate().rev() {
        let weight = 0x8000u16.wrapping_add(idx as u16);
        coll.insert_elements(
            &[cp],
            vec![CollationElement {
                variable: false,
                l1: weight,
                l2: 0x0020,
                l3: 0x0002,
                l4: 0x0000,
            }],
        );
    }
}

fn all_tailorings() -> &'static [(Lang, TailoringEntry)] {
    TAILORINGS.get_or_init(|| {
        let raw = gunzip(TAILORINGS_GZ);
        let mut cur = Cursor::new(&raw);
        let count = cur.read_u32() as usize;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let lang_len = cur.read_u8() as usize;
            let lang_str = std::str::from_utf8(cur.read_bytes(lang_len)).unwrap();
            let lang = Lang::from_tag_lossy(lang_str);

            let suppress_len = cur.read_u8() as usize;
            let mut suppress = Vec::with_capacity(suppress_len);
            for _ in 0..suppress_len {
                suppress.push(cur.read_u32());
            }

            let cjk_len = cur.read_u32() as usize;
            let mut cjk = Vec::with_capacity(cjk_len);
            for _ in 0..cjk_len {
                cjk.push(cur.read_u32());
            }

            let mut coll = cur.read_collation();
            if !suppress.is_empty() {
                coll.suppress_contractions(&suppress);
            }
            if !cjk.is_empty() {
                apply_cjk_overrides(&cjk, &mut coll);
            }

            out.push((
                lang,
                TailoringEntry {
                    raw_tailoring: coll,
                    merged: OnceLock::new(),
                },
            ));
        }
        out
    })
}

/// Look up the best-matching tailoring for `lang`, returning `(matched_lang, ducet <> tailoring)`.
pub fn lookup_merged_tailoring(lang: &Lang) -> Option<(Lang, Arc<Collation>)> {
    let table = all_tailorings();
    let (matched_lang, entry) = lookup_lang(lang, table)?;
    let merged = entry.merged.get_or_init(|| {
        let mut coll = (*ducet_collation()).clone();
        coll.merge_from(&entry.raw_tailoring);
        Arc::new(coll)
    });
    Some((matched_lang.clone(), Arc::clone(merged)))
}
