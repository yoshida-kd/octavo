//! `octavo check lint` and `octavo lint` without `--json`: a port of `octavo/lint.py::run` and
//! of what it calls (`scan`, `leftovers`, `list_indents`, `div_problems`, and `rewrap.wrapped`).
//!
//! The Python patterns are kept as they are. `regex` has no look-around, so the two patterns
//! that use it (`(?<![\w.])` in the decimal rule, `(?<!`)` in the template mark) run on
//! `fancy-regex`. Python's `\w` also matches a few characters `regex`'s `\w` does not (for
//! example `²`), and `\s` does not match `\x1c`-`\x1f` in `regex`; those are the known gaps.
//!
//! Anything `run` would print that this module cannot reproduce makes `run_text` return
//! `Err`.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::Value;

use crate::cli_json::{
    analysis_units, difflib_close_match, load_config, read_text_universal, slot_map, tr, tr_slots,
};
use crate::config::Config;
use crate::prepare::md;
use crate::prepare::preprocess::{py_strip, py_truthy};
use crate::prepare::values as pv;

/// Values written as conventions; not results, so not reported.
const CONVENTIONAL: &[&str] = &[
    "0.05", ".05", "0.01", ".01", "0.001", ".001", "0.10", ".10", "0.1", "1.96", "2.58", "1.645",
    "0.5", "95%", "99%", "90%",
];

/// Conditions `div_problems` accepts as known (`config.BACKENDS`, `config.OUTPUTS` keys,
/// `backends/base.PROFILES` keys, plus the names `Ctx.keep_classes` adds). Mirrors those lists.
const KNOWN_CONDITIONS: &[&str] = &[
    "slides",
    "slide",
    "screen",
    "print",
    "doc",
    "anonymous",
    "lint",
    // config.BACKENDS
    "latex",
    "typst",
    "beamer",
    "typst-slides",
    "typst-slides-handout",
    "typst-notes",
    "typst-poster",
    "docx",
    // config.OUTPUTS
    "pdf",
    "word",
    "tex",
    "slides",
    "slides-handout",
    "beamer",
    "script",
    "poster",
    // backends/base.PROFILES
    "paper",
    "handout",
];

static PVALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b[pP]\s*[<>=≦≧]\s*0?\.\d+").unwrap());
static N_RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[Nn]\s*=\s*\d[\d,]*").unwrap());
static PERCENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+(?:\.\d+)?\s*[%％]").unwrap());
static SE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[(（]\s*-?\d+\.\d+\s*[)）]").unwrap());
static DECIMAL: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<![\w.])-?\d+\.\d{2,}(?![\d.])").unwrap());

static NUMBER_ONLY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\d.,%％\s-]+$").unwrap());
static SKIP_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:\||#{1,6}\s|>\s*\||:\s)").unwrap());
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[^\]]*\]\([^)]*\)|<https?://[^>]*>|https?://\S+").unwrap());
static DOI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b10\.\d{4,9}/\S+").unwrap());
static ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[#.][^}]*\}").unwrap());
static NO_LINT_SPAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[((?:[^\[\]\n]|\[[^\[\]\n]*\])*)\]\{[^{}\n]*\.no-lint\b[^{}\n]*\}").unwrap()
});
static TEMPLATE_MARK: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!`)octavo:example").unwrap());

static LIST_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<indent>[ \t]*)(?P<marker>[-*+]|\d+[.)])(?P<gap>[ \t]+)\S").unwrap()
});
/// A list marker after a full-width space in the indent.
static FULLWIDTH_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[ \t]*\x{3000}[ \t\x{3000}]*(?:[-*+]|\d+[.)])(?:[ \t]|$)").unwrap()
});
static BLOCK_START: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:#{1,6}(?:\s|$)|:{3,}|\||>|<|\\|:\s|\[\^[^\]]+\]:|\{#|\[[-A-Za-z0-9_]+\]:\s|(?:-{3,}|={3,}|\*{3,}|_{3,})\s*$)",
    )
    .unwrap()
});
static LIST_MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d+[.)])\s").unwrap());
static TRAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\s*(?:\[[^\]]*\]|\{[^}]*\}|\^\[[^\]]*\]))+\s*$").unwrap());
static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());

/// The characters that end a sentence, and the closers that may follow it.
const SENTENCE_END: &str = "。．.!?！？…";
const CLOSERS: &str = "」』）)\"'”’】〕］]*_`~";

