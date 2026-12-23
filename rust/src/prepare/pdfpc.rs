//! Speaker notes beside a deck's PDF (`octavo/pdfpc.py`): the text of `::: notes` made readable
//! without Octavo, and the `.pdfpc` file (pdfpc's own JSON format 2) for presenter programs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::crossref::{self, Item};
use super::preprocess::{is_py_ws, py_strip};
use super::{md, values};

const OPEN: &str = "\u{e0f0}";
const CLOSE: &str = "\u{e0f1}";

/// `{key: (authors, possessive authors, year)}`.
pub type Names = HashMap<String, (String, String, String)>;

fn re(pat: &str) -> Regex {
    Regex::new(&pat.replace("KEY", r"\w[\w:.#$%&+?<>~/-]*")).unwrap()
}

static RAW_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?m)^[ \t]*```+[ \t]*\{=[^}\n]*\}[ \t]*\n(?:.*\n)*?[ \t]*```+[ \t]*$")
});
static RAW_INLINE: LazyLock<Regex> = LazyLock::new(|| re(r"`[^`\n]*`\{=[^}\n]*\}"));
static CITE_GROUP: LazyLock<Regex> = LazyLock::new(|| re(r"\[([^\[\]\n]*@[^\[\]\n]*)\]"));
static CITE_ONE: LazyLock<Regex> = LazyLock::new(|| re(r"^(.*?)(-?)@(KEY)(.*)$"));
static CITE_BARE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?m)(^|[^\w.@\\-])@(KEY)(?: \[([^\[\]@\n]+)\])?"));
static POSCITE: LazyLock<Regex> = LazyLock::new(|| re(r"\\poscite\{([^}\n]*)\}"));
static IMAGE: LazyLock<Regex> =
    LazyLock::new(|| re(r"!\[([^\]\n]*)\]\([^)\n]*\)(?:\{[^}\n]*\})?"));
static SPAN: LazyLock<Regex> = LazyLock::new(|| re(r"\[([^\[\]\n]*)\]\{[^}\n]*\}"));
static HEADING_ATTR: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?m)^([ \t]*#{1,6} .*?)[ \t]*\{[^}\n]*\}[ \t]*$"));
static EQ_LABEL: LazyLock<Regex> = LazyLock::new(|| re(r"\$\$[ \t]*\{#[^}\n]*\}"));
static FOOTNOTE_DEF: LazyLock<Regex> = LazyLock::new(|| re(r"^\[\^[^\]]+\]:"));
static FOOTNOTE_REF: LazyLock<Regex> = LazyLock::new(|| re(r"\[\^[^\]\n]+\]"));
static DROP_LINE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?::{3,}.*|\\(?:newslide|newpage|clearpage)\b.*)$"));
static BLANKS: LazyLock<Regex> = LazyLock::new(|| re(r"\n{3,}"));

// ---------------------------------------------------------------- the notes' text

/// What the `::: notes` hold, in the order of the marks `filter_divs` leaves in the deck.
pub fn raw_notes(body: &str, keep: &HashSet<&str>) -> Vec<String> {
    if !body.contains(":::") {
        return Vec::new();
    }
    let marked = md::filter_divs(body, keep, true, Some((OPEN, CLOSE)), None, None);
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut depth = 0usize;
    for line in marked.split('\n') {
        let bare = py_strip(line);
        if bare == OPEN {
            depth += 1;
            if depth == 1 {
                cur.clear();
            }
        } else if bare == CLOSE && depth > 0 {
            depth -= 1;
            if depth == 0 {
                out.push(cur.join("\n"));
            }
        } else if depth > 0 {
            cur.push(line);
        }
    }
    out
}

/// A key, and the punctuation that came along behind it.
fn split_key(key: &str) -> (&str, &str) {
    let bare = key.trim_end_matches(['.', ',', ';', ':']);
    (bare, &key[bare.len()..])
}

fn cites(text: &str, names: &Names, ja: bool) -> String {
    let (left, right) = if ja { ("（", "）") } else { (" (", ")") };
    let text = POSCITE.replace_all(text, |m: &Captures| match names.get(&m[1]) {
        Some((_, poss, year)) => format!("{poss}{left}{year}{right}"),
        None => m[0].to_string(),
    });
    let text = CITE_GROUP.replace_all(&text, |m: &Captures| {
        let mut parts = Vec::new();
        for part in m[1].split(';') {
            let Some(one) = CITE_ONE.captures(py_strip(part)) else {
                return m[0].to_string();
            };
            let (key, rest) = split_key(&one[3]);
            let Some((who, _, year)) = names.get(key) else {
                return m[0].to_string();
            };
            let cite = if one[2].is_empty() { format!("{who} {year}") } else { year.clone() };
            parts.push(format!("{}{cite}{rest}{}", &one[1], &one[4]));
        }
        format!("{}{}{right}", if ja { "（" } else { "(" }, parts.join("; "))
    });
    CITE_BARE
        .replace_all(&text, |m: &Captures| {
            let (key, rest) = split_key(&m[2]);
            let Some((who, _, year)) = names.get(key) else {
                return m[0].to_string();
            };
            let before = &m[1];
            match m.get(3).map(|x| x.as_str()) {
                Some(at) if rest.is_empty() => format!("{before}{who}{left}{year}, {at}{right}"),
                Some(at) => format!("{before}{who}{left}{year}{right}{rest} [{at}]"),
                None => format!("{before}{who}{left}{year}{right}{rest}"),
            }
        })
        .into_owned()
}

