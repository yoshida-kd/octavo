//! The Typst after pandoc (`octavo deck`, internal): what `build._build_one` does to pandoc's
//! output for the backends typst, typst-slides, typst-slides-handout and typst-notes —
//! `md.drop_output_macros`, then the backend's postprocess (`TypstSlidesBackend.postprocess`,
//! `TypstBackend.postprocess`, `Backend.postprocess`): missing citations unlinked; for a deck,
//! sections with content made slides, the `#let octavo = (…)` block, the template, the
//! cross-reference rules and the end mark; for a handout its meta block and template.
//! Two more stages, by `stage`: `script` = `TypstNotesBackend.final_markdown` (the notes only,
//! for the script) and `sheet` = `build.reference_sheet_md` (a deck's reference sheet).
//!
//! The requests are `octavo/prepare.py::deck_request` / `script_request` / `sheet_request`
//! (Python resolves the config, the templates and the fonts table); the answer is
//! `{text, report}`. The remembered cuts (`prepare_source`) and the checks after writing stay
//! in Python for now.

use std::collections::HashSet;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Value, json};

use super::Msg;
use super::md;
use super::preprocess::{content_escape, is_py_ws, py_str, py_strip, typst_string};

const META_KEYS: [&str; 5] = ["title", "subtitle", "author", "institute", "date"];