/// One hand-typed-number finding (`lint.Finding`), as `run` prints it.
pub(crate) struct Found {
    doc: String,
    appendix: bool,
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) kind: &'static str,
    pub(crate) text: String,
    pub(crate) excerpt: String,
}

/// `lint.KIND_LABEL`.
pub(crate) fn kind_label(kind: &str, lang: &str) -> String {
    let en = match kind {
        "pvalue" => "p value",
        "n" => "sample size",
        "percent" => "percentage",
        "se" => "decimal in parentheses (a standard error?)",
        "decimal" => "decimal",
        other => return other.to_string(),
    };
    tr(en, lang).to_string()
}

fn chars_take(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Python's `str.splitlines()`: also breaks at \x0b \x0c \x1c-\x1e \x85    .
pub(crate) fn py_splitlines(s: &str) -> Vec<&str> {
    let is_break = |c: char| {
        matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        )
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if is_break(c) {
            out.push(&s[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r'
                && let Some(&(_, '\n')) = iter.peek()
            {
                iter.next();
                end += 1;
            }
            start = end;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// The text before the front matter's body, as a newline count (`text[:len-len(body)]`).
pub(crate) fn body_offset(text: &str, body: &str) -> usize {
    text[..text.len() - body.len()].matches('\n').count()
}

/// `re.finditer` on a plain `regex` pattern, as the matched strings.
fn plain_hits(re: &Regex, text: &str) -> Vec<String> {
    re.find_iter(text).map(|m| m.as_str().to_string()).collect()
}

fn fancy_hits(re: &FancyRegex, text: &str) -> Vec<String> {
    re.find_iter(text)
        .filter_map(Result::ok)
        .map(|m| m.as_str().to_string())
        .collect()
}

/// The parts of a line where numbers are expected are blanked.
fn scrub(line: &str) -> String {
    let line = LINK.replace_all(line, " ");
    let line = DOI.replace_all(&line, " ");
    let line = ATTR.replace_all(&line, " ");
    let line = pv::PLACEHOLDER.replace_all(&line, " ");
    line.into_owned()
}

/// `lint.py::_drop_no_lint`: `[40%]{.no-lint}` and the inside of `::: {.no-lint}` blocks,
/// blanked (the line count is kept).
fn drop_no_lint(body: &str) -> String {
    let body = NO_LINT_SPAN.replace_all(body, |caps: &regex::Captures<'_>| {
        " ".repeat(caps[0].chars().count())
    });
    let mut out: Vec<String> = Vec::new();
    let mut depth = 0usize;
    let mut skip_at: Option<usize> = None;
    for line in body.split('\n') {
        let bare = py_strip(line);
        if md::DIV_OPEN.is_match(bare) && !md::DIV_CLOSE.is_match(bare) {
            let m = md::DIV_OPEN.captures(bare).expect("matched");
            depth += 1;
            if skip_at.is_none()
                && md::classes(m.get(2).map(|x| x.as_str()), m.get(3).map(|x| x.as_str()))
                    .contains(&"no-lint")
            {
                skip_at = Some(depth);
            }
            out.push(if skip_at.is_some() {
                String::new()
            } else {
                line.to_string()
            });
            continue;
        }
        if md::DIV_CLOSE.is_match(bare) && depth > 0 {
            out.push(if skip_at.is_some() {
                String::new()
            } else {
                line.to_string()
            });
            if skip_at == Some(depth) {
                skip_at = None;
            }
            depth -= 1;
            continue;
        }
        out.push(if skip_at.is_some() {
            String::new()
        } else {
            line.to_string()
        });
    }
    out.join("\n")
}

/// `lint.py::scan`: (line, kind, text, excerpt) for one manuscript.
fn scan(text: &str, accepted: &HashSet<String>) -> Vec<(usize, &'static str, String, String)> {
    let (_, body) = md::split_front_matter(text);
    let offset = body_offset(text, &body);
    let (masked, _) = pv::mask_code(&body);
    let shown: Vec<&str> = masked.split('\n').collect();
    let masked = drop_no_lint(&masked);
    // a phrase such as "中間レポート40%" from lint_accepted hides the hit on its line
    let phrases: Vec<&String> = accepted
        .iter()
        .filter(|a| !NUMBER_ONLY.is_match(a))
        .collect();

    let mut out = Vec::new();
    for (i0, raw) in masked.split('\n').enumerate() {
        let i = i0 + 1;
        if SKIP_LINE.is_match(raw) || raw.contains("\x00octavo-code-") {
            continue;
        }
        let line = scrub(raw);
        let here: Vec<&String> = phrases
            .iter()
            .copied()
            .filter(|a| raw.contains(a.as_str()))
            .collect();
        let mut seen: Vec<String> = Vec::new();
        for kind in ["pvalue", "n", "percent", "se", "decimal"] {
            let hits = match kind {
                "pvalue" => plain_hits(&PVALUE, &line),
                "n" => plain_hits(&N_RULE, &line),
                "percent" => plain_hits(&PERCENT, &line),
                "se" => plain_hits(&SE, &line),
                _ => fancy_hits(&DECIMAL, &line),
            };
            for raw_hit in hits {
                let hit = py_strip(&raw_hit).to_string();
                if accepted.contains(&hit)
                    || seen.contains(&hit)
                    || here.iter().any(|a| a.contains(hit.as_str()))
                {
                    continue;
                }
                // the decimal rule does not repeat what an earlier rule already took
                if kind == "decimal" && seen.iter().any(|s| s.contains(hit.as_str())) {
                    continue;
                }
                seen.push(hit.clone());
                let excerpt = chars_take(
                    &shown[i - 1]
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                    78,
                );
                out.push((offset + i, kind, hit, excerpt));
            }
        }
    }
    out
}

/// `lint.py::collect` over the configured manuscripts (appendices too).
pub(crate) fn collect(cfg: &Config) -> Result<Vec<Found>, &'static str> {
    let mut accepted: HashSet<String> = CONVENTIONAL.iter().map(|s| s.to_string()).collect();
    accepted.extend(lint_accepted(cfg)?);
    let mut out = Vec::new();
    for (name, src, appendix) in cfg.sources() {
        let text = read_text_universal(&src)?;
        for (line, kind, hit, excerpt) in scan(&text, &accepted) {
            out.push(Found {
                doc: name.clone(),
                appendix,
                file: cfg.rel(&src),
                line,
                kind,
                text: hit,
                excerpt,
            });
        }
    }
    Ok(out)
}

/// `cfg['lint_accepted'] or ()`, each item as Python's `str(x)`.
fn lint_accepted(cfg: &Config) -> Result<Vec<String>, &'static str> {
    match cfg.values.get("lint_accepted") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| match v {
                Value::String(s) => Ok(s.clone()),
                Value::Number(n) => match n.as_i64() {
                    Some(i) => Ok(i.to_string()),
                    None => n
                        .as_f64()
                        .map(crate::prepare::values::py_float_str)
                        .ok_or("non-numeric lint_accepted item"),
                },
                Value::Bool(b) => Ok(if *b { "True" } else { "False" }.to_string()),
                _ => Err("complex lint_accepted item"),
            })
            .collect(),
        Some(v) if !py_truthy(v) => Ok(Vec::new()),
        Some(_) => Err("lint_accepted is not a list"),
    }
}

