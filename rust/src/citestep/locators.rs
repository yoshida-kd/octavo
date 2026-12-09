//! Locator and label extraction from pandoc citation suffixes, driven by the active CSL locale.

use std::collections::BTreeMap;

use crate::citeproc::{Locale, PandocInlines};
use crate::markdown::ast::Inline;

/// CSL locator term names.
const LOCATOR_TERMS: &[&str] = &[
    "act",
    "appendix",
    "article-locator",
    "book",
    "canon",
    "chapter",
    "column",
    "elocation",
    "equation",
    "figure",
    "folio",
    "issue",
    "line",
    "note",
    "opus",
    "page",
    "paragraph",
    "part",
    "rule",
    "scene",
    "section",
    "sub-verbo",
    "supplement",
    "table",
    "timestamp",
    "title-locator",
    "verse",
    "volume",
];

/// Map from lowercase locator label text (e.g. `"p."`, `"pp."`, `"chap."`, `"sec."`, `"§"`)
/// to canonical CSL locator term name (e.g. `"page"`, `"chapter"`, `"section"`).
#[derive(Debug, Clone)]
pub struct LocatorMap {
    /// Sorted longest-first so multi-word or longer prefixes (e.g. `pp.` before `p.`) match first.
    entries: Vec<(String, String)>,
}

impl LocatorMap {
    pub fn from_locale(locale: &Locale) -> Self {
        let mut map: BTreeMap<String, String> = BTreeMap::new();
        for &term_name in LOCATOR_TERMS {
            let Some(forms) = locale.terms.get(term_name) else {
                continue;
            };
            for (_term, text) in forms {
                let t = text.trim();
                if t.is_empty() {
                    continue;
                }
                let lower = t.to_lowercase();
                map.entry(lower.clone()).or_insert_with(|| term_name.to_string());
                if let Some(stripped) = lower.strip_suffix('.')
                    && !stripped.is_empty()
                {
                    map.entry(stripped.to_string())
                        .or_insert_with(|| term_name.to_string());
                }
            }
        }
        let mut entries: Vec<(String, String)> = map.into_iter().collect();
        entries.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        Self { entries }
    }
}

/// Split a citation's `suffix` into `(label, locator, remaining_suffix)`.
///
/// Mirrors pandoc's observed rules:
/// - Leading comma / spaces before a locator are consumed when a locator is found.
/// - Explicit `{...}` encloses a locator (with optional leading label inside the braces).
/// - A known locale label (like `p.`, `pp.`, `chap.`, `sec.`, `n.`, `para.`, `§`) followed by
///   a locator value extracts `(label, locator)` and leaves any trailing text as suffix.
/// - A bare locator starting with a digit (e.g. `12`, `5–7, emphasis added`, `2nd ed.`)
///   defaults to label `"page"`.
/// - If no locator is found, returns `(None, None, Some(original_suffix))`.
pub fn parse_suffix(
    suffix: &[Inline],
    loc_map: &LocatorMap,
) -> (Option<String>, Option<String>, Option<PandocInlines>) {
    if suffix.is_empty() {
        return (None, None, None);
    }

    // Flatten leading Str / Space tokens into a stream of (inline_index, char_offset_in_str)
    // so we can inspect leading plain text and slice the remainder cleanly without losing
    // formatting in any trailing suffix.
    let mut flat = String::new();
    let mut positions: Vec<(usize, usize)> = Vec::new(); // for each byte of `flat`: (inline idx, byte offset in Str or usize::MAX for Space)
    let mut plain_end_idx = 0usize;

    for (idx, il) in suffix.iter().enumerate() {
        match il {
            Inline::Str(s) => {
                for (b_off, ch) in s.char_indices() {
                    let len = ch.len_utf8();
                    flat.push(ch);
                    for k in 0..len {
                        positions.push((idx, b_off + k));
                    }
                }
                plain_end_idx = idx + 1;
            }
            Inline::Space | Inline::SoftBreak => {
                flat.push(' ');
                positions.push((idx, usize::MAX));
                plain_end_idx = idx + 1;
            }
            _ => break,
        }
    }

    let Some((label, locator, consumed_bytes)) = extract_from_str(&flat, loc_map) else {
        return (None, None, Some(PandocInlines(suffix.to_vec())));
    };

    // Build remaining suffix from `consumed_bytes` onward, tokenized into word/punct Strs as pandoc does
    let rem = tokenize_remaining(slice_inlines_from(suffix, &positions, consumed_bytes, plain_end_idx));
    let rem_opt = if rem.is_empty() {
        None
    } else {
        Some(PandocInlines(rem))
    };
    (Some(label), Some(locator), rem_opt)
}