static MANY_NEWLINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());
// pandoc links a citation to its entry as `#link(<ref-key>)[`, or `#link(label("ref-key"))[` when
// the key has characters a `<…>` label cannot hold
static CSL_LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"#link\((?:<ref-([^>]+)>|label\("ref-((?:[^"\\]|\\.)*)"\))\)\["#).unwrap()
});
static NATIVE_CITE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"#cite\((?:<([^>]+)>|label\("((?:[^"\\]|\\.)*)"\))[^)]*\)"#).unwrap()
});
static NATIVE_AT: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<![\w\\])@([\w\-.:]+)(\[[^\[\]]*\])?").unwrap());
static UNESCAPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\(.)").unwrap());
static HEADING_EQ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(=+) ").unwrap());
static HEADING_FN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#heading\(level: (\d+)").unwrap());
static LABEL_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^<[^<>\s]+>$").unwrap());
static IMPORTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"#octavo-(?:theorem|restate|figure-group)\b").unwrap());
static FOOTNOTE_DEF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[\^[^\]]+\]:").unwrap());
static CITE_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@[\w*][\w:.#$%&+?<>~/-]*").unwrap());
const NOTE_OPEN: &str = "#octavo-note[ // octavo-note";
const NOTE_CLOSE: &str = "] // octavo-note";
static HEADING_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^=+ (.*?)(?:\s*<[^<>\s]+>)?\s*$").unwrap());

/// The key of a CSL_LINK / NATIVE_CITE match (a `label("…")` string unescaped).
fn key_of(c: &regex::Captures<'_>) -> String {
    match c.get(1) {
        Some(m) => m.as_str().to_string(),
        None => UNESCAPE.replace_all(&c[2], "$1").into_owned(),
    }
}

/// Where the `]` closing the `[` at byte `start` is (`\]` not counted).
fn closing(s: &str, start: usize) -> Option<usize> {
    let b = s.as_bytes();
    let (mut depth, mut i) = (0i64, start);
    while i < b.len() {
        match b[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// `typst.unlink_missing_citations`: citations of keys not in the .bib in a form that does not
/// stop Typst. (text, the missing keys in the order met).
pub fn unlink_missing_citations(typ: &str, entries: &HashSet<String>, native: bool) -> (String, Vec<String>) {
    let mut gone: Vec<String> = Vec::new();
    let add = |k: &str, gone: &mut Vec<String>| {
        if !gone.iter().any(|g| g == k) {
            gone.push(k.to_string());
        }
    };
    let mut out = String::with_capacity(typ.len());
    let mut pos = 0;
    for c in CSL_LINK.captures_iter(typ) {
        let m = c.get(0).unwrap();
        let key = key_of(&c);
        if m.start() < pos || entries.contains(&key) {
            continue;
        }
        let Some(end) = closing(typ, m.end() - 1) else { continue };
        add(&key, &mut gone);
        out.push_str(&typ[pos..m.start()]);
        out.push_str(&typ[m.end()..end]);
        pos = end + 1;
    }
    out.push_str(&typ[pos..]);
    if !native {
        return (out, gone);
    }
    let strong = |k: &str| format!("#strong({})", typst_string(&format!("{k}?")));
    let typ = NATIVE_CITE
        .replace_all(&out, |c: &regex::Captures<'_>| {
            let k = key_of(c);
            if entries.contains(&k) {
                c[0].to_string()
            } else {
                add(&k, &mut gone);
                strong(&k)
            }
        })
        .into_owned();
    let mut res = String::with_capacity(typ.len());
    let mut last = 0;
    for c in NATIVE_AT.captures_iter(&typ) {
        let c = c.expect("regex match");
        let m = c.get(0).unwrap();
        res.push_str(&typ[last..m.start()]);
        last = m.end();
        let mut k = c[1].to_string();
        let mut tail = String::new();
        while let Some(ch) = k.chars().last() {
            if !(ch == '.' || ch == ':') || entries.contains(&k) {
                break;
            }
            k.pop();
            tail.insert(0, ch);
        }
        if k.is_empty() || entries.contains(&k) || typ.contains(&format!("<{k}>")) {
            res.push_str(m.as_str());
            continue;
        }
        add(&k, &mut gone);
        let group2 = c.get(2).map(|g| g.as_str());
        match group2 {
            Some(g) if tail.is_empty() => {
                res.push_str(&format!("{} ({})", strong(&k), &g[1..g.len() - 1]));
            }
            _ => {
                res.push_str(&strong(&k));
                res.push_str(&tail);
                res.push_str(group2.unwrap_or(""));
            }
        }
    }
    res.push_str(&typ[last..]);
    (res, gone)
}

/// `typst_slides.heading_level`: the depth of a heading line in pandoc's Typst, else None.
pub fn heading_level(line: &str) -> Option<usize> {
    if let Some(c) = HEADING_EQ.captures(line) {
        return Some(c[1].len());
    }
    HEADING_FN.captures(line).and_then(|c| c[1].parse().ok())
}

/// `typst_slides.promote_sections_with_content`: a heading above the slide level with text right
/// under it becomes a titled slide (still counted as a section, still the running header).
pub fn promote_sections_with_content(typ: &str, slide_level: usize) -> String {
    let mut lines: Vec<String> = typ.split('\n').map(str::to_string).collect();
    for i in 0..lines.len() {
        let line = lines[i].clone();
        let Some(lv) = heading_level(&line) else { continue };
        if lv >= slide_level {
            continue;
        }
        let mut j = i + 1;
        while j < lines.len() {
            let s = py_strip(&lines[j]);
            if s.is_empty() || LABEL_LINE.is_match(s) {
                j += 1;
            } else {
                break;
            }
        }
        if j < lines.len() && heading_level(&lines[j]).is_none() {
            let promoted = if line.starts_with('=') {
                "=".repeat(slide_level - lv) + &line
            } else {
                line.replacen(
                    &format!("#heading(level: {lv}"),
                    &format!("#heading(level: {slide_level}"),
                    1,
                )
            };
            let step = if line.contains("numbering: none") || lv != 1 {
                ""
            } else {
                "#[#metadata(none) <octavo-section-step>]\n"
            };
            let mark = match HEADING_TITLE.captures(&line) {
                Some(c) if !c[1].is_empty() => {
                    format!("#metadata([{}]) <octavo-header-section>\n", &c[1])
                }
                _ => String::new(),
            };
            lines[i] = format!("{step}{mark}{promoted}");
        }
    }
    lines.join("\n")
}

fn quoted_list(names: &[String]) -> String {
    names.iter().map(|n| format!("\"{n}\", ")).collect()
}

/// `typst.font_expr(lang, 'sans', override)` with the table passed in (`fonts.sans`).
pub(crate) fn font_expr(lang: &str, sans: &Value, over: &Value) -> String {
    let names: Vec<String> = match over {
        Value::Null => Vec::new(),
        Value::Array(a) => a.iter().map(py_str).collect(),
        v => vec![py_str(v)],
    };
    if !names.is_empty() {
        return format!("({})", quoted_list(&names));
    }
    let latin = sans[0].as_str().unwrap_or("");
    let cjk: Vec<String> = sans[1].as_array().map(|a| a.iter().map(py_str).collect()).unwrap_or_default();
    let first = if lang == "ja" {
        format!("(name: \"{latin}\", covers: \"latin-in-cjk\")")
    } else {
        format!("\"{latin}\"")
    };
    format!("({first}, {})", quoted_list(&cjk))
}

fn flag(v: &Value) -> &'static str {
    if v.as_bool().unwrap_or(false) { "true" } else { "false" }
}

/// `TypstSlidesBackend.meta_block`: the `#let octavo = (…)` the template reads.
fn meta_block(req: &Value, slide_level: usize) -> String {
    let cfg = &req["cfg"];
    let ctx = &req["ctx"];
    let lang = ctx["lang"].as_str().unwrap_or("");
    let anonymous = ctx["anonymous"].as_bool().unwrap_or(false);
    let drop: Vec<&str> = if anonymous {
        cfg["anonymous_drop_meta"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
    } else {
        Vec::new()
    };
    let sep = if lang == "ja" { "、" } else { ", " };
    let mut fields = Vec::new();
    for k in META_KEYS {
        let v = if drop.contains(&k) { &Value::Null } else { ctx["meta"].get(k).unwrap_or(&Value::Null) };
        let text = match v {
            Value::Null => None,
            Value::Array(a) => Some(a.iter().map(py_str).collect::<Vec<_>>().join(sep)),
            v => Some(py_str(v)),
        };
        fields.push(match text {
            Some(t) if !t.is_empty() => format!("  {k}: [{}]", content_escape(&t)),
            _ => format!("  {k}: none"),
        });
    }
    let opt = |v: &Value, f: &dyn Fn(&str) -> String| v.as_str().map_or("none".to_string(), f);
    fields.push(format!("  lang: \"{lang}\""));
    fields.push(format!("  slide-level: {slide_level}"));
    fields.push(format!("  aspect: \"{}\"", cfg["slides_aspect"].as_str().unwrap_or("")));
    fields.push(format!("  numbering: {}", opt(&cfg["slides_numbering"], &|s| format!("\"{s}\""))));
    fields.push(format!("  section-slides: {}", flag(&cfg["slides_section_slides"])));
    fields.push(format!("  accent: {}", opt(&cfg["slides_accent"], &|s| format!("rgb(\"{s}\")"))));
    fields.push(format!("  running-header: {}", flag(&cfg["slides_running_header"])));
    fields.push(format!("  font: {}", font_expr(lang, &req["fonts"]["sans"], &cfg["slides_font"])));
    format!("#let octavo = (\n{},\n)\n", fields.join(",\n"))
}

/// `typst.handout_meta`: the `#let octavo = (…)` the handout template reads.
fn handout_meta(req: &Value) -> String {
    let cfg = &req["cfg"];
    let ctx = &req["ctx"];
    let lang = ctx["lang"].as_str().unwrap_or("");
    let drop: Vec<&str> = if ctx["anonymous"].as_bool().unwrap_or(false) {
        cfg["anonymous_drop_meta"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut fields = Vec::new();
    for k in META_KEYS {
        let v = if drop.contains(&k) { &Value::Null } else { ctx["meta"].get(k).unwrap_or(&Value::Null) };
        fields.push(match v {
            Value::Array(a) => format!(
                "  {k}: ({})",
                a.iter().map(|x| format!("[{}], ", content_escape(&py_str(x)))).collect::<String>()
            ),
            Value::Null => format!("  {k}: none"),
            Value::String(s) if s.is_empty() => format!("  {k}: none"),
            v => format!("  {k}: [{}]", content_escape(&py_str(v))),
        });
    }
    let mut brk = cfg["pagebreak"].as_str().map(str::to_string);
    if brk.as_deref() == Some("session") {
        // with session markers they break the pages (always); without, `#` is the session
        brk = if ctx["has_sessions"].as_bool().unwrap_or(false) { None } else { Some("section".into()) };
    }
    let sans = &req["fonts"]["sans"];
    fields.push(format!("  lang: \"{lang}\""));
    fields.push(format!("  font: {}", font_expr(lang, sans, &cfg["font"])));
    fields.push(format!("  head-font: {}", font_expr(lang, sans, &Value::Null)));
    fields.push(format!("  bold-font: {}", font_expr(lang, sans, &Value::Null)));
    fields.push(format!("  fontsize: {}", py_str(&cfg["fontsize"])));
    fields.push(format!("  toc: {}", flag(&ctx["toc"])));
    fields.push(format!("  toc-depth: {}", cfg["toc_depth"].as_i64().unwrap_or(0)));
    fields.push(format!("  numbering: {}", flag(&ctx["numbers_sections"])));
    fields.push(format!("  first-section: {}", ctx["first_section"].as_i64().unwrap_or(1)));
    fields.push(format!(
        "  pagebreak: {}",
        brk.filter(|b| !b.is_empty()).map_or("none".to_string(), |b| format!("\"{b}\""))
    ));
    format!("#let octavo = (\n{},\n)\n", fields.join(",\n"))
}

/// `typst.crossref_rules(ctx, section)` (`count-unnumbered` for decks).
pub(crate) fn crossref_rules(req: &Value, section: &str) -> String {
    let ctx = &req["ctx"];
    let within = flag(&json!(ctx["numbering_mode"].as_str() == Some("section")));
    let kinds: Vec<String> = ctx["theorem_kinds"].as_array().map(|a| a.iter().map(py_str).collect()).unwrap_or_default();
    let fixed: String = ctx["fixed_numbers"]
        .as_object()
        .map(|o| o.iter().map(|(k, v)| format!("\"{k}\": \"{}\", ", py_str(v))).collect())
        .unwrap_or_default();
    let args = format!(
        "lang: \"{}\", within: {within}, section: {section}, count-unnumbered: {}, \
         offset: {}, preset: {}, theorem-kinds: ({}), fixed: ({})",
        ctx["lang"].as_str().unwrap_or(""),
        flag(&req["backend"]["is_slides"]),
        ctx["first_section"].as_i64().unwrap_or(1) - 1,
        ctx["crossref_preset"].as_i64().unwrap_or(0),
        quoted_list(&kinds),
        if fixed.is_empty() { ":".to_string() } else { fixed },
    );
    format!(
        "{}\n#show: octavo-crossref-rules.with({args})\n",
        req["templates"]["crossref"].as_str().unwrap_or("")
    )
}

/// The answer to a request (see the module's comment).
pub fn deck(req: &Value) -> Value {
    match req["stage"].as_str() {
        Some("script") => script(req),
        Some("sheet") => json!({"text": sheet(req), "report": []}),
        _ => finish(req),
    }
}

/// The .typ from pandoc's Typst output.
fn finish(req: &Value) -> Value {
    let ctx = &req["ctx"];
    let macros: Vec<&str> = ctx["math_macros"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let text = md::drop_output_macros(req["text"].as_str().unwrap_or(""), &macros);
    // Backend.postprocess
    let text = format!("{}\n", py_strip(&MANY_NEWLINES.replace_all(&text, "\n\n")));
    // TypstBackend.postprocess
    let entries: HashSet<String> = ctx["entries"].as_array().map(|a| a.iter().map(py_str).collect()).unwrap_or_default();
    let native = req["backend"]["native_citations"].as_bool().unwrap_or(false);
    let (mut body, gone) = unlink_missing_citations(&text, &entries, native);
    let mut report = Vec::new();
    if !gone.is_empty() {
        report.push(Msg::new(
            Some("warning"),
            "not in the .bib, shown as \"key?\" (the PDF is made anyway; octavo check cites \
             lists them): {keys}",
            [("keys", json!(gone.join(", ")))],
        ));
    }
    let name = req["backend"]["name"].as_str().unwrap_or("");
    let layout = req["templates"]["layout"].as_str().unwrap_or("").trim_end_matches(is_py_ws);
    if name == "typst-poster" {
        let out = format!(
            "// octavo build --to {name} が作った。手で直さない。\n{}\n{layout}\n\n{}\n{body}\n",
            crate::build::poster::meta_block(req),
            crossref_rules(req, "none"),
        );
        return json!({"text": out, "report": report});
    }
    if !req["backend"]["is_slides"].as_bool().unwrap_or(false) {
        if ctx["is_handout"].as_bool().unwrap_or(false) {
            body = format!(
                "// octavo build --to {name} が作った。手で直さない。\n{}\n{layout}\n\n{}\n{body}\n\n\
                 #context [#metadata(octavo-page-mark()) <octavo-end>]\n",
                handout_meta(req),
                crossref_rules(req, "auto"),
            );
        } else if !ctx["standalone"].as_bool().unwrap_or(false) && IMPORTS.is_match(&body) {
            // body.typ / appendix.typ are included by main.typ, whose imports do not reach them
            body = format!(
                "#import \"crossref.typ\": octavo-theorem, octavo-restate, octavo-figure-group\n\n{body}"
            );
        }
        return json!({"text": body, "report": report});
    }
    // TypstSlidesBackend.postprocess
    let levels: Vec<usize> = body.split('\n').filter_map(heading_level).collect();
    let given = ctx["slide_level"].as_i64().filter(|&n| n != 0);
    let slide_level = match given {
        // a lecture's session: the level found over the whole notes, shifted as pandoc shifted
        Some(n) => (n + ctx["shift_headings"].as_i64().unwrap_or(0)).max(1) as usize,
        None if levels.contains(&1) && levels.contains(&2) => 2,
        None => levels.iter().copied().min().unwrap_or(1),
    };
    if req["cfg"]["slides_section_slides"].as_bool().unwrap_or(false) {
        // the section has a slide of its own: none with the title alone
        body = body.replace(&format!("{}\n", super::md::EMPTY_SECTION), "");
    }
    if slide_level >= 2 {
        body = promote_sections_with_content(&body, slide_level);
    }
    let section = if let Some(n) = ctx["crossref_section"].as_i64() {
        n.to_string()
    } else if ctx["crossref_preset"].as_i64().unwrap_or(0) != 0 || slide_level >= 2 {
        "auto".to_string()
    } else {
        "none".to_string()
    };
    let out = format!(
        "// octavo build --to {name} が作った。手で直さない。\n{}\n{layout}\n\n{}\n{body}\n\n#metadata(none) <octavo-deck-end>\n",
        meta_block(req, slide_level),
        crossref_rules(req, &section),
    );
    json!({"text": out, "report": report})
}

fn py_lstrip_len(l: &str) -> usize {
    l.chars().take_while(|c| is_py_ws(*c)).count()
}

/// `TypstNotesBackend.final_markdown`: the notes only, as the arguments of `#octavo-script`, and
/// the footnote definitions they may cite.
fn script(req: &Value) -> Value {
    let body = req["body"].as_str().unwrap_or("");
    let (mut notes, mut defs): (Vec<Vec<&str>>, Vec<&str>) = (Vec::new(), Vec::new());
    let mut cur: Option<Vec<&str>> = None;
    let (mut in_def, mut skip) = (false, false);
    for line in body.split('\n') {
        let bare = py_strip(line);
        if skip {
            // the closing ``` of the opening raw block
            skip = false;
            continue;
        }
        if let Some(c) = cur.as_mut() {
            if bare == NOTE_CLOSE && c.last().is_some_and(|l| py_strip(l) == "```{=typst}") {
                c.pop();
                notes.push(cur.take().unwrap());
                continue;
            }
            c.push(line);
            continue;
        }
        if bare == NOTE_OPEN {
            // the ```{=typst} before it is on the line above
            cur = Some(Vec::new());
            skip = true;
            continue;
        }
        if FOOTNOTE_DEF.is_match(line) {
            in_def = true;
            defs.push(line);
            continue;
        }
        if in_def && (line.starts_with([' ', '\t']) || bare.is_empty()) {
            defs.push(line);
            continue;
        }
        in_def = false;
    }
    let report = vec![Msg::new(
        Some("script"),
        "{n} {n|note|notes} under the slides of {deck}",
        [("n", json!(notes.len())), ("deck", req["deck_shown"].clone())],
    )];
    let call = format!(
        "#octavo-script(json(\"{}\"), \"{}\")",
        req["pages_name"].as_str().unwrap_or(""),
        req["deck"].as_str().unwrap_or("")
    );
    if notes.is_empty() {
        let text = format!("```{{=typst}}\n{call}\n```\n\n{}", defs.join("\n"));
        return json!({"text": text, "report": report});
    }
    let mut out: Vec<String> = vec![format!("```{{=typst}}\n{call}[\n```"), String::new()];
    for (i, n) in notes.iter().enumerate() {
        let joined = n.join("\n");
        let text = joined.trim_matches('\n');
        // notes inside a list are indented: take the common indent off
        let ind = text
            .split('\n')
            .filter(|l| !py_strip(l).is_empty())
            .map(py_lstrip_len)
            .min()
            .unwrap_or(0);
        out.push(text.split('\n').map(|l| l.chars().skip(ind).collect::<String>()).collect::<Vec<_>>().join("\n"));
        out.push(String::new());
        out.push(format!("```{{=typst}}\n{}\n```", if i + 1 < notes.len() { "][" } else { "]" }));
        out.push(String::new());
    }
    out.extend(defs.iter().map(|d| d.to_string()));
    json!({"text": out.join("\n") + "\n", "report": report})
}

/// `build.reference_sheet_md`: the deck's citations (and its nocite:) as a sheet's nocite.
fn sheet(req: &Value) -> String {
    let lang = req["lang"].as_str().unwrap_or("");
    let title = match req["reference_section_title"].as_str().filter(|s| !s.is_empty()) {
        Some(t) => t.to_string(),
        None => if lang == "ja" { "参考文献" } else { "References" }.to_string(),
    };
    let deck_title = match &req["title"] {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(s) if s.is_empty() => String::new(),
        v => py_strip(&py_str(v)).to_string(),
    };
    let head = if deck_title.is_empty() { title } else { format!("{title} — {deck_title}") };
    let mut cites: Vec<String> = Vec::new();
    let keys = req["keys"].as_array().into_iter().flatten().map(|k| format!("@{}", py_str(k)));
    let more = CITE_KEY.find_iter(req["nocite"].as_str().unwrap_or("")).map(|m| m.as_str().to_string());
    for c in keys.chain(more) {
        if !cites.contains(&c) {
            cites.push(c);
        }
    }
    format!(
        "---\ntitle: \"\"\nauthor: \"\"\ntoc: false\nnocite: \"{}\"\n---\n\n# {head} {{.unnumbered}}\n\n::: {{#refs}}\n:::\n",
        cites.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::cases::{check, render_report_line};

    fn as_python(key: &str) {
        check(key, |r| {
            let mut ans = deck(&r["args"]["request"]);
            let lines: Vec<Value> = ans["report"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| Value::String(render_report_line(m)))
                .collect();
            ans["report"] = Value::Array(lines);
            ans
        });
    }

    #[test]
    fn deck_as_python() {
        as_python("deck.postprocess");
    }

    #[test]
    fn script_as_python() {
        as_python("deck.script");
    }

    #[test]
    fn sheet_as_python() {
        as_python("deck.sheet");
    }

    fn keys(k: &[&str]) -> HashSet<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn missing_citations_are_unlinked() {
        let typ = "see #link(<ref-a>)[A 2000] and #link(<ref-b>)[b? [x]] and #link(label(\"ref-c/d\"))[c?].";
        let (out, gone) = unlink_missing_citations(typ, &keys(&["a"]), false);
        assert_eq!(out, "see #link(<ref-a>)[A 2000] and b? [x] and c?.");
        assert_eq!(gone, vec!["b", "c/d"]);
        let (out, gone) = unlink_missing_citations(
            "@a and @b. and @c[p. 4] and @d:x and #cite(<e>) and \\@f and <g> @g",
            &keys(&["a"]),
            true,
        );
        assert_eq!(
            out,
            "@a and #strong(\"b?\"). and #strong(\"c?\") (p. 4) and #strong(\"d:x?\") and \
             #strong(\"e?\") and \\@f and <g> @g"
        );
        assert_eq!(gone, vec!["e", "b", "c", "d:x"]);
    }

    #[test]
    fn sections_with_content_become_slides() {
        let typ = "= Part\n\n== Slide\ntext\n= Aims <sec-aims>\n\n- one\n#heading(level: 1, numbering: none)[References]\nx";
        assert_eq!(
            promote_sections_with_content(typ, 2),
            "= Part\n\n== Slide\ntext\n#[#metadata(none) <octavo-section-step>]\n\
             #metadata([Aims]) <octavo-header-section>\n== Aims <sec-aims>\n\n- one\n\
             #heading(level: 2, numbering: none)[References]\nx"
        );
        assert_eq!(heading_level("=== x"), Some(3));
        assert_eq!(heading_level("#heading(level: 4)[x]"), Some(4));
        assert_eq!(heading_level("==x"), None);
    }

    #[test]
    fn promote_sections_keeps_trailing_empty_and_level3_step_rules() {
        let typ = "= 背景\n<sec:1>\n== 問い\n<q>\n本文\n\n\
                   = 今日の狙い\n<aim>\n- 箇条\n\n\
                   #heading(level: 1, numbering: none)[参考文献]\n<bibliography>\n#block[x]\n\n\
                   = まとめ\n<end>\n";
        let promoted = promote_sections_with_content(typ, 2);
        let out: Vec<&str> = promoted.split('\n').collect();
        assert!(out.contains(&"= 背景"));
        assert!(out.contains(&"== 今日の狙い"));
        assert!(out.contains(&"#heading(level: 2, numbering: none)[参考文献]"));
        assert!(out.contains(&"= まとめ"));

        let lv3 = promote_sections_with_content("= 回\n\n== 節\n\n本文\n\n=== 1枚\n\n本文\n", 3);
        assert!(lv3.contains("=== 節"));
        assert!(!lv3.contains("<octavo-section-step>"));
        assert!(lv3.contains("#metadata([節]) <octavo-header-section>\n=== 節"));
        let labeled = promote_sections_with_content("= 回\n\n== 節 <sec-x>\n\n本文\n", 3);
        assert!(labeled.contains("#metadata([節]) <octavo-header-section>"));
        let top = promote_sections_with_content("= 回\n\n本文\n", 3);
        assert!(top.contains("<octavo-section-step>"));
        assert!(top.contains("=== 回"));
    }

    #[test]
    fn unlink_missing_citations_edge_cases() {
        // Escaped brackets and nested brackets inside CSL link text
        let typ = "A (#link(<ref-gone>)[#strong[gone?]]) and \
                   Yamada (#link(<ref-there>)[2021]) and #link(<ref-x_y>)[x\\]y [b]].";
        let (out, gone) = unlink_missing_citations(typ, &keys(&["there"]), false);
        assert_eq!(
            out,
            "A (#strong[gone?]) and Yamada (#link(<ref-there>)[2021]) and x\\]y [b]."
        );
        assert_eq!(gone, vec!["gone", "x_y"]);

        // Label strings with slashes and escaped quotes (Priorwork DOI keys)
        let typ = "\\(#link(label(\"ref-PRIORWORK:10.1093/jopart/muy069\"))\
                   [#strong[PRIORWORK:10.1093/jopart/muy069?]]) and \
                   #link(label(\"ref-a/b\"))[2020] and #link(label(\"ref-q\\\"x\"))[#strong[q?]].";
        let (out, gone) = unlink_missing_citations(typ, &keys(&["a/b"]), false);
        assert_eq!(
            out,
            "\\(#strong[PRIORWORK:10.1093/jopart/muy069?]) and \
             #link(label(\"ref-a/b\"))[2020] and #strong[q?]."
        );
        assert_eq!(gone, vec!["PRIORWORK:10.1093/jopart/muy069", "q\"x"]);

        let (out, _) = unlink_missing_citations(
            "#cite(label(\"PRIORWORK:10.1/x\"), form: \"prose\") and #cite(label(\"a/b\")).",
            &keys(&["a/b"]),
            true,
        );
        assert_eq!(out, "#strong(\"PRIORWORK:10.1/x?\") and #cite(label(\"a/b\")).");

        // Nothing changes when every referenced key exists
        let clean = "A #link(<ref-a>)[2020] and @fig-x in raw Typst and #cite(<b>).";
        assert_eq!(
            unlink_missing_citations(clean, &keys(&["a"]), false),
            (clean.to_string(), vec![])
        );

        // Native citations leave defined labels untouched
        let native = "@k1 and #cite(<k2>, form: \"prose\") and @k3[p.~4] and @there. \
                      See @lab, <lab> and @gone.";
        let (out, gone) = unlink_missing_citations(native, &keys(&["there"]), true);
        assert_eq!(
            out,
            "#strong(\"k1?\") and #strong(\"k2?\") and #strong(\"k3?\") (p.~4) and \
             @there. See @lab, <lab> and #strong(\"gone?\")."
        );
        assert_eq!(gone, vec!["k2", "k1", "k3", "gone"]);
    }
}
