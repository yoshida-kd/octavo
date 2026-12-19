//! Document metadata extracted from YAML front matter, later YAML blocks, and `-M` flags.
//!
//! Precedence matches pandoc: later YAML blocks override front matter, and `-M` overrides YAML.

use std::collections::{BTreeMap, HashSet};

use crate::markdown::{self, ast::Inline};

use super::Refused;

#[derive(Debug, Clone)]
pub struct DocMeta {
    pub lang: Option<String>,
    pub link_citations: bool,
    pub link_bibliography: bool,
    pub suppress_bibliography: bool,
    pub reference_section_title: Option<Vec<Inline>>,
    /// Citation ids collected from `nocite` (including `"*"` for `@*`).
    pub nocite: Vec<String>,
    /// `octavo-ja-*` parts for `japanese.lua`, keyed by Lua field name (with `_`).
    pub ja_parts: BTreeMap<String, String>,
    /// `octavo-hyphen-initials == "first"` (missing or `"style"` => `false`).
    pub hyphen_initials_first: bool,
    /// Keys from `octavo-hyphen-initials-except`.
    pub hyphen_initials_except: HashSet<String>,
    /// Keys from `octavo-cite-context`.
    pub cite_context: HashSet<String>,
}

impl Default for DocMeta {
    fn default() -> Self {
        Self {
            lang: None,
            link_citations: false,
            link_bibliography: true,
            suppress_bibliography: false,
            reference_section_title: None,
            nocite: Vec::new(),
            ja_parts: BTreeMap::new(),
            hyphen_initials_first: false,
            hyphen_initials_except: HashSet::new(),
            cite_context: HashSet::new(),
        }
    }
}

#[derive(Debug, Clone)]
enum RawVal {
    YamlStr(String),
    CliStr(String),
    Bool(bool),
}

/// Metadata keys we know affect citeproc/bibliography that we do not handle yet.
const UNSUPPORTED_KEYS: &[&str] = &[
    "references",
    "bibliography",
    "csl",
    "citation-style",
    "csl-locale",
    "citation-abbreviations",
    "notes-after-punctuation",
    "link-bibliography",
    "biblio-title",
    "biblio-style",
    "locale",
    "reference-section-title-level",
    "citation-prefix",
    "citation-suffix",
];

fn refuse<T>(why: &str) -> Result<T, Refused> {
    Err(Refused::new(why))
}

/// Extract the YAML body lines from a fenced block (`---\n...\n---` or `...`).
fn strip_yaml_fences(block: &str) -> &str {
    let s = block.strip_prefix("---\n").unwrap_or(block);
    if let Some(rest) = s.strip_suffix("\n---") {
        rest
    } else if let Some(rest) = s.strip_suffix("\n...") {
        rest
    } else {
        s
    }
}

/// Parse a simple YAML mapping block (top-level `key: value`, block scalars `|`/`>`,
/// quoted strings, and simple indented continuations) into `entries`.
fn parse_yaml_block(yaml: &str, entries: &mut BTreeMap<String, RawVal>) -> Result<(), Refused> {
    let lines: Vec<&str> = yaml.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') || line.starts_with('-') {
            return refuse("meta: unexpected indented or list line in YAML");
        }
        let Some((raw_key, rest)) = line.split_once(':') else {
            return refuse("meta: non-mapping line in YAML");
        };
        let key = raw_key.trim().to_string();
        if key.is_empty() {
            return refuse("meta: empty YAML key");
        }
        let val_part = rest.trim();
        let is_citestep_key = is_relevant_key(&key);

        if val_part == "|" || val_part == "|-" || val_part == ">" || val_part == ">-" {
            let folded = val_part.starts_with('>');
            let strip_final = val_part.ends_with('-');
            i += 1;
            let mut block_lines = Vec::new();
            let mut indent: Option<usize> = None;
            while i < lines.len() {
                let l = lines[i];
                if l.trim().is_empty() {
                    block_lines.push("");
                    i += 1;
                    continue;
                }
                let sp = l.len() - l.trim_start_matches(' ').len();
                if sp == 0 {
                    break;
                }
                let ind = *indent.get_or_insert(sp);
                if sp < ind {
                    break;
                }
                block_lines.push(&l[ind..]);
                i += 1;
            }
            while matches!(block_lines.last(), Some(&"")) {
                block_lines.pop();
            }
            let mut text = if folded {
                block_lines.join(" ")
            } else {
                block_lines.join("\n")
            };
            if !strip_final && !text.is_empty() {
                text.push('\n');
            }
            if is_citestep_key {
                entries.insert(key, RawVal::YamlStr(text));
            }
            continue;
        }

        // Collect indented continuation lines (for multi-line values or nested YAML in ignored keys like `author:`)
        let mut cont = Vec::new();
        i += 1;
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty() {
                // Only part of this key if followed by an indented line
                let next_non_empty = lines[i + 1..].iter().find(|x| !x.trim().is_empty());
                if next_non_empty.is_some_and(|x| x.starts_with(' ') || x.starts_with('\t')) {
                    cont.push("");
                    i += 1;
                    continue;
                }
                break;
            }
            if l.starts_with(' ') || l.starts_with('\t') {
                cont.push(l);
                i += 1;
            } else {
                break;
            }
        }

        if !is_citestep_key {
            // Harmless document metadata (title, author, date, subtitle, institute, etc.)
            continue;
        }

        if !cont.is_empty() {
            if !val_part.is_empty() {
                // Multi-line plain scalar
                let mut combined = val_part.to_string();
                for c in cont {
                    combined.push(' ');
                    combined.push_str(c.trim());
                }
                entries.insert(key, parse_yaml_scalar(&combined)?);
            } else {
                // Nested mapping or sequence on a relevant key: refuse
                return Err(Refused(format!("meta: complex YAML value for {key}")));
            }
        } else {
            entries.insert(key, parse_yaml_scalar(val_part)?);
        }
    }
    Ok(())
}