/// Split `Inline::Str` elements in a post-locator suffix at alphanumeric vs punctuation boundaries,
/// matching pandoc's tokenized locator remainder (e.g. `"ed."` -> `[Str("ed"), Str(".")]`).
fn tokenize_remaining(ils: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(ils.len());
    for il in ils {
        match il {
            Inline::Str(s) => {
                let mut word = String::new();
                for ch in s.chars() {
                    if ch.is_alphanumeric() {
                        word.push(ch);
                    } else {
                        if !word.is_empty() {
                            out.push(Inline::Str(std::mem::take(&mut word)));
                        }
                        if ch == ' ' {
                            out.push(Inline::Space);
                        } else {
                            out.push(Inline::Str(ch.to_string()));
                        }
                    }
                }
                if !word.is_empty() {
                    out.push(Inline::Str(word));
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn slice_inlines_from(
    suffix: &[Inline],
    positions: &[(usize, usize)],
    byte_pos: usize,
    plain_end_idx: usize,
) -> Vec<Inline> {
    if byte_pos >= positions.len() {
        return suffix[plain_end_idx..].to_vec();
    }
    let (idx, off) = positions[byte_pos];
    let mut out = Vec::new();
    if off == usize::MAX {
        out.push(suffix[idx].clone());
    } else if let Inline::Str(s) = &suffix[idx]
        && off < s.len()
    {
        out.push(Inline::Str(s[off..].to_string()));
    }
    out.extend_from_slice(&suffix[idx + 1..]);
    out
}

fn is_loc_ws(c: char) -> bool {
    c == ' ' || c == '\t' || c == '\u{a0}'
}

fn skip_ws(s: &str, mut i: usize) -> usize {
    while let Some(c) = s[i..].chars().next() {
        if is_loc_ws(c) {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    i
}

/// Try to extract `(label, locator, consumed_byte_len)` from the leading plain text of a suffix.
fn extract_from_str(s: &str, loc_map: &LocatorMap) -> Option<(String, String, usize)> {
    let mut i = skip_ws(s, 0);
    // Optional leading comma (e.g. `[@a, p. 33]` -> `", p.\u{a0}33"`)
    if s[i..].starts_with(',') {
        i += 1;
        i = skip_ws(s, i);
    }

    // Case 1: explicit braces `{...}`
    if s[i..].starts_with('{') {
        let rest = &s[i + 1..];
        let close = rest.find('}')?;
        let inside = rest[..close].trim_matches(is_loc_ws);
        let consumed = i + 1 + close + 1;
        if inside.is_empty() {
            return None;
        }
        // Check if inside starts with a known locator label
        if let Some((label, after_label)) = match_label(inside, loc_map) {
            let loc = after_label.trim_matches(is_loc_ws).replace('\u{a0}', " ");
            if !loc.is_empty() {
                return Some((label, loc, consumed));
            }
        }
        return Some(("page".to_string(), inside.replace('\u{a0}', " "), consumed));
    }

    // Case 2: explicit locator label followed by locator text
    if let Some((label, after_label)) = match_label(&s[i..], loc_map) {
        let after_offset = s.len() - after_label.len();
        let loc_start = skip_ws(s, after_offset);
        // Must have whitespace (or symbol label like § / ¶ can be directly followed by digit)
        let had_ws = loc_start > after_offset;
        let label_text = &s[i..after_offset];
        let is_symbol = label_text.chars().all(|c| !c.is_alphanumeric() && c != '.');
        if (had_ws || is_symbol)
            && let Some((loc, loc_end)) = parse_locator_value(s, loc_start, true)
        {
            return Some((label, loc, loc_end));
        }
    }

    // Case 3: implicit page locator (must start with a digit)
    if let Some((loc, loc_end)) = parse_locator_value(s, i, false) {
        return Some(("page".to_string(), loc, loc_end));
    }

    None
}

/// Match a locator label at the start of `s`, ensuring it ends at a word boundary
/// (whitespace, end-of-string, or after a period/symbol).
fn match_label<'a>(s: &'a str, loc_map: &LocatorMap) -> Option<(String, &'a str)> {
    let lower = s.to_lowercase();
    for (pat, canonical) in &loc_map.entries {
        if let Some(rest_lower) = lower.strip_prefix(pat.as_str()) {
            let pat_len = lower.len() - rest_lower.len();
            // Ensure pat_len falls on a valid char boundary in `s` (handles case folding length diffs safely)
            if !s.is_char_boundary(pat_len) {
                continue;
            }
            let rest = &s[pat_len..];
            let pat_ends_alpha = pat.chars().last().is_some_and(char::is_alphanumeric);
            let next_char = rest.chars().next();
            let boundary_ok = if pat_ends_alpha {
                next_char.is_none_or(|c| is_loc_ws(c) || c == '.')
            } else {
                // Ends with `.` or symbol like `§`, `¶`
                next_char.is_none_or(|c| is_loc_ws(c) || c.is_ascii_digit())
            };
            if boundary_ok {
                return Some((canonical.clone(), rest));
            }
        }
    }
    None
}

/// Parse a locator value starting at `s[start..]`.
///
/// When `has_label` is true, Roman numerals (e.g. `iv`, `xii-xv`) and alphanumeric locator tokens
/// containing digits or Roman numerals are accepted; when `has_label` is false, the first token
/// must contain an ASCII digit (e.g. `12`, `5–7`, `2nd`, `12a`, `3.4`).
fn parse_locator_value(s: &str, start: usize, has_label: bool) -> Option<(String, usize)> {
    let rest = &s[start..];
    let first_ch = rest.chars().next()?;
    if first_ch == '{' {
        // Braced locator after a label (`p. {33, 35}`): pandoc does NOT treat this as braced locator
        return None;
    }

    // Consume the first locator token: digits/letters/internal punctuation (`.` `-` `–` `:` `/`)
    let first_tok_end = scan_locator_word(s, start, has_label)?;
    let first_tok = &s[start..first_tok_end];
    if !is_valid_locator_token(first_tok, has_label) {
        return None;
    }
    let mut end = first_tok_end;

    // Allow range / list continuations like `33-35`, `33–35`, `33, 35` ONLY when followed by
    // another valid locator token (not plain words like `, emphasis added`).
    loop {
        let save = end;
        let ws_end = skip_ws(s, end);
        let after = &s[ws_end..];
        if let Some(ch) = after.chars().next()
            && matches!(ch, '-' | '\u{2013}' | ',')
        {
            let next_start = skip_ws(s, ws_end + ch.len_utf8());
            if let Some(next_end) = scan_locator_word(s, next_start, has_label) {
                let next_tok = &s[next_start..next_end];
                if is_valid_locator_token(next_tok, has_label) {
                    end = next_end;
                    continue;
                }
            }
        }
        end = save;
        break;
    }

    let loc = s[start..end].replace('\u{a0}', " ");
    if loc.is_empty() {
        None
    } else {
        Some((loc, end))
    }
}

fn scan_locator_word(s: &str, start: usize, _has_label: bool) -> Option<usize> {
    let mut i = start;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        let ch = s[i..].chars().next()?;
        if ch.is_alphanumeric() {
            i += ch.len_utf8();
        } else if matches!(ch, '-' | '\u{2013}' | '.' | ':' | '/') {
            // Only keep internal punctuation if followed by an alphanumeric character
            let next_i = i + ch.len_utf8();
            if s[next_i..].chars().next().is_some_and(char::is_alphanumeric) {
                i = next_i;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    if i > start { Some(i) } else { None }
}

fn is_valid_locator_token(tok: &str, has_label: bool) -> bool {
    if tok.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    if has_label {
        // Accept Roman numerals (e.g. `iv`, `xii`, `iv-vi`) when preceded by an explicit label
        let parts = tok.split(['-', '\u{2013}']);
        return parts.into_iter().all(|p| !p.is_empty() && is_roman_numeral(p));
    }
    false
}

fn is_roman_numeral(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| matches!(c.to_ascii_lowercase(), 'i' | 'v' | 'x' | 'l' | 'c' | 'd' | 'm'))
}
