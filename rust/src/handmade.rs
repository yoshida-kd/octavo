//! Hand-made figures (`figures/*.typ`) and tables (`tables/*.csv`), ported from
//! `octavo/diagrams.py`, `octavo/handtables.py`, and `octavo/cli.py` (`run_diagrams`, `run_tables`).
//!
//! Figures are compiled in-process with the embedded Typst engine (root = project root, PNG at
//! 250 ppi) to temporary files in the output directory and renamed atomically.
//! Tables are decoded as UTF-8 (with optional BOM) or cp932, parsed with CPython's default `csv`
//! dialect state machine, and emitted as `.typ`, `.tex`, and `.md`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::SystemTime;

use flate2::read::GzDecoder;
use regex::Regex;
use serde_json::Value;
use typst_kit::fonts::FontStore;

use crate::cli_json::{tr, tr_pairs};
use crate::config::{self, Config};
use crate::prepare::preprocess::py_strip;
use crate::typeset;

/// PNG resolution for compiled Typst figures (`diagrams.PPI`).
const FIGURE_PPI: f32 = 250.0;

/// Marker placed on line 1 of generated table files to tell them apart from analysis tables.
const MADE_BY: &str = "octavo build";

/// Columns wider than this (in East Asian width units) wrap in Typst and LaTeX (`handtables.LONG`).
const LONG: usize = 30;

/// Default CPython `csv.field_size_limit()`.
const CSV_FIELD_LIMIT: usize = 131_072;

/// Values ignored when deciding whether a column is numeric (`handtables.BLANKISH`).
const BLANKISH: &[&str] = &["", "-", "–", "—", "―", ".", "…"];

/// Output extensions written for each hand-made table (`handtables.FORMATS`).
const TABLE_FORMATS: [&str; 3] = [".typ", ".tex", ".md"];

/// Cached foreign-table checks keyed by output path -> `(mtime, byte_len, is_foreign)`.
/// Keeps unchanged preview requests to stat calls only.
pub type ForeignCache = HashMap<PathBuf, (Option<SystemTime>, u64, bool)>;

static NUMBER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[(\[]?[-+−–]?[\d,]*\.?\d+(?:[eE][-+]?\d+)?[%％]?[)\]]?\**[a-z†‡]*\z").unwrap()
});

// ---------------------------------------------------------------- cp932 decoder

const CP932_GZ: &[u8] = include_bytes!("cp932.bin.gz");

// 60 lead bytes (0x81..=0x9F, 0xE0..=0xFC) x 188 trail bytes (0x40..=0x7E, 0x80..=0xFC).
static CP932_TABLE: OnceLock<Vec<u16>> = OnceLock::new();

fn cp932_table() -> &'static [u16] {
    CP932_TABLE.get_or_init(|| {
        let mut dec = GzDecoder::new(CP932_GZ);
        let mut raw = Vec::with_capacity(60 * 188 * 2);
        dec.read_to_end(&mut raw).expect("decompress cp932.bin.gz");
        raw.as_chunks::<2>()
            .0
            .iter()
            .map(|&b| u16::from_le_bytes(b))
            .collect()
    })
}

/// Decode bytes exactly as Python's `data.decode('cp932')`.
fn decode_cp932(data: &[u8]) -> Option<String> {
    let table = cp932_table();
    let mut out = String::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        match b {
            0x00..=0x7F => {
                out.push(b as char);
                i += 1;
            }
            0x80 => {
                out.push('\u{0080}');
                i += 1;
            }
            0xA0 => {
                out.push('\u{F8F0}');
                i += 1;
            }
            0xA1..=0xDF => {
                // Halfwidth katakana maps linearly to U+FF61..=U+FF9F.
                let cp = 0xFF61u32 + u32::from(b - 0xA1);
                out.push(char::from_u32(cp)?);
                i += 1;
            }
            0xFD..=0xFF => {
                let cp = 0xF8F1u32 + u32::from(b - 0xFD);
                out.push(char::from_u32(cp)?);
                i += 1;
            }
            0x81..=0x9F | 0xE0..=0xFC => {
                let b2 = *data.get(i + 1)?;
                let lead_idx = if b <= 0x9F {
                    usize::from(b - 0x81)
                } else {
                    31 + usize::from(b - 0xE0)
                };
                let trail_idx = match b2 {
                    0x40..=0x7E => usize::from(b2 - 0x40),
                    0x80..=0xFC => 63 + usize::from(b2 - 0x80),
                    _ => return None,
                };
                let cp = table[lead_idx * 188 + trail_idx];
                if cp == 0 {
                    return None;
                }
                out.push(char::from_u32(u32::from(cp))?);
                i += 2;
            }
        }
    }
    Some(out)
}

// ---------------------------------------------------------------- Python string & width helpers

