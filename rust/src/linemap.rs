//! Line map sidecars (`<file>.typ.octavo-lines.json`) mapping generated `.typ` lines back to
//! the original manuscript `.md` lines (1-based, front matter included).
//!
//! Sidecar JSON format:
//! ```json
//! {
//!   "source": "/abs/path/to/manuscript.md",
//!   "sha256": "<hex sha256 of the .typ bytes as written>",
//!   "lines": [[typ_line, md_line], [typ_line2, md_line2, "/abs/path/to/other.md"]]
//! }
//! ```
//! Entries in `lines` are 1-based and sorted by `typ_line`. An entry `[t, m]` means line `t` of
//! the `.typ` came from line `m` of `source`, and line `t + k` came from `m + k` until the next
//! entry. When one `.typ` mixes multiple manuscript files, an entry may carry an optional third
//! string element `[t, m, "<source path>"]` overriding `"source"` for that run.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static FENCE_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)(`{3,}|~{3,})(.*)$").unwrap());
static HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)(#{1,6})([ \t]+)(.+)$").unwrap());
static REFERENCES_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(#{1,3}) (?:References|Bibliography|Works Cited|参考文献|引用文献|文献)\s*$")
        .unwrap()
});
static LIST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)([-*+]|\d+[.)])(\s+)").unwrap());
static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*>[ \t]*)(.*)$").unwrap());
static FOOTNOTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[\^[^\]\s]+\]:[ \t]+").unwrap());
static TABLE_SEP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\s|:-]+$").unwrap());
// Lines that are not plain text at their start (note: `{{` is allowed so value paragraphs map).
static SKIP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(#|!\[|\||:::|<|\\|\$\$|\[\^|>|---|\*\*\*|```|~~~|: )").unwrap()
});
static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/\*ol:(\d+)\*/").unwrap());
static INLINE_MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`/\*ol:\d+\*/`\{=typst\}").unwrap());

/// One entry in the sidecar's `"lines"` array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEntry {
    pub typ_line: usize,
    pub md_line: usize,
    /// Optional per-run source override serialized as a third element `[t, m, source]`.
    pub source: Option<String>,
}

/// Sidecar path beside `typ`: `<file>.typ.octavo-lines.json`.
pub fn sidecar_path(typ: &Path) -> PathBuf {
    let mut os: OsString = typ.as_os_str().to_os_string();
    os.push(".octavo-lines.json");
    PathBuf::from(os)
}

/// Remove any stale sidecar beside `typ`.
pub fn remove_sidecar(typ: &Path) {
    let _ = fs::remove_file(sidecar_path(typ));
}

/// Hex-encoded SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Strip any inline line-map marks (`` `/*ol:N*/`{=typst} ``) from `s`.
pub fn strip_inline_marks(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains("/*ol:") {
        return std::borrow::Cow::Borrowed(s);
    }
    INLINE_MARK.replace_all(s, "")
}

/// Strip a single leading inline line-map mark from `s`, if present.
pub fn strip_leading_inline_mark(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix("`/*ol:")
        && let Some(end) = rest.find("*/`{=typst}")
        && rest[..end].bytes().all(|b| b.is_ascii_digit())
    {
        return &rest[end + "*/`{=typst}".len()..];
    }
    s
}

fn inline_mark(line: usize) -> String {
    format!("`/*ol:{line}*/`{{=typst}}")
}

struct FenceState {
    ch: char,
    len: usize,
    mark_lines: bool,
    prev_blank: bool,
}

fn is_fence_close(line: &str, ch: char, len: usize) -> bool {
    let trimmed = line.trim();
    if trimmed.len() < len {
        return false;
    }
    trimmed.chars().all(|c| c == ch)
}

/// Insert `/*ol:<line>*/` marks into `raw` (1-based line numbers, front matter included) for the
/// internal line-map pass. Returns `None` if `raw` already contains `/*ol:`.
pub fn insert_marks(raw: &str, skip_h1: bool, is_slides: bool) -> Option<String> {
    insert_marks_in_range(raw, skip_h1, is_slides, None)
}