/// One note as Markdown any program can show: lists, emphasis, math and links stay; references
/// become numbers in words, citations author and year, figures their captions; fences,
/// attributes, footnotes and raw Typst go.
pub fn readable(
    note: &str,
    known: &HashMap<String, Item>,
    names: &Names,
    lang: &str,
    kinds: &[&str],
) -> String {
    let lines: Vec<&str> = note.split('\n').collect();
    let indent = lines
        .iter()
        .filter(|l| !py_strip(l).is_empty())
        .map(|l| l.chars().take_while(|c| is_py_ws(*c)).count())
        .min()
        .unwrap_or(0);
    let dedented: Vec<String> =
        lines.iter().map(|l| l.chars().skip(indent).collect()).collect();
    let text = md::strip_comments(&dedented.join("\n"));
    let text = RAW_BLOCK.replace_all(&text, "");
    let text = RAW_INLINE.replace_all(&text, "");
    let (text, kept) = values::mask_code(&text);
    let text = crossref::replace_references(
        &text,
        known,
        |it, short| crossref::text_of(it, lang, short),
        None,
        Some(kinds),
    );
    let mut out: Vec<&str> = Vec::new();
    let mut in_def = false;
    for line in text.split('\n') {
        if FOOTNOTE_DEF.is_match(line) {
            in_def = true;
            continue;
        }
        if in_def && line.starts_with([' ', '\t']) {
            continue;
        }
        in_def = false;
        if !DROP_LINE.is_match(py_strip(line)) {
            out.push(line.trim_end_matches(is_py_ws));
        }
    }
    let joined = out.join("\n");
    let text = FOOTNOTE_REF.replace_all(&joined, "");
    let text = cites(&text, names, lang == "ja");
    let text = IMAGE.replace_all(&text, "$1");
    let text = SPAN.replace_all(&text, "$1");
    let text = HEADING_ATTR.replace_all(&text, "$1");
    let text = EQ_LABEL.replace_all(&text, "$$$$");
    let text = BLANKS.replace_all(&text, "\n\n");
    values::unmask_code(py_strip(&text), &kept)
}

// ---------------------------------------------------------------- the file

/// The `.pdfpc` text; `marks` are (the note's number, its page in the PDF from 1). None: no notes.
pub fn document(notes: &[String], marks: &[(usize, u64)]) -> Option<String> {
    let mut marks = marks.to_vec();
    marks.sort_unstable();
    let mut pages: BTreeMap<u64, Vec<&str>> = BTreeMap::new();
    for (i, page) in marks {
        if let Some(note) = notes.get(i).filter(|n| !n.is_empty()) {
            pages.entry(page).or_default().push(note);
        }
    }
    if pages.is_empty() {
        return None;
    }
    let pages: Vec<Value> = pages
        .iter()
        .map(|(p, n)| {
            json!({"idx": p.saturating_sub(1), "label": p.to_string(), "overlay": 0,
                   "note": n.join("\n\n")})
        })
        .collect();
    let doc = json!({"pdfpcFormat": 2, "disableMarkdown": false, "pages": pages});
    serde_json::to_string_pretty(&doc).ok().map(|s| s + "\n")
}

fn record(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{stem}.octavo-pdfpc"))
}

fn digest(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Is the file as Octavo wrote it (not changed by a presenter program or by hand)?
pub fn is_ours(path: &Path) -> bool {
    match (std::fs::read_to_string(record(path)), std::fs::read(path)) {
        (Ok(kept), Ok(data)) => kept.trim() == digest(&data),
        _ => false,
    }
}

/// Remove a `.pdfpc` Octavo wrote, with its record; one changed since stays.
pub fn remove(path: &Path) -> bool {
    if !is_ours(path) || std::fs::remove_file(path).is_err() {
        return false;
    }
    let _ = std::fs::remove_file(record(path));
    true
}

/// What `write` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Written {
    /// No notes (one written before is removed).
    None,
    Wrote(PathBuf),
    /// Changed after Octavo wrote it: left as it is.
    Kept(PathBuf),
}

/// Write the `.pdfpc` beside the deck's PDF.
pub fn write(pdf: &Path, notes: &[String], marks: &[(usize, u64)]) -> std::io::Result<Written> {
    let path = pdf.with_extension("pdfpc");
    let Some(text) = document(notes, marks) else {
        remove(&path);
        return Ok(Written::None);
    };
    let there = std::fs::read(&path).ok();
    let same = there.as_deref() == Some(text.as_bytes());
    if there.is_some() && !same && !is_ours(&path) {
        return Ok(Written::Kept(path));
    }
    if !same {
        std::fs::write(&path, &text)?;
    }
    std::fs::write(record(&path), digest(text.as_bytes()) + "\n")?;
    Ok(Written::Wrote(path))
}