/// Sorted inclusive ranges where Python's `unicodedata.east_asian_width(c) in ('W', 'F')`
/// (Unicode 15.0.0).
const EA_WF_RANGES: &[(u32, u32)] = &[
    (0x1100, 0x115F), (0x231A, 0x231B), (0x2329, 0x232A), (0x23E9, 0x23EC),
    (0x23F0, 0x23F0), (0x23F3, 0x23F3), (0x25FD, 0x25FE), (0x2614, 0x2615),
    (0x2648, 0x2653), (0x267F, 0x267F), (0x2693, 0x2693), (0x26A1, 0x26A1),
    (0x26AA, 0x26AB), (0x26BD, 0x26BE), (0x26C4, 0x26C5), (0x26CE, 0x26CE),
    (0x26D4, 0x26D4), (0x26EA, 0x26EA), (0x26F2, 0x26F3), (0x26F5, 0x26F5),
    (0x26FA, 0x26FA), (0x26FD, 0x26FD), (0x2705, 0x2705), (0x270A, 0x270B),
    (0x2728, 0x2728), (0x274C, 0x274C), (0x274E, 0x274E), (0x2753, 0x2755),
    (0x2757, 0x2757), (0x2795, 0x2797), (0x27B0, 0x27B0), (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C), (0x2B50, 0x2B50), (0x2B55, 0x2B55), (0x2E80, 0x2E99),
    (0x2E9B, 0x2EF3), (0x2F00, 0x2FD5), (0x2FF0, 0x2FFB), (0x3000, 0x303E),
    (0x3041, 0x3096), (0x3099, 0x30FF), (0x3105, 0x312F), (0x3131, 0x318E),
    (0x3190, 0x31E3), (0x31F0, 0x321E), (0x3220, 0x3247), (0x3250, 0x4DBF),
    (0x4E00, 0xA48C), (0xA490, 0xA4C6), (0xA960, 0xA97C), (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF), (0xFE10, 0xFE19), (0xFE30, 0xFE52), (0xFE54, 0xFE66),
    (0xFE68, 0xFE6B), (0xFF01, 0xFF60), (0xFFE0, 0xFFE6), (0x16FE0, 0x16FE4),
    (0x16FF0, 0x16FF1), (0x17000, 0x187F7), (0x18800, 0x18CD5), (0x18D00, 0x18D08),
    (0x1AFF0, 0x1AFF3), (0x1AFF5, 0x1AFFB), (0x1AFFD, 0x1AFFE), (0x1B000, 0x1B122),
    (0x1B132, 0x1B132), (0x1B150, 0x1B152), (0x1B155, 0x1B155), (0x1B164, 0x1B167),
    (0x1B170, 0x1B2FB), (0x1F004, 0x1F004), (0x1F0CF, 0x1F0CF), (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A), (0x1F200, 0x1F202), (0x1F210, 0x1F23B), (0x1F240, 0x1F248),
    (0x1F250, 0x1F251), (0x1F260, 0x1F265), (0x1F300, 0x1F320), (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C), (0x1F37E, 0x1F393), (0x1F3A0, 0x1F3CA), (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0), (0x1F3F4, 0x1F3F4), (0x1F3F8, 0x1F43E), (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC), (0x1F4FF, 0x1F53D), (0x1F54B, 0x1F54E), (0x1F550, 0x1F567),
    (0x1F57A, 0x1F57A), (0x1F595, 0x1F596), (0x1F5A4, 0x1F5A4), (0x1F5FB, 0x1F64F),
    (0x1F680, 0x1F6C5), (0x1F6CC, 0x1F6CC), (0x1F6D0, 0x1F6D2), (0x1F6D5, 0x1F6D7),
    (0x1F6DC, 0x1F6DF), (0x1F6EB, 0x1F6EC), (0x1F6F4, 0x1F6FC), (0x1F7E0, 0x1F7EB),
    (0x1F7F0, 0x1F7F0), (0x1F90C, 0x1F93A), (0x1F93C, 0x1F945), (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FA7C), (0x1FA80, 0x1FA88), (0x1FA90, 0x1FABD), (0x1FABF, 0x1FAC5),
    (0x1FACE, 0x1FADB), (0x1FAE0, 0x1FAE8), (0x1FAF0, 0x1FAF8), (0x20000, 0x2FFFD),
    (0x30000, 0x3FFFD),
];