/// Same as `insert_marks`, optionally restricting mark insertion to lines within the inclusive
/// 1-based range `line_range` (used for a single lecture session so lines outside the session
/// are left untouched while fence/comment/math state is still tracked accurately).
pub fn insert_marks_in_range(
    raw: &str,
    skip_h1: bool,
    is_slides: bool,
    line_range: Option<(usize, usize)>,
) -> Option<String> {
    if raw.contains("/*ol:") {
        return None;
    }
    let lines: Vec<&str> = raw.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut start = 0;
    if lines.first().is_some_and(|l| l.trim() == "---")
        && let Some(end) = (1..lines.len()).find(|&k| matches!(lines[k].trim(), "---" | "..."))
    {
        out.extend(lines[..=end].iter().map(|l| l.to_string()));
        start = end + 1;
    }

    let mut fence: Option<FenceState> = None;
    let mut comment = false;
    let mut in_math = false;
    let mut prev_blank = true;

    for (k, &line) in lines.iter().enumerate().skip(start) {
        let n = k + 1;
        let in_range = line_range.is_none_or(|(lo, hi)| n >= lo && n <= hi);

        if let Some(ref mut f) = fence {
            if is_fence_close(line, f.ch, f.len) {
                out.push(line.to_string());
                fence = None;
                prev_blank = false;
                continue;
            }
            if line.trim().is_empty() {
                out.push(line.to_string());
                f.prev_blank = true;
            } else if in_range
                && f.mark_lines
                && (f.prev_blank || (is_slides && line.trim_start().starts_with('#')))
            {
                out.push(format!("{line}/*ol:{n}*/"));
                f.prev_blank = false;
            } else {
                out.push(line.to_string());
                f.prev_blank = false;
            }
            continue;
        }

        if comment {
            out.push(line.to_string());
            if line.contains("-->") {
                comment = false;
            }
            continue;
        }

        if in_math {
            out.push(line.to_string());
            if line.contains("$$") {
                in_math = false;
            }
            prev_blank = false;
            continue;
        }

        let trimmed_start = line.trim_start();
        let first_byte = trimmed_start.as_bytes().first().copied();

        if matches!(first_byte, Some(b'`' | b'~'))
            && let Some(c) = FENCE_OPEN.captures(line)
        {
            let marker = &c[2];
            let info = &c[3];
            let ch = marker.chars().next().unwrap_or('`');
            // Backtick code fences cannot have backticks in their info string (otherwise inline code).
            if ch != '`' || !info.contains('`') {
                let info_trim = info.trim();
                let is_other_raw = info_trim.starts_with("{=") && !info_trim.starts_with("{=typst}");
                fence = Some(FenceState {
                    ch,
                    len: marker.len(),
                    mark_lines: !is_other_raw,
                    prev_blank: true,
                });
                out.push(line.to_string());
                prev_blank = false;
                continue;
            }
        }

        if first_byte == Some(b'<') && trimmed_start.starts_with("<!--") && !line.contains("-->") {
            comment = true;
            out.push(line.to_string());
            continue;
        }

        if trimmed_start.is_empty() {
            out.push(line.to_string());
            prev_blank = true;
            continue;
        }

        // Display math block (`$$ ... $$` single-line or multi-line).
        if first_byte == Some(b'$')
            && let Some(rest) = trimmed_start.strip_prefix("$$")
        {
            let lead_len = line.len() - trimmed_start.len();
            let lead = &line[..lead_len];
            if rest.contains("$$") {
                if in_range {
                    out.push(format!("{lead}{}{trimmed_start}", inline_mark(n)));
                } else {
                    out.push(line.to_string());
                }
            } else {
                if in_range {
                    let target_n = if rest.trim().is_empty()
                        && k + 1 < lines.len()
                        && !lines[k + 1].trim().starts_with("$$")
                    {
                        n + 1
                    } else {
                        n
                    };
                    out.push(format!("{lead}{}{trimmed_start}", inline_mark(target_n)));
                } else {
                    out.push(line.to_string());
                }
                in_math = true;
            }
            prev_blank = false;
            continue;
        }

        if !in_range {
            out.push(line.to_string());
            prev_blank = matches!(first_byte, Some(b'#')) || trimmed_start.starts_with(":::");
            continue;
        }

        // ATX headings (skip H1 when slicing sessions; skip References headings dropped by md.rs).
        if first_byte == Some(b'#')
            && let Some(c) = HEADING.captures(line)
        {
            let hashes = &c[2];
            if !(hashes.len() == 1 && skip_h1) && !REFERENCES_LINE.is_match(line) {
                out.push(format!("{}{}{}{}{}", &c[1], hashes, &c[3], inline_mark(n), &c[4]));
            } else {
                out.push(line.to_string());
            }
            prev_blank = true;
            continue;
        }

        // List items.
        if matches!(first_byte, Some(b'-' | b'*' | b'+' | b'0'..=b'9'))
            && let Some(m) = LIST.find(line)
        {
            let rest = &line[m.end()..];
            if !rest.trim().is_empty() && !SKIP.is_match(rest) {
                out.push(format!("{}{}{rest}", &line[..m.end()], inline_mark(n)));
            } else {
                out.push(line.to_string());
            }
            prev_blank = false;
            continue;
        }

        // Blockquotes.
        if first_byte == Some(b'>')
            && let Some(c) = QUOTE.captures(line)
        {
            let prefix = &c[1];
            let rest = &c[2];
            if prev_blank && !rest.trim().is_empty() && !SKIP.is_match(rest) {
                out.push(format!("{prefix}{}{rest}", inline_mark(n)));
            } else {
                out.push(line.to_string());
            }
            prev_blank = false;
            continue;
        }

        // Pipe table rows (skip alignment separator rows).
        if first_byte == Some(b'|') {
            let trimmed = line.trim();
            if trimmed.ends_with('|') && trimmed.len() >= 2 && !TABLE_SEP.is_match(trimmed) {
                if let Some(pipe_pos) = line.find('|') {
                    let after = pipe_pos + 1;
                    let ws_len = line[after..]
                        .bytes()
                        .take_while(|&b| b == b' ' || b == b'\t')
                        .count();
                    let ins = after + ws_len;
                    out.push(format!("{}{}{}", &line[..ins], inline_mark(n), &line[ins..]));
                } else {
                    out.push(line.to_string());
                }
                prev_blank = false;
                continue;
            }
        }

        // Lone figure (`![caption](path)` — skip empty alt `![]` so it stays inline).
        if prev_blank && trimmed_start.starts_with("![") && !trimmed_start.starts_with("![]") {
            let lead_len = line.len() - trimmed_start.len();
            if lead_len < 4 && !line[..lead_len].contains('\t') {
                out.push(format!(
                    "{}![{}{}",
                    &line[..lead_len],
                    inline_mark(n),
                    &trimmed_start[2..]
                ));
                prev_blank = false;
                continue;
            }
        }

        // Footnote definitions.
        if first_byte == Some(b'[')
            && trimmed_start.starts_with("[^")
            && let Some(m) = FOOTNOTE.find(line)
        {
            out.push(format!("{}{}{}", &line[..m.end()], inline_mark(n), &line[m.end()..]));
            prev_blank = false;
            continue;
        }

        // Plain paragraphs (allow up to 3 leading spaces so indented div/notes bodies map without
        // colliding with 4-space indented code blocks).
        let lead_len = line.len() - trimmed_start.len();
        if prev_blank
            && lead_len < 4
            && !line[..lead_len].contains('\t')
            && !SKIP.is_match(trimmed_start)
        {
            out.push(format!("{}{}{trimmed_start}", &line[..lead_len], inline_mark(n)));
            prev_blank = false;
            continue;
        }

        out.push(line.to_string());
        prev_blank = trimmed_start.starts_with(":::");
    }

    Some(out.join("\n"))
}