/// `diagrams.sources(cfg)`: the `.typ` files in `figure_src_dir` (not `_` or `.` names).
fn diagram_sources(cfg: &Config) -> Vec<PathBuf> {
    let Some(dir) = cfg.values.get("figure_src_dir").and_then(Value::as_str) else {
        return Vec::new();
    };
    let folder = Path::new(dir);
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            name.ends_with(".typ") && !name.starts_with(['_', '.'])
        })
        .collect();
    out.sort();
    out
}

pub(crate) struct Leftover {
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) excerpt: String,
}

/// The example marks left in the manuscripts, appendices, analysis
/// scripts, the bibliography and the figure sources.
pub(crate) fn leftovers(cfg: &Config) -> Result<Vec<Leftover>, &'static str> {
    let mut targets: Vec<PathBuf> = cfg.sources().into_iter().map(|(_, p, _)| p).collect();
    targets.extend(analysis_units(cfg)?.into_iter().map(|u| u.src));
    if let Some(bib) = cfg.values.get("bib_file").and_then(Value::as_str) {
        targets.push(PathBuf::from(bib));
    }
    targets.extend(diagram_sources(cfg));

    let mut out = Vec::new();
    for path in targets {
        if !path.is_file() {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(raw) = String::from_utf8(bytes) else {
            continue;
        };
        // text mode: \r\n and \r are read as \n
        let text = raw.replace("\r\n", "\n").replace('\r', "\n");
        for (i0, line) in py_splitlines(&text).into_iter().enumerate() {
            if TEMPLATE_MARK.is_match(line).unwrap_or(false) {
                out.push(Leftover {
                    file: cfg.rel(&path),
                    line: i0 + 1,
                    excerpt: chars_take(py_strip(line), 70),
                });
            }
        }
    }
    Ok(out)
}

