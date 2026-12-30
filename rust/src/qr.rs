//! QR code encoder (byte mode, ECC level M, versions 1-40, 8 masks, SVG output).
//! Matches `octavo/qr.py` (following Project Nayuki's algorithm).

use std::fmt::Write as _;

/// Error correction codewords per block for level M (indexed by version 1..=40).
const ECC_PER_BLOCK: [usize; 41] = [
    0, 10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28,
    28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28,
];

/// Number of error correction blocks for level M (indexed by version 1..=40).
const BLOCKS: [usize; 41] = [
    0, 1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23,
    25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49,
];

/// Two-bit format indicator for error correction level M.
const FORMAT_M: u32 = 0;

/// Returned when the input exceeds version 40 level M capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QrError;

fn raw_modules(ver: usize) -> usize {
    let mut n = (16 * ver + 128) * ver + 64;
    if ver >= 2 {
        let k = ver / 7 + 2;
        n -= (25 * k - 10) * k - 55;
        if ver >= 7 {
            n -= 36;
        }
    }
    n
}

fn data_codewords(ver: usize) -> usize {
    raw_modules(ver) / 8 - ECC_PER_BLOCK[ver] * BLOCKS[ver]
}

// ---------------------------------------------------------------- Reed-Solomon

fn gf_mul(x: u8, y: u8) -> u8 {
    let mut z: u16 = 0;
    let x16 = u16::from(x);
    for i in (0..8).rev() {
        z = (z << 1) ^ ((z >> 7) * 0x11D);
        z ^= u16::from((y >> i) & 1) * x16;
    }
    z as u8
}

fn rs_divisor(degree: usize) -> Vec<u8> {
    let mut out = vec![0u8; degree];
    if let Some(last) = out.last_mut() {
        *last = 1;
    }
    let mut root: u8 = 1;
    for _ in 0..degree {
        for j in 0..degree {
            out[j] = gf_mul(out[j], root);
            if j + 1 < degree {
                out[j] ^= out[j + 1];
            }
        }
        root = gf_mul(root, 0x02);
    }
    out
}

fn rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    if divisor.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0u8; divisor.len()];
    for &b in data {
        let factor = b ^ out[0];
        out.copy_within(1.., 0);
        if let Some(last) = out.last_mut() {
            *last = 0;
        }
        for (o, &coef) in out.iter_mut().zip(divisor) {
            *o ^= gf_mul(coef, factor);
        }
    }
    out
}

// ---------------------------------------------------------------- encoding

fn codewords(text: &str) -> Result<(usize, Vec<u8>), QrError> {
    let data = text.as_bytes();
    let mut chosen = None;
    for ver in 1..=40 {
        let count_bits = if ver <= 9 { 8 } else { 16 };
        let Some(need) = data
            .len()
            .checked_mul(8)
            .and_then(|n| n.checked_add(4 + count_bits))
        else {
            return Err(QrError);
        };
        if need <= data_codewords(ver) * 8 {
            chosen = Some((ver, count_bits));
            break;
        }
    }
    let (ver, count_bits) = chosen.ok_or(QrError)?;
    let cap = data_codewords(ver) * 8;
    let mut bits: Vec<u8> = Vec::with_capacity(cap);
    // Byte mode indicator (0100).
    bits.extend_from_slice(&[0, 1, 0, 0]);
    for i in (0..count_bits).rev() {
        bits.push(((data.len() >> i) & 1) as u8);
    }
    for &b in data {
        for i in (0..8).rev() {
            bits.push((b >> i) & 1);
        }
    }
    // Terminator (up to 4 zero bits) and byte alignment.
    let term = 4.min(cap - bits.len());
    bits.extend(std::iter::repeat_n(0u8, term));
    let rem_bits = (8 - (bits.len() % 8)) % 8;
    bits.extend(std::iter::repeat_n(0u8, rem_bits));
    let mut pad: u8 = 0xEC;
    while bits.len() < cap {
        for i in (0..8).rev() {
            bits.push((pad >> i) & 1);
        }
        pad ^= 0xEC ^ 0x11;
    }

    let mut words = Vec::with_capacity(bits.len() / 8);
    for chunk in bits.as_chunks::<8>().0 {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | bit;
        }
        words.push(byte);
    }

    let nblocks = BLOCKS[ver];
    let ecc = ECC_PER_BLOCK[ver];
    let raw = raw_modules(ver) / 8;
    let short = nblocks - raw % nblocks;
    let short_len = raw / nblocks;
    let div = rs_divisor(ecc);

    let mut blocks: Vec<Vec<u8>> = Vec::with_capacity(nblocks);
    let mut k = 0usize;
    for i in 0..nblocks {
        let n = short_len - ecc + usize::from(i >= short);
        let dat = &words[k..k + n];
        k += n;
        let rem = rs_remainder(dat, &div);
        let mut block = Vec::with_capacity(n + usize::from(i < short) + ecc);
        block.extend_from_slice(dat);
        if i < short {
            // Pad short blocks to equal length; skipped when interleaving below.
            block.push(0);
        }
        block.extend_from_slice(&rem);
        blocks.push(block);
    }

    let block_len = blocks[0].len();
    let mut out = Vec::with_capacity(raw);
    for i in 0..block_len {
        for (j, b) in blocks.iter().enumerate() {
            if i != short_len - ecc || j >= short {
                out.push(b[i]);
            }
        }
    }
    Ok((ver, out))
}