fn unbackslash(s: &str) -> String {
    s.replace('\\', "")
}

/// Extract verified `(typ_line, md_line)` entries by comparing the real `unmarked` `.typ` text
/// against the internal `marked` `.typ` text. Returns `None` if line counts or line contents
/// diverge (so a wrong sidecar is never written).
pub fn extract(unmarked: &str, marked: &str) -> Option<Vec<LineEntry>> {
    let u_lines: Vec<&str> = unmarked.split('\n').collect();
    let m_lines: Vec<&str> = marked.split('\n').collect();
    if u_lines.len() != m_lines.len() {
        return None;
    }

    let mut entries: Vec<LineEntry> = Vec::new();
    for (idx, (&u, &m)) in u_lines.iter().zip(m_lines.iter()).enumerate() {
        if !m.contains("/*ol:") {
            if m != u && unbackslash(m) != unbackslash(u) {
                return None;
            }
            continue;
        }
        let first_md = MARK
            .captures(m)
            .and_then(|c| c[1].parse::<usize>().ok())?;
        let stripped = MARK.replace_all(m, "");
        if stripped.as_ref() != u && unbackslash(&stripped) != unbackslash(u) {
            return None;
        }
        entries.push(LineEntry {
            typ_line: idx + 1,
            md_line: first_md,
            source: None,
        });
    }
    Some(entries)
}