struct IndentIssue {
    file: String,
    line: usize,
    kind: &'static str,
    excerpt: String,
}

fn width(s: &str) -> usize {
    s.replace('\t', "    ").chars().count()
}

/// `lint.py::list_indents`: (line, kind, the line stripped) for each nested item out of line.
fn list_indents(text: &str) -> Vec<(usize, &'static str, String)> {
    let (_, body) = md::split_front_matter(text);
    let offset = body_offset(text, &body);
    let mut out: Vec<(usize, &'static str, String)> = Vec::new();
    // (indent, column of the text, marker is a bullet)
    let mut stack: Vec<(usize, usize, bool)> = Vec::new();
    // (step, line, text) for nested items under a bullet
    let mut steps: Vec<(usize, usize, String)> = Vec::new();
    let mut fence: Option<String> = None;
    for (i, line) in body.split('\n').enumerate() {
        if let Some(f) = md::FENCE_LINE.captures(line) {
            let g = f[1].to_string();
            fence = if fence.as_deref() == Some(g.as_str()) {
                None
            } else {
                fence.or(Some(g))
            };
            continue;
        }
        if fence.is_some() || py_strip(line).is_empty() {
            continue;
        }
        if FULLWIDTH_ITEM.is_match(line) {
            out.push((offset + i + 1, "fullwidth", py_strip(line).to_string()));
            continue;
        }
        let Some(m) = LIST_ITEM.captures(line) else {
            if !line.chars().next().is_some_and(char::is_whitespace) {
                stack.clear();
            }
            continue;
        };
        let indent = width(m.name("indent").map_or("", |x| x.as_str()));
        let marker = m.name("marker").map_or("", |x| x.as_str());
        let gap = m.name("gap").map_or("", |x| x.as_str());
        let col = indent + marker.chars().count() + width(gap);
        let bullet = matches!(marker, "-" | "*" | "+");
        while stack.last().is_some_and(|top| indent < top.0) {
            stack.pop();
        }
        if let Some(top) = stack.last_mut()
            && indent == top.0
        {
            *top = (indent, col, bullet);
            continue;
        }
        if let Some(&(parent_ind, parent_col, parent_bullet)) = stack.last()
            && indent > parent_ind
        {
            if indent < parent_col {
                // not nested: pandoc reads it as a new list; the parent stays
                out.push((offset + i + 1, "shallow", py_strip(line).to_string()));
                continue;
            }
            if parent_bullet {
                steps.push((
                    indent - parent_ind,
                    offset + i + 1,
                    py_strip(line).to_string(),
                ));
            }
            stack.push((indent, col, bullet));
            continue;
        }
        stack = vec![(indent, col, bullet)];
    }
    // Python: max(set(widths), key=widths.count); ties go to the smaller width here
    let mut widths: Vec<usize> = steps.iter().map(|(w, _, _)| *w).collect();
    widths.sort_unstable();
    widths.dedup();
    if widths.len() > 1 {
        let all: Vec<usize> = steps.iter().map(|(w, _, _)| *w).collect();
        let mut common = widths[0];
        let mut best = 0usize;
        for &w in &widths {
            let n = all.iter().filter(|&&x| x == w).count();
            if n > best {
                best = n;
                common = w;
            }
        }
        for (w, ln, ex) in &steps {
            if *w != common {
                out.push((*ln, "mixed", ex.clone()));
            }
        }
    }
    out.sort();
    out
}

/// `lint.py::div_problems`: (line, kind, the line stripped, fix) for `:::` blocks that will
/// not be read as meant.
fn div_problems(text: &str, known: &[&str]) -> Vec<(usize, &'static str, String, String)> {
    let (_, body) = md::split_front_matter(text);
    let offset = body_offset(text, &body);
    let (masked, _) = pv::mask_code(&body);
    // comments are not read; blanked to keep the line count
    let masked = COMMENT
        .replace_all(&masked, |caps: &regex::Captures<'_>| {
            "\n".repeat(caps[0].matches('\n').count())
        })
        .into_owned();
    let mut out = Vec::new();
    let mut prev = "";
    for (i0, line) in masked.split('\n').enumerate() {
        let i = i0 + 1;
        let bare = py_strip(line);
        let is_open = md::DIV_OPEN.is_match(bare) && !md::DIV_CLOSE.is_match(bare);
        if is_open {
            let p = py_strip(prev);
            // a line right after a block opener, heading or one-line mark is read anyway
            if !p.is_empty()
                && !(md::DIV_OPEN.is_match(p)
                    || md::DIV_CLOSE.is_match(p)
                    || p.starts_with('#')
                    || md::one_line_mark(p))
            {
                out.push((offset + i, "literal", bare.to_string(), String::new()));
            }
        } else if bare.contains(":::")
            && !md::DIV_CLOSE.is_match(bare)
            && !bare.contains("\x00octavo-code-")
        {
            out.push((offset + i, "literal", bare.to_string(), String::new()));
        }
        let mut conds: Vec<String> = Vec::new();
        if is_open {
            let m = md::DIV_OPEN.captures(bare).expect("matched");
            conds.extend(
                md::classes(m.get(2).map(|x| x.as_str()), m.get(3).map(|x| x.as_str()))
                    .into_iter()
                    .map(str::to_string),
            );
        }
        for caps in md::SPAN.captures_iter(line).filter_map(Result::ok) {
            let attr = caps.get(2).map_or("", |x| x.as_str());
            conds.extend(
                attr.split_whitespace()
                    .filter_map(|x| x.strip_prefix('.'))
                    .map(str::to_string),
            );
        }
        for c in &conds {
            if !md::is_condition(c) {
                continue;
            }
            let what = if let Some(mo) = md::ONLY.captures(c) {
                mo.get(1).or(mo.get(2)).map(|x| x.as_str().to_string())
            } else {
                md::NOT
                    .captures(c)
                    .and_then(|mn| mn.get(1))
                    .map(|x| x.as_str().to_string())
            };
            let Some(what) = what else {
                continue;
            };
            if known.contains(&what.as_str()) {
                continue;
            }
            let mut sorted_known: Vec<&str> = known.to_vec();
            sorted_known.sort_unstable();
            let fix = difflib_close_match(&what, &sorted_known, 0.6)
                .map(|near| c.replace(what.as_str(), &near))
                .unwrap_or_default();
            out.push((offset + i, "unknown", bare.to_string(), fix));
        }
        prev = line;
    }
    out
}

