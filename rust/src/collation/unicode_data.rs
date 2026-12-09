// Ported from unicode-collation 0.1.3.7 (Text.Collate.UnicodeData and
// Text.Collate.CanonicalCombiningClass),
// Copyright (c) 2021 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use flate2::read::GzDecoder;
use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;

const UNICODE_DATA_GZ: &[u8] = include_bytes!("data/unicode_data.bin.gz");

struct UnicodeTables {
    ccc: HashMap<u32, u8>,
    decomp: HashMap<u32, Vec<u32>>,
}

static TABLES: OnceLock<UnicodeTables> = OnceLock::new();

fn tables() -> &'static UnicodeTables {
    TABLES.get_or_init(|| {
        let mut dec = GzDecoder::new(UNICODE_DATA_GZ);
        let mut buf = Vec::new();
        dec.read_to_end(&mut buf)
            .expect("decompress unicode_data.bin.gz");
        let mut pos = 0usize;

        let read_u8 = |buf: &[u8], pos: &mut usize| -> u8 {
            let v = buf[*pos];
            *pos += 1;
            v
        };
        let read_u32 = |buf: &[u8], pos: &mut usize| -> u32 {
            let v = u32::from_le_bytes(buf[*pos..*pos + 4].try_into().unwrap());
            *pos += 4;
            v
        };

        let ccc_len = read_u32(&buf, &mut pos) as usize;
        let mut ccc = HashMap::with_capacity(ccc_len);
        for _ in 0..ccc_len {
            let cp = read_u32(&buf, &mut pos);
            let cls = read_u8(&buf, &mut pos);
            ccc.insert(cp, cls);
        }

        let decomp_len = read_u32(&buf, &mut pos) as usize;
        let mut decomp = HashMap::with_capacity(decomp_len);
        for _ in 0..decomp_len {
            let cp = read_u32(&buf, &mut pos);
            let len = read_u8(&buf, &mut pos) as usize;
            let mut ds = Vec::with_capacity(len);
            for _ in 0..len {
                ds.push(read_u32(&buf, &mut pos));
            }
            decomp.insert(cp, ds);
        }

        UnicodeTables { ccc, decomp }
    })
}

/// Determine the canonical combining class for a code point (Unicode 13.0.0).
pub fn canonical_combining_class(cp: u32) -> u8 {
    if cp < 0x300 {
        return 0;
    }
    tables().ccc.get(&cp).copied().unwrap_or(0)
}

/// Look up the canonical decomposition mapping for a code point (Unicode 13.0.0).
pub fn canonical_decomposition(cp: u32) -> Option<&'static [u32]> {
    tables().decomp.get(&cp).map(Vec::as_slice)
}