struct Matrix {
    ver: usize,
    size: usize,
    modules: Vec<Vec<bool>>,
    is_fn: Vec<Vec<bool>>,
}

impl Matrix {
    fn new(ver: usize) -> Self {
        let size = ver * 4 + 17;
        Self {
            ver,
            size,
            modules: vec![vec![false; size]; size],
            is_fn: vec![vec![false; size]; size],
        }
    }

    fn set_fn(&mut self, x: usize, y: usize, dark: bool) {
        self.modules[y][x] = dark;
        self.is_fn[y][x] = true;
    }

    fn function_patterns(&mut self) {
        let s = self.size;
        for i in 0..s {
            self.set_fn(6, i, i % 2 == 0);
            self.set_fn(i, 6, i % 2 == 0);
        }
        let s_isize = s as isize;
        for (cx, cy) in [(3isize, 3isize), (s_isize - 4, 3), (3, s_isize - 4)] {
            for dy in -4..=4 {
                for dx in -4..=4 {
                    let x = cx + dx;
                    let y = cy + dy;
                    if x >= 0 && x < s_isize && y >= 0 && y < s_isize {
                        let d = dx.abs().max(dy.abs());
                        self.set_fn(x as usize, y as usize, d != 2 && d != 4);
                    }
                }
            }
        }
        let pos = self.align_positions();
        let n = pos.len();
        for i in 0..n {
            for j in 0..n {
                if (i == 0 && j == 0) || (i == 0 && j == n - 1) || (i == n - 1 && j == 0) {
                    continue;
                }
                let px = pos[i] as isize;
                let py = pos[j] as isize;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        self.set_fn(
                            (px + dx) as usize,
                            (py + dy) as usize,
                            dx.abs().max(dy.abs()) != 1,
                        );
                    }
                }
            }
        }
        // Reserve format and version information areas before placing data.
        self.format_bits(0);
        self.version_bits();
    }

    fn align_positions(&self) -> Vec<usize> {
        if self.ver == 1 {
            return Vec::new();
        }
        let n = self.ver / 7 + 2;
        let step = (self.ver * 8 + n * 3 + 5) / (n * 4 - 4) * 2;
        let mut out = Vec::with_capacity(n);
        for i in 0..(n - 1) {
            out.push(self.size - 7 - i * step);
        }
        out.push(6);
        out.reverse();
        out
    }

    fn format_bits(&mut self, mask: u32) {
        let data = (FORMAT_M << 3) | mask;
        let mut rem = data;
        for _ in 0..10 {
            rem = (rem << 1) ^ ((rem >> 9) * 0x537);
        }
        let bits = ((data << 10) | rem) ^ 0x5412;
        let b = |i: u32| ((bits >> i) & 1) != 0;
        let s = self.size;
        for i in 0..6 {
            self.set_fn(8, i, b(i as u32));
        }
        self.set_fn(8, 7, b(6));
        self.set_fn(8, 8, b(7));
        self.set_fn(7, 8, b(8));
        for i in 9..15 {
            self.set_fn(14 - i, 8, b(i as u32));
        }
        for i in 0..8 {
            self.set_fn(s - 1 - i, 8, b(i as u32));
        }
        for i in 8..15 {
            self.set_fn(8, s - 15 + i, b(i as u32));
        }
        self.set_fn(8, s - 8, true);
    }

    fn version_bits(&mut self) {
        if self.ver < 7 {
            return;
        }
        let v = self.ver as u32;
        let mut rem = v;
        for _ in 0..12 {
            rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
        }
        let bits = (v << 12) | rem;
        for i in 0..18 {
            let dark = ((bits >> i) & 1) != 0;
            let a = self.size - 11 + i % 3;
            let b = i / 3;
            self.set_fn(a, b, dark);
            self.set_fn(b, a, dark);
        }
    }

    fn place(&mut self, words: &[u8]) {
        let total_bits = words.len() * 8;
        let mut bit_idx = 0usize;
        let s = self.size;
        let mut right = s as isize - 1;
        while right >= 1 {
            if right == 6 {
                right = 5;
            }
            let upward = ((right + 1) & 2) == 0;
            for vert in 0..s {
                let y = if upward { s - 1 - vert } else { vert };
                for j in 0..2 {
                    let x = (right - j) as usize;
                    if !self.is_fn[y][x] && bit_idx < total_bits {
                        let w = words[bit_idx / 8];
                        let shift = 7 - (bit_idx % 8);
                        self.modules[y][x] = ((w >> shift) & 1) == 1;
                        bit_idx += 1;
                    }
                }
            }
            right -= 2;
        }
    }

    fn apply_mask(&mut self, mask: u32) {
        for y in 0..self.size {
            for x in 0..self.size {
                if self.is_fn[y][x] {
                    continue;
                }
                let flip = match mask {
                    0 => (x + y).is_multiple_of(2),
                    1 => y.is_multiple_of(2),
                    2 => x.is_multiple_of(3),
                    3 => (x + y).is_multiple_of(3),
                    4 => (x / 3 + y / 2).is_multiple_of(2),
                    5 => (x * y) % 2 + (x * y) % 3 == 0,
                    6 => ((x * y) % 2 + (x * y) % 3).is_multiple_of(2),
                    _ => ((x + y) % 2 + (x * y) % 3).is_multiple_of(2),
                };
                if flip {
                    self.modules[y][x] = !self.modules[y][x];
                }
            }
        }
    }

    fn penalty(&self) -> usize {
        const PAT_A: [bool; 11] = [true, false, true, true, true, false, true, false, false, false, false];
        const PAT_B: [bool; 11] = [false, false, false, false, true, false, true, true, true, false, true];

        let s = self.size;
        let m = &self.modules;
        let mut score = 0usize;

        let score_line = |line: &[bool]| -> usize {
            let mut sc = 0usize;
            let mut run = 0usize;
            let mut prev: Option<bool> = None;
            for &v in line {
                if Some(v) == prev {
                    run += 1;
                } else {
                    if run >= 5 {
                        sc += run - 2;
                    }
                    run = 1;
                    prev = Some(v);
                }
            }
            if run >= 5 {
                sc += run - 2;
            }
            if line.len() >= 11 {
                for win in line.windows(11) {
                    if win == PAT_A {
                        sc += 40;
                    }
                    if win == PAT_B {
                        sc += 40;
                    }
                }
            }
            sc
        };

        for row in m {
            score += score_line(row);
        }
        let mut col = vec![false; s];
        for x in 0..s {
            for (slot, row) in col.iter_mut().zip(m.iter()) {
                *slot = row[x];
            }
            score += score_line(&col);
        }

        for y in 0..(s - 1) {
            for x in 0..(s - 1) {
                let v = m[y][x];
                if v == m[y][x + 1] && v == m[y + 1][x] && v == m[y + 1][x + 1] {
                    score += 3;
                }
            }
        }

        let dark: isize = m
            .iter()
            .flat_map(|row| row.iter())
            .filter(|&&v| v)
            .count() as isize;
        let total = (s * s) as isize;
        let diff = (dark * 20 - total * 10).abs();
        let k = (diff + total - 1) / total - 1;
        score += (k.max(0) as usize) * 10;
        score
    }
}