fn is_relevant_key(key: &str) -> bool {
    matches!(
        key,
        "lang"
            | "link-citations"
            | "suppress-bibliography"
            | "reference-section-title"
            | "nocite"
            | "octavo-cite-done"
            | "octavo-hyphen-initials"
            | "octavo-hyphen-initials-except"
            | "octavo-cite-context"
    ) || key.starts_with("octavo-ja-")
        || UNSUPPORTED_KEYS.contains(&key)
}

fn parse_yaml_scalar(s: &str) -> Result<RawVal, Refused> {
    let s = s.trim();
    if s.is_empty() || s == "~" || s == "null" {
        return Ok(RawVal::YamlStr(String::new()));
    }
    if s == "true" || s == "True" || s == "TRUE" {
        return Ok(RawVal::Bool(true));
    }
    if s == "false" || s == "False" || s == "FALSE" {
        return Ok(RawVal::Bool(false));
    }
    if let Some(inner) = s.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
        return Ok(RawVal::YamlStr(unescape_double_quoted(inner)?));
    }
    if let Some(inner) = s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
        return Ok(RawVal::YamlStr(inner.replace("''", "'")));
    }
    if s.starts_with('[') || s.starts_with('{') {
        return refuse("meta: flow YAML collection not handled");
    }
    // Strip unquoted trailing comment (` # ...`)
    let clean = match s.find(" #") {
        Some(pos) => s[..pos].trim_end(),
        None => s,
    };
    Ok(RawVal::YamlStr(clean.to_string()))
}

fn unescape_double_quoted(s: &str) -> Result<String, Refused> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('/') => out.push('/'),
                _ => return refuse("meta: unsupported YAML escape"),
            }
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

fn parse_bool(key: &str, v: &RawVal) -> Result<bool, Refused> {
    match v {
        RawVal::Bool(b) => Ok(*b),
        RawVal::YamlStr(s) | RawVal::CliStr(s) => match s.to_ascii_lowercase().as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(Refused(format!("meta: non-boolean {key}={s}"))),
        },
    }
}

fn as_plain_string(v: &RawVal) -> String {
    match v {
        RawVal::Bool(b) => b.to_string(),
        RawVal::YamlStr(s) | RawVal::CliStr(s) => s.clone(),
    }
}

