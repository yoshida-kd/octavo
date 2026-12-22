//! `octavo/values.py` (the parts the preprocessing uses).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;

#[cfg(test)]
use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};

use super::Msg;

// `{{name}}` / `{{ name : .3f }}`. Starting with an ASCII letter or `_` avoids LaTeX double braces
// like `\newcommand{\x}{{\bf y}}`.
pub(crate) static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\{\s*(?P<name>[A-Za-z_][\w.]*)\s*(?::(?P<spec>[^{}]*?))?\s*\}\}").unwrap()
});

/// Subset of Octavo's configuration used when formatting and reporting values.
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub values_dir: PathBuf,
    pub value_thousands_sep: bool,
    pub value_float_format: String,
}

/// A named value loaded from `assets/values/*.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Value {
    pub name: String,
    pub value: JsonValue,
    #[serde(default)]
    pub fmt: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub source: String,
}

// ---------------------------------------------------------------- code masking

fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '\x1c'..='\x1f'))
}

#[cfg(test)]
fn fancy_replace_all(
    re: &FancyRegex,
    text: &str,
    mut f: impl FnMut(&fancy_regex::Captures<'_>) -> String,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in re.captures_iter(text) {
        let caps = caps.expect("regex match");
        let m = caps.get(0).unwrap();
        out.push_str(&text[last..m.start()]);
        out.push_str(&f(&caps));
        last = m.end();
    }
    out.push_str(&text[last..]);
    out
}