/// QR code module matrix (`true` = dark), picking the lowest-penalty mask.
pub fn matrix(text: &str) -> Result<Vec<Vec<bool>>, QrError> {
    let (ver, words) = codewords(text)?;
    let mut best: Option<(usize, Vec<Vec<bool>>)> = None;
    for mask in 0..8u32 {
        let mut q = Matrix::new(ver);
        q.function_patterns();
        q.place(&words);
        q.apply_mask(mask);
        q.format_bits(mask);
        let score = q.penalty();
        if best.as_ref().is_none_or(|(bs, _)| score < *bs) {
            best = Some((score, q.modules));
        }
    }
    best.map(|(_, m)| m).ok_or(QrError)
}

/// QR code SVG with a quiet zone of `border` modules (default 4 in `octavo/qr.py`).
pub fn svg(text: &str, border: usize) -> Result<String, QrError> {
    let m = matrix(text)?;
    let n = m.len() + border * 2;
    let mut path = String::with_capacity(m.len() * m.len() * 8);
    for (y, row) in m.iter().enumerate() {
        for (x, &v) in row.iter().enumerate() {
            if v {
                let _ = write!(path, "M{} {}h1v1h-1z", x + border, y + border);
            }
        }
    }
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {n} {n}\" \
         shape-rendering=\"crispEdges\"><rect width=\"{n}\" height=\"{n}\" fill=\"#fff\"/>\
         <path d=\"{path}\" fill=\"#000\"/></svg>\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_bounds_and_version_sizes() {
        // Empty string fits version 1 (21x21).
        let m0 = matrix("").expect("empty string");
        assert_eq!(m0.len(), 21);

        // Max byte-mode capacity at version 40 level M is 2331 bytes (177x177).
        let max_text = "a".repeat(2331);
        let m40 = matrix(&max_text).expect("max v40 capacity");
        assert_eq!(m40.len(), 177);

        // One byte over max capacity returns QrError without panicking.
        let over = "a".repeat(2332);
        assert_eq!(matrix(&over), Err(QrError));
    }

    #[test]
    fn svg_structure() {
        let out = svg("https://example.org", 4).expect("svg");
        assert!(out.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 33 33\" "));
        assert!(out.ends_with("fill=\"#000\"/></svg>\n"));
        assert!(svg("x", 4).expect("svg").contains("<svg"));
    }

    #[test]
    fn finder_and_dark_module_for_url() {
        let m = matrix("https://example.org/paper").expect("v2 matrix");
        assert_eq!(m.len(), 25);
        assert_eq!(&m[0][..7], &[true; 7]);
        assert_eq!(
            &m[1][..7],
            &[true, false, false, false, false, false, true]
        );
        assert!(m[m.len() - 8][8]);
    }
}