fn is_ea_wf(c: char) -> bool {
    let cp = c as u32;
    if cp < 0x1100 {
        return false;
    }
    EA_WF_RANGES
        .binary_search_by(|&(lo, hi)| {
            if cp < lo {
                std::cmp::Ordering::Greater
            } else if cp > hi {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// Port of `handtables._width`: 2 for East Asian Wide/Fullwidth, 1 for everything else.
fn display_width(s: &str) -> usize {
    s.chars().map(|c| if is_ea_wf(c) { 2 } else { 1 }).sum()
}

/// Port of Python's `str.splitlines()` (keepends=False), honouring all Unicode line boundaries.
fn py_splitlines(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        let is_break = matches!(
            ch,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{0085}' | '\u{2028}' | '\u{2029}'
        );
        if is_break {
            out.push(&s[start..idx]);
            let mut next_start = idx + ch.len_utf8();
            if ch == '\r'
                && let Some(&(_, '\n')) = iter.peek()
            {
                iter.next();
                next_start += 1;
            }
            start = next_start;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn is_numeric(s: &str) -> bool {
    let compact = s.replace(' ', "");
    NUMBER_RE.is_match(&compact)
}

// ---------------------------------------------------------------- Python csv.reader (default dialect)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CsvState {
    StartRecord,
    StartField,
    InField,
    InQuotedField,
    QuoteInQuotedField,
    EatCrnl,
}

/// Port of `list(csv.reader(io.StringIO(text)))` with CPython's default `excel` dialect
/// (`delimiter=','`, `quotechar='"'`, `doublequote=True`, `strict=False`) and `StringIO`'s
/// default `newline='\n'` line splitting.
pub(crate) fn py_csv_read(text: &str) -> Result<Vec<Vec<String>>, String> {
    // io.StringIO(text) with default newline='\n' splits only on '\n', keeping the '\n'.
    let mut lines: Vec<&str> = Vec::new();
    let bytes = text.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        if let Some(rel) = bytes[pos..].iter().position(|&b| b == b'\n') {
            lines.push(&text[pos..pos + rel + 1]);
            pos += rel + 1;
        } else {
            lines.push(&text[pos..]);
            break;
        }
    }

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut line_idx = 0;
    while line_idx < lines.len() {
        let mut state = CsvState::StartRecord;
        let mut fields: Vec<String> = Vec::new();
        let mut field = String::new();
        let mut field_chars: usize = 0;

        let push_char = |field: &mut String, count: &mut usize, c: char| -> Result<(), String> {
            if *count >= CSV_FIELD_LIMIT {
                return Err(format!("field larger than field limit ({CSV_FIELD_LIMIT})"));
            }
            field.push(c);
            *count += 1;
            Ok(())
        };

        loop {
            if line_idx >= lines.len() {
                // EOF inside an unclosed quoted field finishes the field when strict=False.
                fields.push(std::mem::take(&mut field));
                break;
            }
            let line = lines[line_idx];
            line_idx += 1;

            for c in line.chars() {
                if state == CsvState::StartRecord {
                    if c == '\n' || c == '\r' {
                        state = CsvState::EatCrnl;
                        continue;
                    }
                    state = CsvState::StartField;
                }
                match state {
                    CsvState::StartRecord => unreachable!(),
                    CsvState::StartField => {
                        if c == '\n' || c == '\r' {
                            fields.push(String::new());
                            state = CsvState::EatCrnl;
                        } else if c == '"' {
                            state = CsvState::InQuotedField;
                        } else if c == ',' {
                            fields.push(String::new());
                        } else {
                            push_char(&mut field, &mut field_chars, c)?;
                            state = CsvState::InField;
                        }
                    }
                    CsvState::InField => {
                        if c == '\n' || c == '\r' {
                            fields.push(std::mem::take(&mut field));
                            field_chars = 0;
                            state = CsvState::EatCrnl;
                        } else if c == ',' {
                            fields.push(std::mem::take(&mut field));
                            field_chars = 0;
                            state = CsvState::StartField;
                        } else {
                            push_char(&mut field, &mut field_chars, c)?;
                        }
                    }
                    CsvState::InQuotedField => {
                        if c == '"' {
                            state = CsvState::QuoteInQuotedField;
                        } else {
                            push_char(&mut field, &mut field_chars, c)?;
                        }
                    }
                    CsvState::QuoteInQuotedField => {
                        if c == '"' {
                            push_char(&mut field, &mut field_chars, '"')?;
                            state = CsvState::InQuotedField;
                        } else if c == ',' {
                            fields.push(std::mem::take(&mut field));
                            field_chars = 0;
                            state = CsvState::StartField;
                        } else if c == '\n' || c == '\r' {
                            fields.push(std::mem::take(&mut field));
                            field_chars = 0;
                            state = CsvState::EatCrnl;
                        } else {
                            push_char(&mut field, &mut field_chars, c)?;
                            state = CsvState::InField;
                        }
                    }
                    CsvState::EatCrnl => {
                        if c != '\n' && c != '\r' {
                            return Err(
                                "new-line character seen in unquoted field - do you need to open the file with newline=''?"
                                    .to_string(),
                            );
                        }
                    }
                }
            }

            if state == CsvState::InQuotedField {
                continue;
            }
            if matches!(
                state,
                CsvState::StartField | CsvState::InField | CsvState::QuoteInQuotedField
            ) {
                fields.push(std::mem::take(&mut field));
            }
            break;
        }

        rows.push(fields);
    }

    Ok(rows)
}

// ---------------------------------------------------------------- Table model & formatters

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Table {
    pub(crate) rows: Vec<Vec<String>>,
    pub(crate) head: usize,
    pub(crate) spans: BTreeMap<usize, usize>,
    pub(crate) align: Vec<char>,
    pub(crate) long: Vec<bool>,
}

impl Table {
    fn ncols(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Utf8,
    ShiftJis,
}

fn read_table_text(path: &Path, lang: &str) -> Result<(String, Encoding), String> {
    let data = fs::read(path).map_err(|e| e.to_string())?;
    if let Ok(s) = std::str::from_utf8(&data) {
        let stripped = s.strip_prefix('\u{feff}').unwrap_or(s);
        return Ok((stripped.to_string(), Encoding::Utf8));
    }
    if let Some(s) = decode_cp932(&data) {
        return Ok((s, Encoding::ShiftJis));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Err(tr_pairs(
        "{file} is neither UTF-8 nor Shift_JIS — save it as UTF-8 CSV",
        lang,
        &[("file", &name)],
    ))
}

pub(crate) fn parse_table(text: &str, lang: &str) -> Result<Table, String> {
    let raw_rows = py_csv_read(text)?;
    let mut rows: Vec<Vec<String>> = raw_rows
        .into_iter()
        .map(|r| r.into_iter().map(|c| py_strip(&c).to_string()).collect())
        .collect();
    while let Some(last) = rows.last() {
        if last.iter().all(String::is_empty) {
            rows.pop();
        } else {
            break;
        }
    }
    rows.retain(|r| !r.is_empty());
    if rows.is_empty() {
        return Err(tr("the table is empty", lang).to_string());
    }

    let mut n = rows.iter().map(Vec::len).max().unwrap_or(0);
    for r in &mut rows {
        r.resize(n, String::new());
    }
    while n > 1 && rows.iter().all(|r| r[n - 1].is_empty()) {
        for r in &mut rows {
            r.pop();
        }
        n -= 1;
    }

    let mut spans = BTreeMap::new();
    let mut j = 0;
    while j < n {
        let mut k = j + 1;
        if !rows[0][j].is_empty() {
            while k < n && rows[0][k].is_empty() {
                k += 1;
            }
            if k - j > 1 {
                spans.insert(j, k - j);
            }
        }
        j = k;
    }

    let mut head = 1;
    if !spans.is_empty() && rows.len() > 2 {
        head = 2;
        let spanned: HashSet<usize> = spans
            .iter()
            .flat_map(|(&start, &w)| start..start + w)
            .collect();
        for c in 0..n {
            if !spanned.contains(&c) && !rows[0][c].is_empty() && rows[1][c].is_empty() {
                let moved = std::mem::take(&mut rows[0][c]);
                rows[1][c] = moved;
            }
        }
    }

    let body = &rows[head..];
    let mut align = Vec::with_capacity(n);
    let mut long = Vec::with_capacity(n);
    for c in 0..n {
        let mut saw_cell = false;
        let mut all_num = true;
        let mut max_w = 0usize;
        for r in body {
            let val = r[c].as_str();
            if !BLANKISH.contains(&val) {
                saw_cell = true;
                if all_num && !is_numeric(val) {
                    all_num = false;
                }
            }
            for line in py_splitlines(val) {
                max_w = max_w.max(display_width(line));
            }
        }
        align.push(if saw_cell && all_num { 'r' } else { 'l' });
        long.push(max_w > LONG);
    }

    Ok(Table {
        rows,
        head,
        spans,
        align,
        long,
    })
}

fn typ_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) fn to_typst(tb: &Table, source: &str) -> String {
    let cols = tb
        .long
        .iter()
        .map(|&lg| if lg { "1fr" } else { "auto" })
        .collect::<Vec<_>>()
        .join(", ");
    let aligns = tb
        .align
        .iter()
        .map(|&a| if a == 'r' { "right" } else { "left" })
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = vec![
        format!("// {MADE_BY} が {source} から作ったファイル。手で直さない（{source} を直す）。"),
        "#table(".to_string(),
        format!("  columns: ({cols},),"),
        format!("  align: ({aligns},),"),
        "  stroke: none,".to_string(),
        "  table.hline(),".to_string(),
    ];
    let ncols = tb.ncols();
    for (i, row) in tb.rows[..tb.head].iter().enumerate() {
        let mut cells = Vec::new();
        let mut c = 0;
        while c < ncols {
            let w = if i == 0 {
                tb.spans.get(&c).copied().unwrap_or(1)
            } else {
                1
            };
            let txt = if !row[c].is_empty() {
                format!("strong({})", typ_str(&row[c]))
            } else {
                "[]".to_string()
            };
            if w > 1 {
                cells.push(format!("table.cell(colspan: {w}, align: center, {txt})"));
            } else {
                cells.push(txt);
            }
            c += w;
        }
        out.push(format!("  {},", cells.join(", ")));
        if i == 0 && tb.head == 2 {
            for (&j, &w) in &tb.spans {
                out.push(format!(
                    "  table.hline(start: {j}, end: {}, stroke: 0.5pt),",
                    j + w
                ));
            }
        }
    }
    out.push("  table.hline(stroke: 0.5pt),".to_string());
    for row in &tb.rows[tb.head..] {
        let line = row.iter().map(|x| typ_str(x)).collect::<Vec<_>>().join(", ");
        out.push(format!("  {line},"));
    }
    out.push("  table.hline(),".to_string());
    out.push(")".to_string());
    out.push(String::new());
    out.join("\n")
}

fn tex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '\x00' => out.push_str(r"\textbackslash{}"),
            '&' => out.push_str(r"\&"),
            '%' => out.push_str(r"\%"),
            '$' => out.push_str(r"\$"),
            '#' => out.push_str(r"\#"),
            '_' => out.push_str(r"\_"),
            '{' => out.push_str(r"\{"),
            '}' => out.push_str(r"\}"),
            '~' => out.push_str(r"\textasciitilde{}"),
            '^' => out.push_str(r"\textasciicircum{}"),
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn to_latex(tb: &Table, source: &str) -> String {
    let nlong = tb.long.iter().filter(|&&b| b).count();
    let width = if nlong > 0 {
        format!("{:.2}", 0.8 / (nlong as f64))
    } else {
        String::new()
    };
    let mut spec = String::new();
    for (&a, &lg) in tb.align.iter().zip(&tb.long) {
        if lg {
            spec.push_str(&format!("p{{{width}\\linewidth}}"));
        } else {
            spec.push(a);
        }
    }

    let cell = |s: &str, c: usize| -> String {
        let sep = if tb.long[c] { r"\newline " } else { " " };
        py_splitlines(s)
            .into_iter()
            .map(tex_escape)
            .collect::<Vec<_>>()
            .join(sep)
    };

    let mut out = vec![
        format!("% {MADE_BY} が {source} から作ったファイル。手で直さない（{source} を直す）。"),
        format!("\\begin{{tabular}}{{{spec}}}"),
        r"\toprule".to_string(),
    ];
    let ncols = tb.ncols();
    for (i, row) in tb.rows[..tb.head].iter().enumerate() {
        let mut cells = Vec::new();
        let mut c = 0;
        while c < ncols {
            let w = if i == 0 {
                tb.spans.get(&c).copied().unwrap_or(1)
            } else {
                1
            };
            let txt = if !row[c].is_empty() {
                format!("\\textbf{{{}}}", cell(&row[c], c))
            } else {
                String::new()
            };
            if w > 1 {
                cells.push(format!("\\multicolumn{{{w}}}{{c}}{{{txt}}}"));
            } else {
                cells.push(txt);
            }
            c += w;
        }
        out.push(format!("{} \\\\", cells.join(" & ")));
        if i == 0 && tb.head == 2 {
            let rules = tb
                .spans
                .iter()
                .map(|(&j, &w)| format!("\\cmidrule(lr){{{}-{}}}", j + 1, j + w))
                .collect::<Vec<_>>()
                .join(" ");
            out.push(rules);
        }
    }
    out.push(r"\midrule".to_string());
    for row in &tb.rows[tb.head..] {
        let line = row
            .iter()
            .enumerate()
            .map(|(c, x)| cell(x, c))
            .collect::<Vec<_>>()
            .join(" & ");
        out.push(format!("{line} \\\\"));
    }
    out.push(r"\bottomrule".to_string());
    out.push(r"\end{tabular}".to_string());
    out.push(String::new());
    out.join("\n")
}

fn md_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '@' | '$' | '~' | '^' | '#' | '|' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn to_markdown(tb: &Table, source: &str) -> String {
    let ncols = tb.ncols();
    let head: Vec<String> = if tb.head == 2 {
        let mut group = vec![""; ncols];
        for (&j, &w) in &tb.spans {
            for slot in group.iter_mut().skip(j).take(w) {
                *slot = tb.rows[0][j].as_str();
            }
        }
        group
            .into_iter()
            .zip(&tb.rows[1])
            .map(|(g, s)| match (g.is_empty(), s.is_empty()) {
                (true, true) => String::new(),
                (true, false) => s.clone(),
                (false, true) => g.to_string(),
                (false, false) => format!("{g} {s}"),
            })
            .collect()
    } else {
        tb.rows[0].clone()
    };

    let fmt_row = |cells: &[String]| -> String {
        let inner = cells
            .iter()
            .map(|x| md_escape(x))
            .collect::<Vec<_>>()
            .join(" | ");
        format!("| {inner} |")
    };

    let rule = format!(
        "|{}|",
        tb.align
            .iter()
            .map(|&a| if a == 'r' { "---:" } else { ":---" })
            .collect::<Vec<_>>()
            .join("|")
    );
    let mut out = vec![
        format!("<!-- {MADE_BY} が {source} から作ったファイル。手で直さない（{source} を直す）。 -->"),
        String::new(),
        fmt_row(&head),
        rule,
    ];
    for r in &tb.rows[tb.head..] {
        out.push(fmt_row(r));
    }
    out.push(String::new());
    out.join("\n")
}

// ---------------------------------------------------------------- Staleness & discovery

fn diagram_dirs(cfg: &Config) -> Option<(PathBuf, PathBuf)> {
    let src = cfg.values.get("figure_src_dir").and_then(Value::as_str)?;
    let out = cfg.values.get("figure_dir").and_then(Value::as_str)?;
    Some((PathBuf::from(src), PathBuf::from(out)))
}

fn table_dirs(cfg: &Config) -> Option<(PathBuf, PathBuf)> {
    let src = cfg.values.get("table_src_dir").and_then(Value::as_str)?;
    let out = cfg.values.get("table_dir").and_then(Value::as_str)?;
    Some((PathBuf::from(src), PathBuf::from(out)))
}

/// Return `(out_dir, stale_sources)` for `figures/*.typ`.
fn stale_diagrams(cfg: &Config) -> Option<(PathBuf, Vec<PathBuf>)> {
    let (src_dir, out_dir) = diagram_dirs(cfg)?;
    if !src_dir.is_dir() {
        return Some((out_dir, Vec::new()));
    }
    let Ok(entries) = fs::read_dir(&src_dir) else {
        return Some((out_dir, Vec::new()));
    };

    let mut shared: Option<SystemTime> = None;
    let mut sources: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(".typ") {
            continue;
        }
        if name.starts_with('_') {
            if let Ok(m) = fs::metadata(&path).and_then(|m| m.modified()) {
                shared = Some(match shared {
                    Some(prev) if prev > m => prev,
                    _ => m,
                });
            }
        } else if !name.starts_with('.') {
            sources.push(path);
        }
    }
    sources.sort();

    let mut stale = Vec::new();
    for src in sources {
        let Ok(src_mtime) = fs::metadata(&src).and_then(|m| m.modified()) else {
            continue;
        };
        let newest = match shared {
            Some(s) if s > src_mtime => s,
            _ => src_mtime,
        };
        let Some(stem) = src.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let needs = [".pdf", ".png"].iter().any(|ext| {
            let out = out_dir.join(format!("{stem}{ext}"));
            match fs::metadata(&out).and_then(|m| m.modified()) {
                Ok(om) => om < newest,
                Err(_) => true,
            }
        });
        if needs {
            stale.push(src);
        }
    }
    Some((out_dir, stale))
}

/// Check whether `octavo/diagrams.py::stale` would remake any `figures/*.typ`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn diagrams_stale(cfg: &Config) -> bool {
    stale_diagrams(cfg).is_some_and(|(_, s)| !s.is_empty())
}

fn is_foreign_table(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let first = text.split('\n').next().unwrap_or("");
    !first.contains(MADE_BY) && !first.contains("octavo:placeholder")
}

/// Check whether `path` is a foreign table, reusing `cache` when `(mtime, len)` is unchanged.
fn is_foreign_cached(
    path: &Path,
    mtime: Option<SystemTime>,
    len: u64,
    cache: Option<&mut ForeignCache>,
) -> bool {
    if let Some(cache) = cache {
        if let Some(&(cm, cl, foreign)) = cache.get(path)
            && cm == mtime
            && cl == len
        {
            return foreign;
        }
        let foreign = is_foreign_table(path);
        cache.insert(path.to_path_buf(), (mtime, len, foreign));
        foreign
    } else {
        is_foreign_table(path)
    }
}

/// Inspect `tables/*.csv` once: returns `(out_dir, conflicts, stale)` using one stat per file.
fn inspect_tables(
    cfg: &Config,
    mut foreign_cache: Option<&mut ForeignCache>,
) -> Option<(PathBuf, Vec<PathBuf>, Vec<PathBuf>)> {
    let (src_dir, out_dir) = table_dirs(cfg)?;
    if !src_dir.is_dir() {
        return Some((out_dir, Vec::new(), Vec::new()));
    }
    let Ok(entries) = fs::read_dir(&src_dir) else {
        return Some((out_dir, Vec::new(), Vec::new()));
    };

    let mut sources: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.ends_with(".csv") && !name.starts_with('_') && !name.starts_with('.') {
            sources.push(path);
        }
    }
    sources.sort();

    let mut conflicts = Vec::new();
    let mut stale = Vec::new();
    for src in sources {
        let Some(stem) = src.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let src_mtime = fs::metadata(&src).and_then(|m| m.modified()).ok();
        let mut has_conflict = false;
        let mut is_stale = false;
        for ext in TABLE_FORMATS {
            let out = out_dir.join(format!("{stem}{ext}"));
            match fs::metadata(&out) {
                Ok(meta) => {
                    let om = meta.modified().ok();
                    if is_foreign_cached(&out, om, meta.len(), foreign_cache.as_deref_mut()) {
                        has_conflict = true;
                    }
                    match (src_mtime, om) {
                        (Some(sm), Some(om)) if om >= sm => {}
                        _ => is_stale = true,
                    }
                }
                Err(_) => {
                    is_stale = true;
                }
            }
        }
        if has_conflict {
            conflicts.push(src);
        } else if is_stale && src_mtime.is_some() {
            stale.push(src);
        }
    }

    Some((out_dir, conflicts, stale))
}

/// `figures/*.typ` not drawn since they changed (`octavo release` stops at them).
pub(crate) fn undrawn(cfg: &Config) -> Vec<PathBuf> {
    stale_diagrams(cfg).map(|(_, s)| s).unwrap_or_default()
}

/// `tables/*.csv` not made since they changed, whoever wrote what is there (`handtables.stale`).
pub(crate) fn unmade(cfg: &Config) -> Vec<PathBuf> {
    let Some((out_dir, conflicts, mut stale)) = inspect_tables(cfg, None) else { return Vec::new() };
    let time = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    let old = |src: &PathBuf| {
        let stem = src.file_stem().unwrap_or_default().to_string_lossy();
        TABLE_FORMATS.iter().any(|ext| time(&out_dir.join(format!("{stem}{ext}"))) < time(src))
    };
    stale.extend(conflicts.into_iter().filter(old));
    stale.sort();
    stale
}

/// Check whether `octavo/handtables.py::conflicts` or `stale` would act on any `tables/*.csv`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn tables_need_work(cfg: &Config) -> bool {
    inspect_tables(cfg, None).is_some_and(|(_, c, s)| !c.is_empty() || !s.is_empty())
}

// ---------------------------------------------------------------- Execution

/// Compile any stale `figures/*.typ` into `assets/figures/<stem>.{pdf,png}`.
/// Returns `Ok(report)` on success or `Err(report)` on the first failure.
pub(crate) fn run_diagrams(
    cfg: &Config,
    fonts: &Arc<FontStore>,
    lang: &str,
) -> Result<Vec<String>, Vec<String>> {
    let Some((out_dir, todo)) = stale_diagrams(cfg) else {
        return Ok(Vec::new());
    };
    if todo.is_empty() {
        return Ok(Vec::new());
    }

    let root = config::py_resolve(&cfg.root).unwrap_or_else(|_| cfg.root.clone());
    let pid = std::process::id();
    let mut report = Vec::new();
    let fig_tag = tr("[figure]", lang);

    for src in todo {
        let rel = cfg.rel(&src);
        let Some(stem) = src.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Err(e) = fs::create_dir_all(&out_dir) {
            report.push(format!(
                "{fig_tag} {}",
                tr_pairs("could not draw {file}", lang, &[("file", &rel)])
            ));
            report.push(format!("  {e}"));
            return Err(report);
        }
        let main = config::py_resolve(&src).unwrap_or_else(|_| src.clone());
        // Local cache so PDF and PNG share one layout without evicting manuscripts in preview.
        let mut docs: HashMap<typeset::Key, typeset::Doc> = HashMap::new();

        for (ext, ppi) in [(".pdf", None), (".png", Some(FIGURE_PPI))] {
            let dest = out_dir.join(format!("{stem}{ext}"));
            let tmp = out_dir.join(format!(".{stem}.{pid}{ext}"));
            let tmp_res = config::py_resolve(&tmp).unwrap_or_else(|_| tmp.clone());
            let req = typeset::Request {
                root: root.clone(),
                main: main.clone(),
                pdf: Some(tmp_res),
                cwd: Some(root.clone()),
                ppi,
                ..Default::default()
            };
            let ans = typeset::compile_in(&mut docs, &req, fonts);
            if ans.ok {
                if let Err(e) = fs::rename(&tmp, &dest) {
                    let _ = fs::remove_file(&tmp);
                    report.push(format!(
                        "{fig_tag} {}",
                        tr_pairs("could not draw {file}", lang, &[("file", &rel)])
                    ));
                    report.push(format!("  {e}"));
                    return Err(report);
                }
            } else {
                let _ = fs::remove_file(&tmp);
                report.push(format!(
                    "{fig_tag} {}",
                    tr_pairs("could not draw {file}", lang, &[("file", &rel)])
                ));
                for line in py_splitlines(py_strip(&ans.output))
                    .into_iter()
                    .filter(|l| !py_strip(l).is_empty())
                    .take(12)
                {
                    report.push(format!("  {line}"));
                }
                return Err(report);
            }
        }
        report.push(format!(
            "{fig_tag} {}",
            tr_pairs("drew {file} -> .pdf, .png", lang, &[("file", &rel)])
        ));
    }

    Ok(report)
}

/// Make any stale `tables/*.csv` into `assets/tables/<stem>.{typ,tex,md}`.
/// Returns `Ok(report)` on success or `Err(report)` on conflict or read/parse/write failure.
pub(crate) fn run_tables(
    cfg: &Config,
    lang: &str,
    mut foreign_cache: Option<&mut ForeignCache>,
) -> Result<Vec<String>, Vec<String>> {
    let Some((out_dir, clash, todo)) = inspect_tables(cfg, foreign_cache.as_deref_mut()) else {
        return Ok(Vec::new());
    };
    let tbl_tag = tr("[table]", lang);
    let mut report = Vec::new();

    if !clash.is_empty() {
        for src in clash {
            let rel = cfg.rel(&src);
            let name = src
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            report.push(format!(
                "{tbl_tag} {}",
                tr_pairs(
                    "{file} and the analysis both make the table {name} — rename one of them",
                    lang,
                    &[("file", &rel), ("name", &name)],
                )
            ));
        }
        return Err(report);
    }

    if todo.is_empty() {
        return Ok(report);
    }

    let pid = std::process::id();
    for src in todo {
        let rel = cfg.rel(&src);
        let Some(stem) = src.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let (text, enc) = match read_table_text(&src, lang) {
            Ok(v) => v,
            Err(why) => {
                report.push(format!(
                    "{tbl_tag} {}",
                    tr_pairs("could not read {file}: {why}", lang, &[("file", &rel), ("why", &why)])
                ));
                return Err(report);
            }
        };
        let tb = match parse_table(&text, lang) {
            Ok(tb) => tb,
            Err(why) => {
                report.push(format!(
                    "{tbl_tag} {}",
                    tr_pairs("could not read {file}: {why}", lang, &[("file", &rel), ("why", &why)])
                ));
                return Err(report);
            }
        };

        let rendered = [
            (".typ", to_typst(&tb, &rel)),
            (".tex", to_latex(&tb, &rel)),
            (".md", to_markdown(&tb, &rel)),
        ];
        for (ext, content) in rendered {
            let dest = out_dir.join(format!("{stem}{ext}"));
            let tmp = out_dir.join(format!(".{stem}{ext}.{pid}"));
            let write_res = fs::create_dir_all(&out_dir)
                .and_then(|()| fs::write(&tmp, content.as_bytes()))
                .and_then(|()| fs::rename(&tmp, &dest));
            if let Err(e) = write_res {
                let _ = fs::remove_file(&tmp);
                report.push(format!(
                    "{tbl_tag} {}",
                    tr_pairs(
                        "could not read {file}: {why}",
                        lang,
                        &[("file", &rel), ("why", &e.to_string())],
                    )
                ));
                return Err(report);
            }
            if let Some(cache) = foreign_cache.as_deref_mut()
                && let Ok(meta) = fs::metadata(&dest)
            {
                cache.insert(dest, (meta.modified().ok(), meta.len(), false));
            }
        }

        let note = if enc == Encoding::ShiftJis {
            format!(" {}", tr("(read as Shift_JIS)", lang))
        } else {
            String::new()
        };
        report.push(format!(
            "{tbl_tag} {}{note}",
            tr_pairs("made {file} -> .typ, .tex, .md", lang, &[("file", &rel)])
        ));
    }

    Ok(report)
}

fn format_diagrams_failure(report: &[String], lang: &str) -> String {
    format!(
        "{}\n\n{}\n",
        report.join("\n"),
        tr(
            "a figure could not be drawn, so this stops here (the PDF would show the old one). Fix the .typ above, then build again.",
            lang,
        )
    )
}

fn format_tables_failure(report: &[String], lang: &str) -> String {
    format!(
        "{}\n\n{}\n",
        report.join("\n"),
        tr(
            "a table could not be made, so this stops here (the PDF would show the old one). Fix the .csv above, then build again.",
            lang,
        )
    )
}

/// Port of `cli.py::run_diagrams(cfg, quiet=True)` for `octavo build --json`.
/// Returns `Err(stderr_text)` on failure.
pub(crate) fn run_diagrams_for_build(
    cfg: &Config,
    fonts: &Arc<FontStore>,
    lang: &str,
) -> Result<(), String> {
    match run_diagrams(cfg, fonts, lang) {
        Ok(_) => Ok(()),
        Err(report) => Err(format_diagrams_failure(&report, lang)),
    }
}

/// `== title ====`, as wide as the CLI's headings are.
pub(crate) fn rule(title: &str) -> String {
    let head = format!("== {title} ");
    let bar = 62usize.saturating_sub(head.chars().count()).max(4);
    head + &"=".repeat(bar)
}

/// Stale figures and tables made, and said as `cli.py::run_diagrams` / `run_tables` do. False: one could
/// not be made, and the command stops.
pub(crate) fn run_and_say(cfg: &Config, fonts: &Arc<FontStore>, quiet: bool, lang: &str) -> bool {
    let say = |title: &str, report: &[String]| {
        if !quiet && !report.is_empty() {
            println!("{}", rule(tr(title, lang)));
            for line in report {
                println!("  {line}");
            }
        }
    };
    // quietly, the report goes with the reason
    let failed = |text: String| {
        eprint!("{}", if quiet { text } else { format!("\n{}", text.trim_start_matches('\n')) });
        false
    };
    match run_diagrams(cfg, fonts, lang) {
        Ok(report) => say("Figures drawn in Typst", &report),
        Err(report) => {
            say("Figures drawn in Typst", &report);
            return failed(format_diagrams_failure(if quiet { &report } else { &[] }, lang));
        }
    }
    match run_tables(cfg, lang, None) {
        Ok(report) => say("Tables made by hand", &report),
        Err(report) => {
            say("Tables made by hand", &report);
            return failed(format_tables_failure(if quiet { &report } else { &[] }, lang));
        }
    }
    true
}

/// Run stale figures and tables for `octavo preview-server`.
/// On failure prints the quiet stderr text (matching Python) and returns the JSON `error` string.
pub(crate) fn run_for_preview(
    cfg: &Config,
    fonts: &Arc<FontStore>,
    lang: &str,
    foreign_cache: &mut ForeignCache,
) -> Result<(), String> {
    if let Err(stderr_text) = run_diagrams_for_build(cfg, fonts, lang) {
        eprint!("{stderr_text}");
        return Err(tr(
            "a figure or table could not be made (octavo build says why)",
            lang,
        )
        .to_string());
    }
    if let Err(report) = run_tables(cfg, lang, Some(foreign_cache)) {
        eprint!("{}", format_tables_failure(&report, lang));
        return Err(tr(
            "a figure or table could not be made (octavo build says why)",
            lang,
        )
        .to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("octavo-handmade-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn staleness_detects_missing_or_older_diagrams_and_tables() {
        let dir = temp_dir("stale");
        fs::create_dir_all(dir.join("figures")).unwrap();
        fs::create_dir_all(dir.join("tables")).unwrap();
        fs::create_dir_all(dir.join("assets/figures")).unwrap();
        fs::create_dir_all(dir.join("assets/tables")).unwrap();
        fs::write(dir.join("octavo.toml"), "lang = \"en\"\n").unwrap();

        let cfg = config::load(Some(&dir.join("octavo.toml"))).unwrap();
        assert!(!diagrams_stale(&cfg));
        assert!(!tables_need_work(&cfg));

        // Underscore-prefixed diagram is ignored when no regular diagram exists.
        fs::write(dir.join("figures/_shared.typ"), "// shared\n").unwrap();
        assert!(!diagrams_stale(&cfg));

        // Regular diagram without outputs is stale.
        fs::write(dir.join("figures/dag.typ"), "hi\n").unwrap();
        assert!(diagrams_stale(&cfg));

        // Outputs newer than source make it fresh.
        thread::sleep(Duration::from_millis(20));
        fs::write(dir.join("assets/figures/dag.pdf"), b"%PDF").unwrap();
        fs::write(dir.join("assets/figures/dag.png"), b"PNG").unwrap();
        assert!(!diagrams_stale(&cfg));

        // Updating a shared _*.typ partial makes regular diagrams stale again.
        thread::sleep(Duration::from_millis(20));
        fs::write(dir.join("figures/_shared.typ"), "// shared v2\n").unwrap();
        assert!(diagrams_stale(&cfg));
        thread::sleep(Duration::from_millis(20));
        fs::write(dir.join("assets/figures/dag.pdf"), b"%PDF").unwrap();
        fs::write(dir.join("assets/figures/dag.png"), b"PNG").unwrap();
        assert!(!diagrams_stale(&cfg));

        // CSV without outputs is stale.
        fs::write(dir.join("tables/t1.csv"), "a,b\n1,2\n").unwrap();
        assert!(tables_need_work(&cfg));

        // Foreign output (not made by octavo build) triggers conflict.
        thread::sleep(Duration::from_millis(20));
        fs::write(dir.join("assets/tables/t1.typ"), "// made by ov_table\n").unwrap();
        fs::write(dir.join("assets/tables/t1.tex"), "% octavo build\n").unwrap();
        fs::write(dir.join("assets/tables/t1.md"), "<!-- octavo build -->\n").unwrap();
        assert!(tables_need_work(&cfg));

        // Octavo-generated outputs newer than CSV are fresh.
        fs::write(dir.join("assets/tables/t1.typ"), "// octavo build\n").unwrap();
        assert!(!tables_need_work(&cfg));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn csv_reader_edge_cases_match_python() {
        assert_eq!(py_csv_read("").unwrap(), Vec::<Vec<String>>::new());
        assert_eq!(py_csv_read("\n").unwrap(), vec![Vec::<String>::new()]);
        assert_eq!(py_csv_read("\r").unwrap(), vec![Vec::<String>::new()]);
        assert_eq!(py_csv_read("\r\n").unwrap(), vec![Vec::<String>::new()]);
        assert_eq!(
            py_csv_read("a,\"b\n1,2\n").unwrap(),
            vec![vec!["a".to_string(), "b\n1,2\n".to_string()]]
        );
        assert_eq!(
            py_csv_read("\"a\"b,c").unwrap(),
            vec![vec!["ab".to_string(), "c".to_string()]]
        );
        assert_eq!(
            py_csv_read("a,b\r").unwrap(),
            vec![vec!["a".to_string(), "b".to_string()]]
        );
        assert_eq!(
            py_csv_read("a,b\rc,d\r").unwrap_err(),
            "new-line character seen in unquoted field - do you need to open the file with newline=''?"
        );
    }

    #[test]
    fn east_asian_width_and_splitlines_match_python() {
        assert_eq!(display_width(&"α".repeat(31)), 31);
        assert_eq!(display_width(&"①".repeat(16)), 16);
        assert_eq!(display_width(&"😀".repeat(16)), 32);
        assert_eq!(display_width(&"é".repeat(16)), 16);
        assert_eq!(display_width(&"あ".repeat(15)), 30);
        assert_eq!(display_width(&format!("{}ｱ", "あ".repeat(15))), 31);

        assert_eq!(py_splitlines(""), Vec::<&str>::new());
        assert_eq!(py_splitlines("a\nb\n"), vec!["a", "b"]);
        assert_eq!(py_splitlines("a\r\nb\rc\u{2028}d"), vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn cp932_decodes_microsoft_extensions_and_rejects_invalid() {
        // 髙 (0xEE 0xE0), 﨑 (0xED 0x95), 纊 (0xED 0x40), ① (0x87 0x40), ～ (0x81 0x60)
        let bytes = [0xEE, 0xE0, 0xED, 0x95, 0xED, 0x40, 0x87, 0x40, 0x81, 0x60];
        assert_eq!(decode_cp932(&bytes).as_deref(), Some("髙﨑纊①～"));
        assert_eq!(decode_cp932(&[0x81, 0x00]), None);
        assert_eq!(decode_cp932(&[0x81]), None);
    }

    #[test]
    fn odd_files_do_not_panic() {
        let dir = temp_dir("odd");
        fs::create_dir_all(dir.join("figures")).unwrap();
        fs::create_dir_all(dir.join("tables")).unwrap();
        fs::write(dir.join("octavo.toml"), "lang = \"en\"\n").unwrap();

        #[cfg(unix)]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;
            let bad_typ = dir.join("figures").join(OsStr::from_bytes(b"\xff.typ"));
            let _ = fs::write(&bad_typ, "hi\n");
            let bad_csv = dir.join("tables").join(OsStr::from_bytes(b"\xfe.csv"));
            let _ = fs::write(&bad_csv, "a,b\n1,2\n");
        }

        // Directory named like a CSV file should fail cleanly, not panic.
        fs::create_dir_all(dir.join("tables/dir.csv")).unwrap();
        let cfg = config::load(Some(&dir.join("octavo.toml"))).unwrap();
        assert!(!diagrams_stale(&cfg));
        assert!(run_tables(&cfg, "en", None).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_and_format_hand_tables() {
        // Merged headings make two heading rows.
        let grouped = ",2020年,,2024年,\n地域,人数,割合,人数,割合\n北部,120,0.31,135,0.33\n";
        let tb = parse_table(grouped, "en").unwrap();
        assert_eq!(tb.head, 2);
        assert_eq!(tb.spans, BTreeMap::from([(1, 2), (3, 2)]));
        assert_eq!(tb.align, vec!['l', 'r', 'r', 'r', 'r']);
        let typ = to_typst(&tb, "tables/x.csv");
        assert!(typ.contains("table.cell(colspan: 2, align: center, strong(\"2020年\"))"));
        assert!(typ.contains("table.hline(start: 3, end: 5, stroke: 0.5pt)"));
        let tex = to_latex(&tb, "tables/x.csv");
        assert!(tex.contains(r"\multicolumn{2}{c}{\textbf{2024年}}"));
        assert!(tex.contains(r"\cmidrule(lr){2-3} \cmidrule(lr){4-5}"));
        assert!(to_markdown(&tb, "x").contains("| 地域 | 2020年 人数 | 2020年 割合 |"));

        // Label over an empty cell moves down to row 2.
        let moved = parse_table("地域,2020年,\n,人数,割合\n北部,1,2\n", "en").unwrap();
        assert_eq!(moved.head, 2);
        assert_eq!(
            moved.rows[..2],
            vec![
                vec!["".to_string(), "2020年".to_string(), "".to_string()],
                vec!["地域".to_string(), "人数".to_string(), "割合".to_string()],
            ]
        );

        // Plain tables, ragged rows, long text columns, and numeric detection.
        let plain = parse_table("観点,A,B\n目的,短い\n\n罰則,あり,なし,\n\n", "en").unwrap();
        assert_eq!(plain.head, 1);
        assert!(plain.spans.is_empty());
        assert_eq!(
            plain.rows,
            vec![
                vec!["観点", "A", "B"],
                vec!["目的", "短い", ""],
                vec!["罰則", "あり", "なし"],
            ]
        );
        let long_csv = format!("観点,説明\n目的,{}\n", "とても長い説明の文章".repeat(4));
        let long = parse_table(&long_csv, "en").unwrap();
        assert_eq!(long.long, vec![false, true]);
        assert!(to_typst(&long, "x").contains("columns: (auto, 1fr,)"));
        let nums = parse_table("a,b\nx,\"1,234\"\ny,(0.05)\nz,−0.12***\nw,—\nv,12%\n", "en").unwrap();
        assert_eq!(nums.align, vec!['l', 'r']);

        // Cells are escaped as plain text in every format.
        let esc = parse_table("a,b\n\"say \"\"hi\"\" \\ #x\",\"@key *em* _u_ $5\"\n", "en").unwrap();
        assert!(to_typst(&esc, "x").contains(r#""say \"hi\" \\ #x""#));
        assert!(to_markdown(&esc, "x").contains(r"\@key \*em\* \_u\_ \$5"));
        assert!(to_latex(&esc, "x").contains(r"\_u\_ \$5"));
    }
}