pub fn build(
    front_matter: Option<&str>,
    later_yaml: &[String],
    cli_meta: &[(String, String)],
    east_asian: bool,
) -> Result<DocMeta, Refused> {
    let mut raw: BTreeMap<String, RawVal> = BTreeMap::new();

    if let Some(fm) = front_matter {
        parse_yaml_block(fm, &mut raw)?;
    }
    for block in later_yaml {
        parse_yaml_block(strip_yaml_fences(block), &mut raw)?;
    }

    // Track duplicate -M keys (pandoc turns repeated -M key into MetaList)
    let mut cli_seen: BTreeMap<&str, usize> = BTreeMap::new();
    for (k, v) in cli_meta {
        let count = cli_seen.entry(k.as_str()).or_default();
        *count += 1;
        if *count > 1 && is_relevant_key(k) {
            return Err(Refused(format!("meta: repeated -M {k}")));
        }
        if is_relevant_key(k) {
            let rv = match v.as_str() {
                "true" => RawVal::Bool(true),
                "false" => RawVal::Bool(false),
                _ => RawVal::CliStr(v.clone()),
            };
            raw.insert(k.clone(), rv);
        }
    }

    for &k in UNSUPPORTED_KEYS {
        if raw.contains_key(k) {
            return Err(Refused(format!("meta: unsupported key {k}")));
        }
    }
    if let Some(v) = raw.get("octavo-cite-done")
        && parse_bool("octavo-cite-done", v)?
    {
        return refuse("meta: octavo-cite-done is set");
    }

    let mut dm = DocMeta::default();

    if let Some(v) = raw.get("lang") {
        let s = as_plain_string(v);
        if !s.is_empty() {
            dm.lang = Some(s);
        }
    }
    if let Some(v) = raw.get("link-citations") {
        dm.link_citations = parse_bool("link-citations", v)?;
    }
    if let Some(v) = raw.get("suppress-bibliography") {
        dm.suppress_bibliography = parse_bool("suppress-bibliography", v)?;
    }
    if let Some(v) = raw.get("reference-section-title") {
        let inls = match v {
            RawVal::CliStr(s) => str_to_meta_inlines(s),
            RawVal::YamlStr(s) => markdown::parse_inlines(s, east_asian),
            RawVal::Bool(b) => vec![Inline::Str(b.to_string())],
        };
        dm.reference_section_title = Some(inls);
    }
    if let Some(v) = raw.get("nocite") {
        let s = as_plain_string(v);
        if !s.is_empty() {
            dm.nocite = extract_nocite_ids(&s, east_asian);
        }
    }
    if let Some(v) = raw.get("octavo-hyphen-initials") {
        dm.hyphen_initials_first = as_plain_string(v) == "first";
    }
    if let Some(v) = raw.get("octavo-hyphen-initials-except") {
        dm.hyphen_initials_except = parse_octavo_keys(&as_plain_string(v));
    }
    if let Some(v) = raw.get("octavo-cite-context") {
        dm.cite_context = parse_octavo_keys(&as_plain_string(v));
    }

    const JA_PARTS: &[&str] = &[
        "head",
        "article_title",
        "book_title",
        "container",
        "editor",
        "volume",
        "issue",
        "issue_alone",
        "pages",
        "pages_sep",
        "chapter_pages",
        "stop",
    ];
    for &part in JA_PARTS {
        let meta_key = format!("octavo-ja-{}", part.replace('_', "-"));
        let val = raw.get(&meta_key).map(as_plain_string).unwrap_or_default();
        dm.ja_parts.insert(part.to_string(), val);
    }

    Ok(dm)
}

/// Parse comma/whitespace-separated citation keys matching Lua `s:gmatch('[^,%s]+')`.
fn parse_octavo_keys(s: &str) -> HashSet<String> {
    s.split(|c: char| c == ',' || c.is_ascii_whitespace() || c == '\x0b')
        .filter(|k| !k.is_empty())
        .map(str::to_string)
        .collect()
}

/// Convert a `-M` string into Pandoc inlines (splitting on whitespace, preserving text).
fn str_to_meta_inlines(s: &str) -> Vec<Inline> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (i, w) in s.split_whitespace().enumerate() {
        if i > 0 {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(w.to_string()));
    }
    out
}

/// Extract citation IDs from a `nocite` metadata value (e.g. `"@*"`, `"@a, @b"`, `"[@a; @b]"`).
fn extract_nocite_ids(s: &str, east_asian: bool) -> Vec<String> {
    // Special case: pandoc's Markdown parser accepts `@*` in nocite metadata even though
    // `*` isn't a normal cite key character.
    let mut ids = Vec::new();
    let mut found_star = false;
    let mut cleaned = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@'
            && bytes.get(i + 1) == Some(&b'*')
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && !bytes.get(i + 2).is_some_and(|b| b.is_ascii_alphanumeric())
        {
            found_star = true;
            i += 2;
            continue;
        }
        if let Some(ch) = s[i..].chars().next() {
            cleaned.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    if found_star {
        ids.push("*".to_string());
    }
    let inls = markdown::parse_inlines(&cleaned, east_asian);
    collect_cite_ids(&inls, &mut ids);
    ids
}

fn collect_cite_ids(inls: &[Inline], out: &mut Vec<String>) {
    for il in inls {
        match il {
            Inline::Cite(cs, _) => {
                for c in cs {
                    out.push(c.id.clone());
                }
            }
            Inline::Emph(x)
            | Inline::Underline(x)
            | Inline::Strong(x)
            | Inline::Strikeout(x)
            | Inline::Superscript(x)
            | Inline::Subscript(x)
            | Inline::SmallCaps(x)
            | Inline::Quoted(_, x)
            | Inline::Span(_, x)
            | Inline::Link(_, x, _, _) => collect_cite_ids(x, out),
            _ => {}
        }
    }
}