pub(crate) struct DivIssue {
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) kind: &'static str,
    pub(crate) excerpt: String,
    pub(crate) fix: String,
}

/// `lint.py::div_issues`: `:::` blocks and conditional spans across all manuscripts.
pub(crate) fn div_issues(cfg: &Config) -> Result<Vec<DivIssue>, &'static str> {
    let known: Vec<&str> = KNOWN_CONDITIONS.to_vec();
    let mut out = Vec::new();
    for (_name, src, _app) in cfg.sources() {
        let text = read_text_universal(&src)?;
        for (line, kind, excerpt, fix) in div_problems(&text, &known) {
            out.push(DivIssue {
                file: cfg.rel(&src),
                line,
                kind,
                excerpt: chars_take(&excerpt, 60),
                fix,
            });
        }
    }
    Ok(out)
}

/// Human-readable reason for a `DivIssue`.
pub(crate) fn div_issue_text(d: &DivIssue, lang: &str) -> String {
    if d.kind == "literal" {
        tr(
            "not read as a block — put a blank line before the opening :::",
            lang,
        )
        .to_string()
    } else if !d.fix.is_empty() {
        tr_slots(
            "shown in no output — did you mean .{name}?",
            lang,
            &slot_map(&[("name", Value::String(d.fix.clone()))]),
        )
    } else {
        tr(
            "shown in no output — not a name octavo knows (pdf, slides, word, …)",
            lang,
        )
        .to_string()
    }
}