/// Shift line-map entries after `slidecuts` inserts 3-line continuation headings at each 0-based
/// index in `inserted_at` (in order of insertion).
pub fn shift_entries(entries: &mut [LineEntry], inserted_at: &[usize]) {
    for &at in inserted_at {
        let cutoff = at + 1;
        for e in entries.iter_mut() {
            if e.typ_line >= cutoff {
                e.typ_line += 3;
            }
        }
    }
}

fn format_sidecar(source: &str, sha256: &str, entries: &[LineEntry]) -> String {
    let lines_val: Vec<Value> = entries
        .iter()
        .map(|e| match &e.source {
            Some(s) => json!([e.typ_line, e.md_line, s]),
            None => json!([e.typ_line, e.md_line]),
        })
        .collect();
    let obj = json!({
        "source": source,
        "sha256": sha256,
        "lines": lines_val,
    });
    format!("{obj}\n")
}

fn write_atomic_if_changed(path: &Path, text: &str) {
    if fs::read_to_string(path).is_ok_and(|cur| cur == text) {
        return;
    }
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

/// Write `<typ>.octavo-lines.json` beside `typ`, documenting the source manuscript, the SHA-256
/// of the written `.typ` bytes, and the 1-based `[typ_line, md_line]` (or `[typ_line, md_line,
/// source]` when overriding `"source"`) line-map entries.
pub fn write_sidecar(typ: &Path, source: &Path, typ_text: &str, entries: &[LineEntry]) {
    if entries.is_empty() {
        remove_sidecar(typ);
        return;
    }
    let sha = sha256_hex(typ_text.as_bytes());
    let src_str = source.to_string_lossy().into_owned();
    let body = format_sidecar(&src_str, &sha, entries);
    write_atomic_if_changed(&sidecar_path(typ), &body);
}

/// Update an existing sidecar after `slidecuts` rewrites `typ` from `old_text` to `new_text` by
/// inserting 3 lines at each 0-based index in `inserted_at`. Removes the sidecar if it does not
/// match `old_text` or cannot be parsed.
pub fn shift_sidecar(typ: &Path, old_text: &str, new_text: &str, inserted_at: &[usize]) {
    let side = sidecar_path(typ);
    if !side.is_file() {
        return;
    }
    let Ok(raw) = fs::read_to_string(&side) else {
        remove_sidecar(typ);
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        remove_sidecar(typ);
        return;
    };
    let old_sha = sha256_hex(old_text.as_bytes());
    let Some(source) = val.get("source").and_then(Value::as_str) else {
        remove_sidecar(typ);
        return;
    };
    if val.get("sha256").and_then(Value::as_str) != Some(old_sha.as_str()) {
        remove_sidecar(typ);
        return;
    }
    let Some(arr) = val.get("lines").and_then(Value::as_array) else {
        remove_sidecar(typ);
        return;
    };
    let mut entries = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(row) = item.as_array() else {
            remove_sidecar(typ);
            return;
        };
        let (Some(t), Some(m)) = (
            row.first().and_then(Value::as_u64),
            row.get(1).and_then(Value::as_u64),
        ) else {
            remove_sidecar(typ);
            return;
        };
        let override_src = row.get(2).and_then(Value::as_str).map(str::to_string);
        entries.push(LineEntry {
            typ_line: t as usize,
            md_line: m as usize,
            source: override_src,
        });
    }
    shift_entries(&mut entries, inserted_at);
    let new_sha = sha256_hex(new_text.as_bytes());
    let body = format_sidecar(source, &new_sha, &entries);
    write_atomic_if_changed(&side, &body);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_raw_code_math_headings_lists_and_paragraphs() {
        let md = "\
---
title: Paper
---

# Intro {#sec-intro}

First paragraph
on two lines.

- an item
- another

```{=typst}
#let ok = 1
#nosuchfunc()
```

```python
x = 1
```

$$
a + b
$$ {#eq-sum}

Last paragraph.
";
        let marked = insert_marks(md, false, false).expect("should mark");
        assert_eq!(marked.split('\n').count(), md.split('\n').count());
        assert!(marked.contains("# `/*ol:5*/`{=typst}Intro {#sec-intro}"));
        assert!(marked.contains("`/*ol:7*/`{=typst}First paragraph"));
        assert!(marked.contains("- `/*ol:10*/`{=typst}an item"));
        assert!(marked.contains("#let ok = 1/*ol:14*/"));
        assert!(marked.contains("#nosuchfunc()\n```"));
        assert!(marked.contains("x = 1/*ol:19*/"));
        assert!(marked.contains("`/*ol:23*/`{=typst}$$"));
        assert!(marked.contains("`/*ol:26*/`{=typst}Last paragraph."));
    }

    #[test]
    fn refuses_if_source_contains_marker_prefix() {
        assert!(insert_marks("text /*ol:1*/ more\n", false, false).is_none());
    }

    #[test]
    fn extract_verifies_lines_and_allows_escape_differences() {
        let unmarked = "= Intro\n\\-1 is negative\n#let ok = 1\n#nosuchfunc()\n";
        let marked = "= /*ol:5*/Intro\n/*ol:7*/-1 is negative\n#let ok = 1/*ol:14*/\n#nosuchfunc()\n";
        let entries = extract(unmarked, marked).expect("should extract");
        assert_eq!(
            entries,
            vec![
                LineEntry { typ_line: 1, md_line: 5, source: None },
                LineEntry { typ_line: 2, md_line: 7, source: None },
                LineEntry { typ_line: 3, md_line: 14, source: None },
            ]
        );
        // Divergent line count -> None
        assert!(extract("a\nb\n", "/*ol:1*/a\n").is_none());
        // Divergent line content -> None
        assert!(extract("a\nb\n", "/*ol:1*/a\nc\n").is_none());
    }

    #[test]
    fn shift_entries_adjusts_after_slide_cuts() {
        let mut entries = vec![
            LineEntry { typ_line: 10, md_line: 5, source: None },
            LineEntry { typ_line: 15, md_line: 10, source: None },
            LineEntry { typ_line: 20, md_line: 15, source: Some("/other.md".into()) },
        ];
        // Cut inserted before 0-based index 14 (1-based line 15), then before 0-based index 21
        shift_entries(&mut entries, &[14, 21]);
        assert_eq!(entries[0].typ_line, 10);
        assert_eq!(entries[1].typ_line, 18);
        assert_eq!(entries[2].typ_line, 26);
        assert_eq!(entries[2].source.as_deref(), Some("/other.md"));
    }
}