/// Linear-time scanner equivalent to `(?sm)^([ \t]*)(`{3,}|~{3,})([^\n]*)\n(.*?)^\1\2[ \t]*$`.
/// Returns `(whole_start, whole_end, info_str)` for each non-overlapping fenced block.
fn find_plain_fences(text: &str) -> Vec<(usize, usize, &str)> {
    if !text.contains("```") && !text.contains("~~~") {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0;
    while pos <= len {
        let nl = bytes[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(len, |off| pos + off);
        lines.push((pos, nl));
        if nl == len {
            break;
        }
        pos = nl + 1;
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let (ls, le) = lines[i];
        let mut p = ls;
        while p < le && matches!(bytes[p], b' ' | b'\t') {
            p += 1;
        }
        let ws_end = p;
        if p + 3 <= le && matches!(bytes[p], b'`' | b'~') {
            let ch = bytes[p];
            let mut run_end = p + 1;
            while run_end < le && bytes[run_end] == ch {
                run_end += 1;
            }
            let run_len = run_end - ws_end;
            if run_len >= 3 && le < len {
                let mut matched: Option<(usize, usize)> = None;
                for k in (3..=run_len).rev() {
                    let prefix = &bytes[ls..ws_end + k];
                    for (j, &(cs, ce)) in lines.iter().enumerate().skip(i + 1) {
                        if ce - cs >= prefix.len()
                            && &bytes[cs..cs + prefix.len()] == prefix
                            && bytes[cs + prefix.len()..ce]
                                .iter()
                                .all(|&b| b == b' ' || b == b'\t')
                        {
                            matched = Some((j, k));
                            break;
                        }
                    }
                    if matched.is_some() {
                        break;
                    }
                }
                if let Some((close_idx, k)) = matched {
                    let close_end = lines[close_idx].1;
                    let info = &text[ws_end + k..le];
                    out.push((ls, close_end, info));
                    i = close_idx + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Byte ranges of the fenced code blocks `mask_code` hides (raw `{=…}` blocks are not hidden).
pub(crate) fn code_fences(text: &str) -> Vec<(usize, usize)> {
    find_plain_fences(text)
        .into_iter()
        .filter(|&(_, _, info)| !py_strip(info).starts_with("{="))
        .map(|(s, e, _)| (s, e))
        .collect()
}

/// Replace inline code spans matching `(`+)(?![`\n])[^\n]*?\1(?!`)` in linear time.
fn mask_inline_code_slice<'a>(text: &'a str, out: &mut String, kept: &mut Vec<&'a str>) {
    use std::fmt::Write;
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut last = 0;
    let mut i = 0;
    while i < len {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let mut end_open = i + 1;
        while end_open < len && bytes[end_open] == b'`' {
            end_open += 1;
        }
        let k = end_open - i;
        if end_open < len && bytes[end_open] != b'\n' {
            let mut p = end_open;
            let mut found_end: Option<usize> = None;
            while p < len && bytes[p] != b'\n' {
                if bytes[p] == b'`' {
                    let mut run_end = p + 1;
                    while run_end < len && bytes[run_end] == b'`' {
                        run_end += 1;
                    }
                    if run_end - p >= k {
                        found_end = Some(run_end);
                        break;
                    }
                    p = run_end;
                } else {
                    p += 1;
                }
            }
            if let Some(m_end) = found_end {
                out.push_str(&text[last..i]);
                let idx = kept.len();
                kept.push(&text[i..m_end]);
                let _ = write!(out, "\x00octavo-code-{idx}\x00");
                last = m_end;
                i = m_end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[last..]);
}

fn mask_inline_code(text: &str, kept: &mut Vec<String>) -> String {
    use std::fmt::Write;
    if !text.contains('`') {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut last = 0;
    let mut i = 0;
    while i < len {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let mut end_open = i + 1;
        while end_open < len && bytes[end_open] == b'`' {
            end_open += 1;
        }
        let k = end_open - i;
        if end_open < len && bytes[end_open] != b'\n' {
            // Find the first backtick run on the same line of length >= k.
            let mut p = end_open;
            let mut found_end: Option<usize> = None;
            while p < len && bytes[p] != b'\n' {
                if bytes[p] == b'`' {
                    let mut run_end = p + 1;
                    while run_end < len && bytes[run_end] == b'`' {
                        run_end += 1;
                    }
                    if run_end - p >= k {
                        found_end = Some(run_end);
                        break;
                    }
                    p = run_end;
                } else {
                    p += 1;
                }
            }
            if let Some(m_end) = found_end {
                out.push_str(&text[last..i]);
                let idx = kept.len();
                kept.push(text[i..m_end].to_string());
                let _ = write!(out, "\x00octavo-code-{idx}\x00");
                last = m_end;
                i = m_end;
                continue;
            }
        }
        // No match starting at `i`; advance by 1 (allowing a shorter suffix of this backtick run).
        i += 1;
    }
    if last == 0 {
        return text.to_string();
    }
    out.push_str(&text[last..]);
    out
}

/// Mask only non-raw fenced code blocks, leaving inline code untouched.
pub(crate) fn mask_fences_only(text: &str) -> std::borrow::Cow<'_, str> {
    use std::fmt::Write;
    let fences = code_fences(text);
    if fences.is_empty() {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (idx, (start, end)) in fences.into_iter().enumerate() {
        out.push_str(&text[last..start]);
        let _ = write!(out, "\x00octavo-code-{idx}\x00");
        last = end;
    }
    out.push_str(&text[last..]);
    std::borrow::Cow::Owned(out)
}

/// Mask only non-raw fenced code blocks, returning borrowed slices for `unmask_code_refs`.
pub(crate) fn mask_fences_refs<'a>(text: &'a str) -> (std::borrow::Cow<'a, str>, Vec<&'a str>) {
    use std::fmt::Write;
    let fences = code_fences(text);
    if fences.is_empty() {
        return (std::borrow::Cow::Borrowed(text), Vec::new());
    }
    let mut out = String::with_capacity(text.len());
    let mut kept = Vec::with_capacity(fences.len());
    let mut last = 0;
    for (start, end) in fences {
        out.push_str(&text[last..start]);
        let idx = kept.len();
        kept.push(&text[start..end]);
        let _ = write!(out, "\x00octavo-code-{idx}\x00");
        last = end;
    }
    out.push_str(&text[last..]);
    (std::borrow::Cow::Owned(out), kept)
}

/// Zero-copy-kept version of `mask_code`: borrows kept spans directly from `text`.
pub(crate) fn mask_code_refs<'a>(text: &'a str) -> (std::borrow::Cow<'a, str>, Vec<&'a str>) {
    use std::fmt::Write;
    let fences = code_fences(text);
    if fences.is_empty() && !text.contains('`') {
        return (std::borrow::Cow::Borrowed(text), Vec::new());
    }
    let mut out = String::with_capacity(text.len());
    let mut kept: Vec<&'a str> = Vec::new();
    let mut last = 0;
    for (start, end) in fences {
        let gap = &text[last..start];
        if gap.contains('`') {
            mask_inline_code_slice(gap, &mut out, &mut kept);
        } else {
            out.push_str(gap);
        }
        let idx = kept.len();
        kept.push(&text[start..end]);
        let _ = write!(out, "\x00octavo-code-{idx}\x00");
        last = end;
    }
    let tail = &text[last..];
    if tail.contains('`') {
        mask_inline_code_slice(tail, &mut out, &mut kept);
    } else {
        out.push_str(tail);
    }
    if kept.is_empty() {
        return (std::borrow::Cow::Borrowed(text), kept);
    }
    (std::borrow::Cow::Owned(out), kept)
}

/// Restore masked code spans produced by `mask_code_refs` or `mask_fences_refs`.
pub(crate) fn unmask_code_refs(text: &str, kept: &[&str]) -> String {
    const OPEN: &str = "\x00octavo-code-";
    if kept.is_empty() || !text.contains(OPEN) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        let after = &rest[at + OPEN.len()..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let index = after[..digits].parse::<usize>().ok();
        match (index, after[digits..].strip_prefix('\x00')) {
            (Some(i), Some(tail)) if i < kept.len() => {
                out.push_str(kept[i]);
                rest = tail;
            }
            _ => {
                out.push_str(OPEN);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Hide fenced code blocks (except raw `{=...}` passthrough blocks) and inline code spans.
/// Returns `(masked_text, kept)` for later restoration with `unmask_code`.
pub fn mask_code(text: &str) -> (String, Vec<String>) {
    use std::fmt::Write;
    let mut kept: Vec<String> = Vec::new();
    let fences = find_plain_fences(text);
    let after_fence = if fences.is_empty() {
        std::borrow::Cow::Borrowed(text)
    } else {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for (start, end, info) in fences {
            out.push_str(&text[last..start]);
            if py_strip(info).starts_with("{=") {
                // Raw passthrough block (`{=latex}`, `{=typst}`, ...): keep unmasked so values enter it.
                out.push_str(&text[start..end]);
            } else {
                let idx = kept.len();
                kept.push(text[start..end].to_string());
                let _ = write!(out, "\x00octavo-code-{idx}\x00");
            }
            last = end;
        }
        out.push_str(&text[last..]);
        std::borrow::Cow::Owned(out)
    };
    let masked = mask_inline_code(&after_fence, &mut kept);
    (masked, kept)
}

/// Restore masked code spans produced by `mask_code`.
pub fn unmask_code(text: &str, kept: &[String]) -> String {
    // One pass over the text: a replace per span was quadratic with many code spans.
    const OPEN: &str = "\x00octavo-code-";
    if kept.is_empty() || !text.contains(OPEN) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        let after = &rest[at + OPEN.len()..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let index = after[..digits].parse::<usize>().ok();
        match (index, after[digits..].strip_prefix('\x00')) {
            (Some(i), Some(tail)) if i < kept.len() => {
                out.push_str(&kept[i]);
                rest = tail;
            }
            _ => {
                out.push_str(OPEN);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------- value formatting

#[derive(Debug, Default)]
struct FormatSpec {
    fill: Option<char>,
    align: Option<char>,
    sign: Option<char>,
    coerce_zero: bool,
    alt: bool,
    zero_pad: bool,
    width: Option<usize>,
    grouping: Option<char>,
    precision: Option<usize>,
    ty: Option<char>,
}

fn is_align(c: char) -> bool {
    matches!(c, '<' | '>' | '=' | '^')
}

fn parse_format_spec(spec: &str) -> Result<FormatSpec, ()> {
    let chars: Vec<char> = spec.chars().collect();
    let mut i = 0;
    let mut out = FormatSpec::default();

    // [[fill]align]
    if i + 1 < chars.len() && is_align(chars[i + 1]) {
        out.fill = Some(chars[i]);
        out.align = Some(chars[i + 1]);
        i += 2;
    } else if i < chars.len() && is_align(chars[i]) {
        out.align = Some(chars[i]);
        i += 1;
    }

    // [sign]
    if i < chars.len() && matches!(chars[i], '+' | '-' | ' ') {
        out.sign = Some(chars[i]);
        i += 1;
    }

    // ["z"]
    if i < chars.len() && chars[i] == 'z' {
        out.coerce_zero = true;
        i += 1;
    }

    // ["#"]
    if i < chars.len() && chars[i] == '#' {
        out.alt = true;
        i += 1;
    }

    // ["0"]
    if i < chars.len() && chars[i] == '0' {
        out.zero_pad = true;
        i += 1;
    }

    // [width]
    let w_start = i;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    if i > w_start {
        let w: String = chars[w_start..i].iter().collect();
        out.width = Some(w.parse::<usize>().map_err(|_| ())?);
    }

    // [grouping_option]
    if i < chars.len() && matches!(chars[i], ',' | '_') {
        out.grouping = Some(chars[i]);
        i += 1;
    }

    // ["." precision]
    if i < chars.len() && chars[i] == '.' {
        i += 1;
        let p_start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i == p_start {
            return Err(());
        }
        let p: String = chars[p_start..i].iter().collect();
        out.precision = Some(p.parse::<usize>().map_err(|_| ())?);
    }

    // [type]
    if i < chars.len() {
        out.ty = Some(chars[i]);
        i += 1;
    }

    if i != chars.len() {
        return Err(());
    }
    Ok(out)
}

fn group_digits(digits: &str, sep: char, step: usize) -> String {
    if digits.len() <= step {
        return digits.to_string();
    }
    let rem = digits.len() % step;
    let mut out = String::with_capacity(digits.len() + digits.len() / step);
    let bytes = digits.as_bytes();
    if rem > 0 {
        out.push_str(&digits[..rem]);
    }
    let mut pos = rem;
    while pos < bytes.len() {
        if !out.is_empty() {
            out.push(sep);
        }
        out.push_str(&digits[pos..pos + step]);
        pos += step;
    }
    out
}

fn format_sign(is_neg: bool, sign: Option<char>) -> &'static str {
    if is_neg {
        "-"
    } else {
        match sign {
            Some('+') => "+",
            Some(' ') => " ",
            _ => "",
        }
    }
}

fn pad_and_align(
    prefix: &str,
    body: &str,
    width: usize,
    fill: char,
    align: char,
) -> String {
    let cur_len = prefix.chars().count() + body.chars().count();
    if cur_len >= width {
        return format!("{prefix}{body}");
    }
    let pad = width - cur_len;
    match align {
        '<' => format!("{prefix}{body}{}", std::iter::repeat_n(fill, pad).collect::<String>()),
        '>' => format!("{}{prefix}{body}", std::iter::repeat_n(fill, pad).collect::<String>()),
        '=' => format!("{prefix}{}{body}", std::iter::repeat_n(fill, pad).collect::<String>()),
        '^' => {
            let left = pad / 2;
            let right = pad - left;
            format!(
                "{}{prefix}{body}{}",
                std::iter::repeat_n(fill, left).collect::<String>(),
                std::iter::repeat_n(fill, right).collect::<String>()
            )
        }
        _ => format!("{prefix}{body}"),
    }
}

/// Apply zero-padding (with optional digit grouping) before alignment.
fn zero_pad_int_part(
    prefix_len: usize,
    int_digits: &str,
    tail: &str,
    width: usize,
    grouping: Option<char>,
    group_step: usize,
) -> String {
    let Some(sep) = grouping else {
        let cur = prefix_len + int_digits.len() + tail.len();
        if cur >= width {
            return int_digits.to_string();
        }
        let zeros = width - cur;
        return format!("{}{int_digits}", "0".repeat(zeros));
    };

    let grouped = group_digits(int_digits, sep, group_step);
    let target_int_width = width.saturating_sub(prefix_len + tail.len());
    if grouped.len() >= target_int_width {
        return grouped;
    }
    // Grow digit count until grouped representation reaches `target_int_width` without a leading sep.
    let mut digits = int_digits.to_string();
    loop {
        digits.insert(0, '0');
        let g = group_digits(&digits, sep, group_step);
        if g.len() >= target_int_width {
            return g;
        }
    }
}

fn normalize_scientific(rust_exp: &str, uppercase: bool, alt: bool) -> String {
    let (mantissa, exp_str) = rust_exp.split_once('e').expect("scientific notation has e");
    let exp_val: i32 = exp_str.parse().expect("exponent");
    let mantissa = if alt && !mantissa.contains('.') {
        format!("{mantissa}.")
    } else {
        mantissa.to_string()
    };
    let e_ch = if uppercase { 'E' } else { 'e' };
    let sign = if exp_val < 0 { '-' } else { '+' };
    format!("{mantissa}{e_ch}{sign}{:02}", exp_val.unsigned_abs())
}

fn strip_trailing_zeros(s: &str, keep_dot_and_one: bool) -> String {
    let Some((int_part, frac_part)) = s.split_once('.') else {
        return s.to_string();
    };
    let trimmed = frac_part.trim_end_matches('0');
    if trimmed.is_empty() {
        if keep_dot_and_one {
            format!("{int_part}.0")
        } else {
            int_part.to_string()
        }
    } else {
        format!("{int_part}.{trimmed}")
    }
}

/// Shift decimal point right by 2 places on a fixed-point string with >= 2 fractional digits.
/// Equivalent to exact base-10 multiplication by 100 before rounding.
fn shift_right_by_2(fixed: &str, alt: bool) -> String {
    let (int_part, frac_part) = fixed.split_once('.').expect("fixed has decimal point");
    let mut combined_int = String::with_capacity(int_part.len() + 2);
    combined_int.push_str(int_part);
    combined_int.push_str(&frac_part[..2]);
    let trimmed_int = combined_int.trim_start_matches('0');
    let new_int = if trimmed_int.is_empty() { "0" } else { trimmed_int };
    let new_frac = &frac_part[2..];
    if new_frac.is_empty() {
        if alt {
            format!("{new_int}.")
        } else {
            new_int.to_string()
        }
    } else {
        format!("{new_int}.{new_frac}")
    }
}

pub fn py_float_str(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_string();
    }
    let abs_x = x.abs();
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if abs_x == 0.0 {
        return format!("{sign}0.0");
    }
    // Python uses scientific notation for floats < 1e-4 or >= 1e16.
    if !(1e-4..1e16).contains(&abs_x) {
        let s = format!("{abs_x:e}");
        return format!("{sign}{}", normalize_scientific(&s, false, false));
    }
    let s = abs_x.to_string();
    if s.contains('.') || s.contains('e') {
        format!("{sign}{s}")
    } else {
        format!("{sign}{s}.0")
    }
}

/// Format an `f64` with a Python format specification (such as `"g"`, `".4f"`, `".0f"`).
pub(crate) fn format_py_float(x: f64, spec: &str) -> Result<String, ()> {
    let parsed = parse_format_spec(spec)?;
    format_float(x, &parsed)
}

fn format_float(x: f64, spec: &FormatSpec) -> Result<String, ()> {
    if !matches!(
        spec.ty,
        None | Some('f' | 'F' | 'e' | 'E' | 'g' | 'G' | '%')
    ) {
        return Err(());
    }

    let uppercase = matches!(spec.ty, Some('F' | 'E' | 'G'));
    let is_neg_raw = x.is_sign_negative();

    if x.is_nan() || x.is_infinite() {
        let sign = format_sign(is_neg_raw && !x.is_nan(), spec.sign);
        let word = match (x.is_nan(), uppercase) {
            (true, true) => "NAN",
            (true, false) => "nan",
            (false, true) => "INF",
            (false, false) => "inf",
        };
        let body = if spec.ty == Some('%') {
            format!("{word}%")
        } else {
            word.to_string()
        };
        let fill = spec.fill.unwrap_or(' ');
        let align = spec.align.unwrap_or('>');
        let width = spec.width.unwrap_or(0);
        return Ok(pad_and_align(sign, &body, width, fill, align));
    }

    let abs_x = x.abs();
    let (raw_body, suffix) = match spec.ty {
        Some('f' | 'F') => {
            let prec = spec.precision.unwrap_or(6);
            let mut s = format!("{abs_x:.prec$}");
            if spec.alt && prec == 0 {
                s.push('.');
            }
            (s, "")
        }
        Some('%') => {
            let prec = spec.precision.unwrap_or(6);
            let p = prec.checked_add(2).ok_or(())?;
            let fixed = format!("{abs_x:.p$}");
            (shift_right_by_2(&fixed, spec.alt), "%")
        }
        Some('e' | 'E') => {
            let prec = spec.precision.unwrap_or(6);
            let s = format!("{abs_x:.prec$e}");
            (normalize_scientific(&s, uppercase, spec.alt), "")
        }
        Some('g' | 'G') => {
            let prec = spec.precision.unwrap_or(6).max(1);
            let sci = format!("{abs_x:.p$e}", p = prec - 1);
            let (_, exp_str) = sci.split_once('e').unwrap();
            let exp: i32 = exp_str.parse().unwrap();
            let s = if (-4..prec as i32).contains(&exp) {
                let frac_digits = (prec as i32 - 1 - exp).max(0) as usize;
                let fixed = format!("{abs_x:.frac_digits$}");
                if spec.alt {
                    if frac_digits == 0 {
                        format!("{fixed}.")
                    } else {
                        fixed
                    }
                } else {
                    strip_trailing_zeros(&fixed, false)
                }
            } else {
                let norm = normalize_scientific(&sci, uppercase, spec.alt);
                if spec.alt {
                    norm
                } else {
                    let e_ch = if uppercase { 'E' } else { 'e' };
                    let (m, e) = norm.split_once(e_ch).unwrap();
                    format!("{}{e_ch}{e}", strip_trailing_zeros(m, false))
                }
            };
            (s, "")
        }
        None => match spec.precision {
            None => (py_float_str(abs_x), ""),
            Some(p) => {
                let prec = p.max(1);
                let sci = format!("{abs_x:.p$e}", p = prec - 1);
                let (_, exp_str) = sci.split_once('e').unwrap();
                let exp: i32 = exp_str.parse().unwrap();
                let s = if (-4..prec as i32).contains(&exp) {
                    let frac_digits = (prec as i32 - 1 - exp).max(0) as usize;
                    let fixed = format!("{abs_x:.frac_digits$}");
                    if spec.alt {
                        if frac_digits == 0 {
                            format!("{fixed}.")
                        } else {
                            fixed
                        }
                    } else {
                        strip_trailing_zeros(&fixed, true)
                    }
                } else {
                    let norm = normalize_scientific(&sci, false, spec.alt);
                    if spec.alt {
                        norm
                    } else {
                        let (m, e) = norm.split_once('e').unwrap();
                        format!("{}e{e}", strip_trailing_zeros(m, false))
                    }
                };
                (s, "")
            }
        },
        _ => unreachable!(),
    };

    let is_zero = raw_body
        .split(['e', 'E'])
        .next()
        .unwrap_or("")
        .chars()
        .all(|c| !c.is_ascii_digit() || c == '0');
    let is_neg = is_neg_raw && !(spec.coerce_zero && is_zero);
    let sign = format_sign(is_neg, spec.sign);

    // Split integer digits from the remainder (`.frac`, `e+...`, `%`) so grouping and zero-padding
    // only touch the integer part.
    let split_idx = raw_body
        .find(['.', 'e', 'E'])
        .unwrap_or(raw_body.len());
    let int_part = &raw_body[..split_idx];
    let tail = format!("{}{suffix}", &raw_body[split_idx..]);

    let width = spec.width.unwrap_or(0);
    if spec.zero_pad && spec.align.is_none() {
        let padded_int = zero_pad_int_part(sign.len(), int_part, &tail, width, spec.grouping, 3);
        return Ok(format!("{sign}{padded_int}{tail}"));
    }

    let grouped_int = match spec.grouping {
        Some(sep) => group_digits(int_part, sep, 3),
        None => int_part.to_string(),
    };
    let body = format!("{grouped_int}{tail}");
    let fill = spec.fill.unwrap_or(' ');
    let align = spec.align.unwrap_or('>');
    Ok(pad_and_align(sign, &body, width, fill, align))
}

fn format_int(n: i128, spec: &FormatSpec) -> Result<String, ()> {
    if matches!(spec.ty, Some('f' | 'F' | 'e' | 'E' | 'g' | 'G' | '%')) {
        return format_float(n as f64, spec);
    }
    if spec.precision.is_some() || spec.coerce_zero {
        return Err(());
    }
    if spec.ty == Some('c') {
        if spec.sign.is_some() || spec.alt || spec.grouping.is_some() || spec.zero_pad {
            return Err(());
        }
        let code = u32::try_from(n).map_err(|_| ())?;
        let ch = char::from_u32(code).ok_or(())?;
        let fill = spec.fill.unwrap_or(' ');
        let align = spec.align.unwrap_or('<');
        let width = spec.width.unwrap_or(0);
        return Ok(pad_and_align("", &ch.to_string(), width, fill, align));
    }

    let (digits, base_prefix, group_step) = match spec.ty {
        None | Some('d') => (n.unsigned_abs().to_string(), "", 3usize),
        Some('b') => (format!("{:b}", n.unsigned_abs()), if spec.alt { "0b" } else { "" }, 4),
        Some('o') => (format!("{:o}", n.unsigned_abs()), if spec.alt { "0o" } else { "" }, 4),
        Some('x') => (format!("{:x}", n.unsigned_abs()), if spec.alt { "0x" } else { "" }, 4),
        Some('X') => (format!("{:X}", n.unsigned_abs()), if spec.alt { "0X" } else { "" }, 4),
        _ => return Err(()),
    };

    if spec.grouping == Some(',') && group_step == 4 {
        return Err(());
    }

    let sign = format_sign(n < 0, spec.sign);
    let prefix = format!("{sign}{base_prefix}");
    let width = spec.width.unwrap_or(0);

    if spec.zero_pad && spec.align.is_none() {
        let padded = zero_pad_int_part(prefix.len(), &digits, "", width, spec.grouping, group_step);
        return Ok(format!("{prefix}{padded}"));
    }

    let body = match spec.grouping {
        Some(sep) => group_digits(&digits, sep, group_step),
        None => digits,
    };
    let fill = spec.fill.unwrap_or(' ');
    let align = spec.align.unwrap_or('>');
    Ok(pad_and_align(&prefix, &body, width, fill, align))
}

fn format_str(s: &str, spec: &FormatSpec) -> Result<String, ()> {
    if !matches!(spec.ty, None | Some('s'))
        || spec.sign.is_some()
        || spec.coerce_zero
        || spec.alt
        || spec.zero_pad
        || spec.grouping.is_some()
        || spec.align == Some('=')
    {
        return Err(());
    }
    let truncated: String = match spec.precision {
        Some(p) => s.chars().take(p).collect(),
        None => s.to_string(),
    };
    let fill = spec.fill.unwrap_or(' ');
    let align = spec.align.unwrap_or('<');
    let width = spec.width.unwrap_or(0);
    Ok(pad_and_align("", &truncated, width, fill, align))
}

fn py_format(v: &JsonValue, fmt: &str) -> Result<String, ()> {
    let spec = parse_format_spec(fmt)?;
    match v {
        JsonValue::Bool(b) => format_int(i128::from(*b), &spec),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                format_int(i128::from(i), &spec)
            } else if let Some(u) = n.as_u64() {
                format_int(i128::from(u), &spec)
            } else if let Some(f) = n.as_f64() {
                format_float(f, &spec)
            } else {
                Err(())
            }
        }
        JsonValue::String(s) => format_str(s, &spec),
        JsonValue::Null | JsonValue::Array(_) | JsonValue::Object(_) => Err(()),
    }
}

fn py_str(v: &JsonValue) -> String {
    match v {
        JsonValue::Null => "None".to_string(),
        JsonValue::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                py_float_str(f)
            } else {
                n.to_string()
            }
        }
        JsonValue::String(s) => s.clone(),
        JsonValue::Array(_) | JsonValue::Object(_) => v.to_string(),
    }
}

/// Format a single `Value` according to an inline `spec`, its own `fmt`, or `cfg` defaults.
pub fn render(val: &Value, spec: &str, cfg: &Config) -> String {
    let fmt = if !spec.is_empty() { spec } else { &val.fmt };
    let v = &val.value;
    if !fmt.is_empty() {
        return py_format(v, fmt).unwrap_or_else(|()| py_str(v));
    }
    match v {
        JsonValue::Bool(_) => py_str(v),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                if cfg.value_thousands_sep {
                    let sign = if i < 0 { "-" } else { "" };
                    format!("{sign}{}", group_digits(&i.unsigned_abs().to_string(), ',', 3))
                } else {
                    i.to_string()
                }
            } else if let Some(u) = n.as_u64() {
                if cfg.value_thousands_sep {
                    group_digits(&u.to_string(), ',', 3)
                } else {
                    u.to_string()
                }
            } else if let Some(f) = n.as_f64() {
                parse_format_spec(&cfg.value_float_format)
                    .and_then(|s| format_float(f, &s))
                    .unwrap_or_else(|()| py_float_str(f))
            } else {
                n.to_string()
            }
        }
        JsonValue::Array(items) => items.iter().map(py_str).collect::<Vec<_>>().join(", "),
        JsonValue::Null => String::new(),
        JsonValue::String(s) => s.clone(),
        JsonValue::Object(_) => py_str(v),
    }
}

/// Names of `{{…}}` placeholders referenced in `text`, ignoring plain code blocks and inline code.
/// Matches `octavo/values.py::referenced`.
pub fn referenced(text: &str) -> BTreeSet<String> {
    if !text.contains("{{") {
        return BTreeSet::new();
    }
    let (masked, _) = mask_code_refs(text);
    PLACEHOLDER
        .captures_iter(&masked)
        .map(|caps| caps["name"].to_string())
        .collect()
}

/// Replace `{{name}}` / `{{name:spec}}` placeholders outside code blocks and inline code.
/// Unknown names are left unchanged and returned sorted in the second element of the tuple.
pub fn substitute(
    text: &str,
    values: &BTreeMap<String, Value>,
    cfg: &Config,
    report: Option<&mut Vec<Msg>>,
) -> (String, Vec<String>) {
    if !text.contains("{{") {
        return (text.to_string(), Vec::new());
    }
    let (masked, kept) = mask_code_refs(text);
    let mut used: HashSet<String> = HashSet::new();
    let mut missing: BTreeSet<String> = BTreeSet::new();

    let replaced = PLACEHOLDER.replace_all(&masked, |caps: &regex::Captures<'_>| {
        let name = &caps["name"];
        let spec = caps.name("spec").map_or("", |m| py_strip(m.as_str()));
        let Some(val) = values.get(name) else {
            missing.insert(name.to_string());
            return caps[0].to_string();
        };
        used.insert(name.to_string());
        render(val, spec, cfg)
    });

    let out = match replaced {
        std::borrow::Cow::Borrowed(_) => text.to_string(),
        std::borrow::Cow::Owned(s) => unmask_code_refs(&s, &kept),
    };
    let missing_vec: Vec<String> = missing.into_iter().collect();
    if let Some(rep) = report {
        if !used.is_empty() {
            rep.push(Msg::new(
                Some("values"),
                "substituted {n}",
                [("n", json!(used.len()))],
            ));
        }
        let dir = cfg
            .values_dir
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        for name in &missing_vec {
            rep.push(Msg::new(
                Some("values][warning"),
                "{name} is not in {dir}/ (left as it is)",
                [
                    ("name", json!(format!("{{{{{name}}}}}"))) ,
                    ("dir", json!(dir)),
                ],
            ));
        }
    }
    (out, missing_vec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::cases::{check, s};
    use serde_json::json;

    #[test]
    fn mask_inline_code_matches_regex_on_edge_cases() {
        let re = FancyRegex::new(r"(`+)(?![`\n])[^\n]*?\1(?!`)").unwrap();
        for sample in [
            "plain text without ticks",
            "`a` and ``b`` and `c`",
            "``a` unmatched then `b`",
            "`a`` extra closing ticks",
            "```a`` triple then double",
            "``\n`across` newline",
            "日本語 `/*ol:10*/`{=typst} と `code` と ``x ` y``",
            "trailing `",
            "empty `` and ````",
        ] {
            let mut want_kept = Vec::new();
            let want = fancy_replace_all(&re, sample, |m| {
                let idx = want_kept.len();
                want_kept.push(m[0].to_string());
                format!("\x00octavo-code-{idx}\x00")
            });
            let mut got_kept = Vec::new();
            let got = mask_inline_code(sample, &mut got_kept);
            assert_eq!((got, got_kept), (want, want_kept), "sample={sample:?}");
        }
    }

    #[test]
    fn mask_code_as_python() {
        check("values.mask_code", |r| {
            let (text, kept) = mask_code(s(r, "text"));
            json!([text, kept])
        });
    }

    #[test]
    fn unmask_code_as_python() {
        check("values.unmask_code", |r| {
            let kept: Vec<String> = r["args"]["kept"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            json!(unmask_code(s(r, "text"), &kept))
        });
    }

    #[test]
    fn substitute_as_python() {
        check("values.substitute", |r| {
            let values: BTreeMap<String, Value> =
                serde_json::from_value(r["args"]["values"].clone()).unwrap();
            let cfg: Config =
                serde_json::from_value(r["args"]["cfg"]["__config__"].clone()).unwrap();
            let (out, _missing) = substitute(s(r, "text"), &values, &cfg, None);
            json!(out)
        });
    }

    #[test]
    fn unmask_roundtrip_and_format_specs() {
        let src = "before `{{x}}` and\n```py\n{{y}}\n```\n```{=latex}\n\\textbf{{{x}}}\n```\n";
        let (masked, kept) = mask_code(src);
        assert_eq!(kept.len(), 2);
        assert_eq!(unmask_code(&masked, &kept), src);

        let cfg = Config {
            values_dir: PathBuf::from("assets/values"),
            value_thousands_sep: true,
            value_float_format: ".3f".to_string(),
        };
        let mut vals = BTreeMap::new();
        vals.insert(
            "big".to_string(),
            Value {
                name: "big".to_string(),
                value: json!(12345.678),
                fmt: String::new(),
                note: String::new(),
                source: String::new(),
            },
        );
        vals.insert(
            "pct".to_string(),
            Value {
                name: "pct".to_string(),
                value: json!(0.29),
                fmt: String::new(),
                note: String::new(),
                source: String::new(),
            },
        );
        vals.insert(
            "neg".to_string(),
            Value {
                name: "neg".to_string(),
                value: json!(-1523),
                fmt: String::new(),
                note: String::new(),
                source: String::new(),
            },
        );

        let (out, missing) = substitute(
            "{{big:,.2f}} / {{pct:.1%}} / {{neg}} / {{missing_b}} / {{missing_a}}",
            &vals,
            &cfg,
            None,
        );
        assert_eq!(out, "12,345.68 / 29.0% / -1,523 / {{missing_b}} / {{missing_a}}");
        assert_eq!(missing, vec!["missing_a".to_string(), "missing_b".to_string()]);
    }
}