/// `rewrap.wrapped`: (line, the line stripped, 60 characters) where a sentence is broken.
pub(crate) fn wrapped(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let (_, body) = md::split_front_matter(text);
    let start = body_offset(text, &body);
    let frozen = frozen_lines(&lines);
    let mut out = Vec::new();
    for i in start..lines.len().saturating_sub(1) {
        if joinable(&lines, i, &frozen) {
            out.push((i + 1, chars_take(py_strip(lines[i]), 60)));
        }
    }
    out
}

/// `rewrap._frozen`: 0-based lines that are never joined: code, `$$` math, HTML comments.
pub(crate) fn frozen_lines(lines: &[&str]) -> HashSet<usize> {
    let mut out = HashSet::new();
    let mut fence: Option<String> = None;
    let mut math = false;
    let mut in_comment = false;
    for (i, line) in lines.iter().enumerate() {
        if let Some(f) = md::FENCE_LINE.captures(line) {
            let g = f[1].to_string();
            fence = if fence.as_deref() == Some(g.as_str()) {
                None
            } else {
                fence.or(Some(g))
            };
            out.insert(i);
            continue;
        }
        if fence.is_some() {
            out.insert(i);
            continue;
        }
        if in_comment {
            out.insert(i);
            if line.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if line.contains("<!--")
            && !line
                .split_once("<!--")
                .is_some_and(|(_, rest)| rest.contains("-->"))
        {
            in_comment = true;
            out.insert(i);
            continue;
        }
        if py_strip(line).starts_with("$$") || math {
            out.insert(i);
            if line.matches("$$").count() == 1 || py_strip(line) == "$$" {
                math = !math;
            }
            continue;
        }
    }
    out
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub(crate) enum LineKind {
    Blank,
    Block,
    Item,
    Text,
}

pub(crate) fn line_kind(line: &str) -> LineKind {
    if py_strip(line).is_empty() {
        LineKind::Blank
    } else if BLOCK_START.is_match(line) {
        LineKind::Block
    } else if LIST_MARK.is_match(line) {
        LineKind::Item
    } else {
        LineKind::Text
    }
}

fn ends_sentence(line: &str) -> bool {
    let s = line.trim_end();
    let s = TRAIL.replace(s, "");
    let s = s.trim_end_matches(|c: char| CLOSERS.contains(c));
    s.chars().last().is_some_and(|c| SENTENCE_END.contains(c))
}

pub(crate) fn joinable(lines: &[&str], i: usize, frozen: &HashSet<usize>) -> bool {
    if i + 1 >= lines.len() || frozen.contains(&i) || frozen.contains(&(i + 1)) {
        return false;
    }
    let (a, b) = (lines[i], lines[i + 1]);
    let (ka, kb) = (line_kind(a), line_kind(b));
    if !matches!(ka, LineKind::Text | LineKind::Item) || kb != LineKind::Text {
        return false;
    }
    !(hard_break(a) || ends_sentence(a))
}

/// `rewrap._hard_break`: the writer broke the line on purpose.
pub(crate) fn hard_break(line: &str) -> bool {
    line.ends_with("  ") || line.trim_end().ends_with('\\')
}

/// `octavo lint --json` (and `check lint --json`): the results typed into the text, as a list.
pub fn run_json(config_arg: Option<&Path>, cwd: Option<&Path>, lang: &str) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let rows = collect(&cfg)?.into_iter().map(|f| {
        let doc = if f.appendix { format!("{} {}", f.doc, tr("(appendix)", lang)) } else { f.doc };
        serde_json::json!({"doc": doc, "file": f.file, "line": f.line, "kind": f.kind, "text": f.text,
                           "excerpt": f.excerpt, "label": kind_label(f.kind, lang)})
    });
    Ok((crate::cli_json::py_json_dumps(&Value::Array(rows.collect())) + "\n", 0))
}

/// `lint.py::run` without `--json`: the text report, and its exit code (1 when anything is
/// reported). `Err`: why it cannot be done.
pub fn run_text(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let mut out = String::new();

    let left = leftovers(&cfg)?;
    if !left.is_empty() {
        let _ = writeln!(
            out,
            "{}\n",
            tr_slots(
                "{n} {n|place is|places are} still the template (replace {n|it|them} with your own content and delete the octavo:example {n|mark|marks})",
                lang,
                &slot_map(&[("n", Value::from(left.len()))])
            )
        );
        let mut last: Option<&str> = None;
        for lo in &left {
            if last != Some(lo.file.as_str()) {
                let _ = writeln!(out, "  {}", lo.file);
                last = Some(&lo.file);
            }
            let _ = writeln!(out, "    {:>4}: {}", lo.line, lo.excerpt);
        }
        let _ = writeln!(out);
    }

    let indents: Vec<IndentIssue> = {
        let mut v = Vec::new();
        for (_name, src, _app) in cfg.sources() {
            let text = read_text_universal(&src)?;
            for (line, kind, excerpt) in list_indents(&text) {
                v.push(IndentIssue {
                    file: cfg.rel(&src),
                    line,
                    kind,
                    excerpt: chars_take(&excerpt, 60),
                });
            }
        }
        v
    };
    if !indents.is_empty() {
        let _ = writeln!(
            out,
            "{}\n",
            tr_slots(
                "{n} nested list {n|item is|items are} out of line (line a nested item up with its parent's text: 2 spaces under \"- \", 3 under \"1. \")",
                lang,
                &slot_map(&[("n", Value::from(indents.len()))])
            )
        );
        let mut last: Option<&str> = None;
        for it in &indents {
            if last != Some(it.file.as_str()) {
                let _ = writeln!(out, "  {}", it.file);
                last = Some(&it.file);
            }
            let why = if it.kind == "shallow" {
                tr("too shallow to nest (it becomes a separate list)", lang)
            } else if it.kind == "fullwidth" {
                tr("a full-width space in the indent (not read as a list item; use half-width spaces)", lang)
            } else {
                tr("a different width from the rest of this file", lang)
            };
            let _ = writeln!(out, "    {:>4}: {}   [{why}]", it.line, it.excerpt);
        }
        let _ = writeln!(out);
    }

    let known: Vec<&str> = KNOWN_CONDITIONS.to_vec();
    let divs: Vec<(String, usize, &'static str, String, String)> = {
        let mut v = Vec::new();
        for (_name, src, _app) in cfg.sources() {
            let text = read_text_universal(&src)?;
            for (line, kind, excerpt, fix) in div_problems(&text, &known) {
                v.push((cfg.rel(&src), line, kind, chars_take(&excerpt, 60), fix));
            }
        }
        v
    };
    if !divs.is_empty() {
        let _ = writeln!(
            out,
            "{}\n",
            tr_slots(
                "{n} ::: {n|block is|blocks are} written so that pandoc or octavo will not read {n|it|them} as meant",
                lang,
                &slot_map(&[("n", Value::from(divs.len()))])
            )
        );
        let mut last: Option<&str> = None;
        for (file, line, kind, excerpt, fix) in &divs {
            if last != Some(file.as_str()) {
                let _ = writeln!(out, "  {file}");
                last = Some(file);
            }
            let why = if *kind == "literal" {
                tr(
                    "not read as a block — put a blank line before the opening :::",
                    lang,
                )
                .to_string()
            } else if !fix.is_empty() {
                tr_slots(
                    "shown in no output — did you mean .{name}?",
                    lang,
                    &slot_map(&[("name", Value::String(fix.clone()))]),
                )
            } else {
                tr(
                    "shown in no output — not a name octavo knows (pdf, slides, word, …)",
                    lang,
                )
                .to_string()
            };
            let _ = writeln!(out, "    {line:>4}: {excerpt}   [{why}]");
        }
        let _ = writeln!(out);
    }

    let wraps: Vec<(String, usize, String)> = {
        let mut v = Vec::new();
        for (_name, src, _app) in cfg.sources() {
            let text = read_text_universal(&src)?;
            for (line, excerpt) in wrapped(&text) {
                v.push((cfg.rel(&src), line, excerpt));
            }
        }
        v
    };
    if !wraps.is_empty() {
        let _ = writeln!(
            out,
            "{}\n",
            tr_slots(
                "{n} {n|line breaks|lines break} in the middle of a sentence (manuscripts are one sentence per line — octavo fmt joins them)",
                lang,
                &slot_map(&[("n", Value::from(wraps.len()))])
            )
        );
        let mut last: Option<&str> = None;
        for (file, line, excerpt) in wraps.iter().take(30) {
            if last != Some(file.as_str()) {
                let _ = writeln!(out, "  {file}");
                last = Some(file);
            }
            let _ = writeln!(out, "    {line:>4}: {excerpt}");
        }
        if wraps.len() > 30 {
            let _ = writeln!(
                out,
                "    {}",
                tr_slots(
                    "… and {n} more",
                    lang,
                    &slot_map(&[("n", Value::from(wraps.len() - 30))])
                )
            );
        }
        let _ = writeln!(out);
    }

    let found = collect(&cfg)?;
    if found.is_empty() {
        if left.is_empty() && indents.is_empty() && divs.is_empty() && wraps.is_empty() {
            let _ = writeln!(
                out,
                "{}",
                tr("found nothing that looks like a hand-typed result", lang)
            );
        }
        let code = u8::from(
            !(left.is_empty() && indents.is_empty() && divs.is_empty() && wraps.is_empty()),
        );
        return Ok((out, code));
    }

    let _ = writeln!(
        out,
        "{}\n",
        tr_slots(
            "{n} {n|looks like a hand-typed number|look like hand-typed numbers} (if {n|it is a result, move it|they are results, move them} to ov_value() in the .qmd)",
            lang,
            &slot_map(&[("n", Value::from(found.len()))])
        )
    );
    let mut last: Option<&str> = None;
    for f in &found {
        if last != Some(f.file.as_str()) {
            let _ = writeln!(out, "  {}", f.file);
            last = Some(&f.file);
        }
        let _ = writeln!(
            out,
            "    {:>4}: {}   [{}]",
            f.line,
            f.text,
            kind_label(f.kind, lang)
        );
        let _ = writeln!(out, "          {}", f.excerpt);
    }
    let _ = writeln!(
        out,
        "\n  {}",
        tr(
            "If it is a result:  add ov_value(\"name\", value) to the .qmd and write {{name}} in the text",
            lang
        )
    );
    let _ = writeln!(
        out,
        "  {}",
        tr(
            "If it is not:       add the string to lint_accepted in octavo.toml",
            lang
        )
    );
    Ok((out, 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::cases::{check, s};
    use serde_json::json;

    #[test]
    fn a_full_width_space_in_the_indent_is_reported() {
        let src = "- 親\n\u{3000}- \n\u{3000}- 子\n\u{3000}\u{3000}1. 番号\n\u{3000}段落\n  - 半角\n";
        let got: Vec<(usize, &str)> = list_indents(src).into_iter().map(|(l, k, _)| (l, k)).collect();
        assert_eq!(got, vec![(2, "fullwidth"), (3, "fullwidth"), (4, "fullwidth")]);
    }

    #[test]
    fn list_indents_as_python() {
        check("lint.list_indents", |r| json!(list_indents(s(r, "text"))));
    }

    #[test]
    fn div_problems_as_python() {
        check("lint.div_problems", |r| {
            let known: Vec<&str> = match r["args"].get("known").and_then(|v| v.as_array()) {
                Some(a) => a.iter().map(|x| x.as_str().unwrap()).collect(),
                None => KNOWN_CONDITIONS.to_vec(),
            };
            json!(div_problems(s(r, "text"), &known))
        });
    }

    #[test]
    fn scan_as_python() {
        check("lint.scan", |r| {
            let accepted: HashSet<String> = r["args"]
                .get("accepted")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect())
                .unwrap_or_default();
            json!(scan(s(r, "text"), &accepted))
        });
    }
}
