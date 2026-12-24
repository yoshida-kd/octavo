//! What LaTeX, Beamer and Word write into the Markdown before pandoc (`fmt_*` of
//! `octavo/backends/{latex,beamer,docx,base}.py`), and what follows pandoc for the two TeX ones.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;

use super::crossref::{self, Env, Item};

static LIST_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d+[.)]|#|\||>|```|~~~|\$\$|:::)").unwrap());
static HYPERTARGET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\\hypertarget\{[^}]*\}\{%\n(.*?)\}\n").unwrap());
static LONGTABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\\begin\{longtable\}.*?\\end\{longtable\}").unwrap());
static NEWLINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());
static LABELLED: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?s)\\\[((?:(?!\\\]).)*?\\label\{eq-[^}]+\}(?:(?!\\\]).)*?)\\\]").unwrap()
});
static TABLE_LEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*(?:Table)?:[ \t]+)").unwrap());

fn raw(tex: &str) -> String {
    format!("```{{=latex}}\n{tex}\n```")
}

/// `latex.tex_escape`: text put into LaTeX without going through pandoc.
pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    // Python replaces one character after another: the braces of `\textasciitilde{}` come after
    // the braces have been escaped, so a single pass gives the same text.
    for c in s.chars() {
        match c {
            '\\' => out.push_str(r"\textbackslash{}"),
            '&' | '%' | '$' | '#' | '_' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '~' => out.push_str(r"\textasciitilde{}"),
            '^' => out.push_str(r"\textasciicircum{}"),
            c => out.push(c),
        }
    }
    out
}

/// `latex.latex_ref`.
pub(crate) fn reference(item: &Item, short: bool, lang: &str) -> String {
    let label = item.label.as_deref().unwrap_or("None");
    let r = if item.kind == "eq" { format!("\\eqref{{{label}}}") } else { format!("\\ref{{{label}}}") };
    if short {
        return r;
    }
    let ja = lang == "ja";
    if item.kind == "sec" {
        return match (item.appendix, ja) {
            (true, true) => format!("付録{r}"),
            (true, false) => format!("Appendix~{r}"),
            (false, true) => format!("第{r}節"),
            (false, false) => format!("Section~{r}"),
        };
    }
    let word = if !item.word.is_empty() {
        item.word.as_str()
    } else {
        match (item.kind.as_str(), ja) {
            ("fig", true) => "図",
            ("fig", false) => "Figure",
            ("tbl", true) => "表",
            ("tbl", false) => "Table",
            (_, true) => "式",
            (_, false) => "Equation",
        }
    };
    if ja { format!("{word}{r}") } else { format!("{word}~{r}") }
}

/// `@fig-x` in this backend's form (`fmt_ref`).
pub(crate) fn fmt_ref(backend: &str, item: &Item, short: bool, lang: &str, local: &BTreeSet<String>) -> String {
    if backend != "docx" {
        return format!("`{}`{{=latex}}", reference(item, short, lang));
    }
    let text = crossref::text_of(item, lang, short);
    match item.label.as_deref() {
        Some(lab) if item.kind != "eq" && local.contains(lab) => format!("[{text}](#{lab})"),
        _ => text,
    }
}

pub(crate) fn fmt_pagebreak(backend: &str) -> &'static str {
    match backend {
        "latex" => "```{=latex}\n\\clearpage\n```",
        "docx" => "```{=openxml}\n<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>\n```",
        _ => "",
    }
}

pub(crate) fn fmt_session(backend: &str, standalone: bool) -> String {
    if backend == "latex" && standalone { format!("\n{}\n", raw("\\clearpage")) } else { String::new() }
}

/// `each`: every section of the appendix on a new page (lecture notes; the body has its sessions).
pub(crate) fn fmt_appendix_start(backend: &str, standalone: bool, each: bool) -> String {
    match (backend, standalone) {
        ("latex", true) if each => format!(
            "\n{}\n",
            raw("\\clearpage\n\\appendix\n\\let\\octavosection\\section\n\\renewcommand{\\section}{\\clearpage\\octavosection}")
        ),
        ("latex", true) => format!("\n{}\n", raw("\\clearpage\n\\appendix")),
        ("latex", false) => format!("\n{}\n", raw("\\appendix")),
        _ => String::new(),
    }
}

/// `part`: `open` (before the figure) | `middle` (the note's opening line) | `close`.
pub(crate) fn fmt_figure_note(backend: &str, part: &str) -> String {
    match (backend, part) {
        ("beamer", "middle") => format!("\n{}\n", raw("\\par\\begingroup\\footnotesize")),
        ("beamer", "close") => format!("\n{}\n", raw("\\par\\endgroup")),
        ("latex", "middle") => "::: {.octavo-figure-note}".into(),
        ("docx", "middle") => "::: {custom-style=\"Figure Note\"}".into(),
        ("latex" | "docx", "close") => ":::".into(),
        _ => String::new(),
    }
}

/// Beamer's figure: it has to fit the frame, so its height is limited.
pub(crate) fn beamer_figure(rel: &str, cap: &str, label: Option<&str>, captions: bool) -> String {
    let label = label.unwrap_or("");
    let image = |height: &str| {
        format!("\\includegraphics[width=\\linewidth,height={height}\\textheight,keepaspectratio]{{{rel}}}")
    };
    if !captions || (cap.is_empty() && label.is_empty()) {
        return format!("\n{}\n", raw(&format!("\\begin{{center}}\n{}\n\\end{{center}}", image("0.7"))));
    }
    let lab = if label.is_empty() { String::new() } else { format!("\\label{{{label}}}") };
    format!(
        "\n{}\n",
        raw(&format!(
            "\\begin{{figure}}\n\\centering\n{}\n\\caption{{{}}}{lab}\n\\end{{figure}}",
            image("0.62"),
            escape(cap)
        ))
    )
}

/// The table environment around a table the analysis wrote; `rel` has no extension.
pub(crate) fn table(backend: &str, name: &str, rel: &str, caption: &str, label: &str) -> String {
    let (place, input) = if backend == "beamer" {
        ("", format!("\\IfFileExists{{{rel}.tex}}{{\\input{{{rel}}}}}{{[{name}.tex ?]}}"))
    } else {
        ("[htbp]", format!("\\inputtable{{{rel}}}"))
    };
    format!(
        "\n{}\n",
        raw(&format!(
            "\\begin{{table}}{place}\n\\centering\n\\caption{{{}}}\\label{{{label}}}\n{input}\n\\end{{table}}",
            escape(caption)
        ))
    )
}

/// `base.bold_head`: the head word on the first paragraph of the block.
fn bold_head(head: &str, title: &str, body: &str, lang: &str) -> String {
    let ja = lang == "ja";
    let tt = match (title.is_empty(), ja) {
        (true, _) => String::new(),
        (false, true) => format!("（{title}）"),
        (false, false) => format!(" ({title})."),
    };
    let lead = format!("**{head}**{tt}{}", if ja { "　" } else { " " });
    let mut lines: Vec<String> = body.split('\n').map(str::to_string).collect();
    for i in 0..lines.len() {
        if lines[i].trim().is_empty() {
            continue;
        }
        if LIST_START.is_match(&lines[i]) {
            return format!("{}\n\n{body}", lead.trim_end());
        }
        lines[i] = format!("{lead}{}", lines[i].trim_start());
        return lines.join("\n");
    }
    lead.trim_end().to_string()
}

pub(crate) fn fmt_theorem(backend: &str, env: &Env, item: Option<&Item>, title: &str, body: &str, lang: &str) -> String {
    let label = item.and_then(|i| i.label.as_deref()).filter(|l| !l.is_empty());
    if backend == "latex" {
        let opt = if title.is_empty() { String::new() } else { format!("[{}]", escape(title)) };
        let lab = label.map(|l| format!("\\label{{{l}}}")).unwrap_or_default();
        return format!(
            "{}\n\n{}\n\n{}",
            raw(&format!("\\begin{{{}}}{opt}{lab}", env.name)),
            body.trim_matches('\n'),
            raw(&format!("\\end{{{}}}", env.name))
        );
    }
    let head = item.map_or_else(|| env.word.clone(), |i| crossref::text_of(i, lang, false));
    let ident = label.map(|l| format!("#{l} ")).unwrap_or_default();
    format!("::: {{{ident}custom-style=\"Theorem\"}}\n{}\n:::", bold_head(&head, title, body, lang))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fmt_restate(
    backend: &str,
    env: &Env,
    item: Option<&Item>,
    title: &str,
    body: &str,
    short: bool,
    lang: &str,
    local: &BTreeSet<String>,
) -> String {
    let ja = lang == "ja";
    let text = || item.map_or_else(|| env.word.clone(), |i| crossref::text_of(i, lang, false));
    if backend != "latex" {
        let head = text();
        if short {
            let tt = match (title.is_empty(), ja) {
                (true, _) => String::new(),
                (false, true) => format!("　{title}"),
                (false, false) => format!(" {title}"),
            };
            return format!("**{head}**{tt}\n");
        }
        return format!("::: {{custom-style=\"Theorem\"}}\n{}\n:::", bold_head(&head, title, body, lang));
    }
    let here = item.filter(|i| i.label.as_deref().is_some_and(|l| !l.is_empty() && local.contains(l)));
    let head = here.map_or_else(text, |i| reference(i, false, lang));
    let tt = match (title.is_empty(), ja) {
        (true, _) => String::new(),
        (false, true) => format!("（{}）", escape(title)),
        (false, false) => format!(" ({}).", escape(title)),
    };
    if short {
        let tail = here
            .and_then(|i| i.label.as_deref())
            .map(|l| format!("\\dotfill p.~\\pageref{{{l}}}"))
            .unwrap_or_default();
        return raw(&format!("\\par\\noindent\\textbf{{{head}}}\\quad {tt}{tail}\\par"));
    }
    format!(
        "{}\n\n{}\n\n{}",
        raw(&format!("\\par\\medskip\\noindent\\textbf{{{head}}}{tt}\\quad")),
        body.trim_matches('\n'),
        raw("\\par\\medskip")
    )
}

fn caption_head(kind: &str, number: &str, lang: &str) -> String {
    match (kind, lang == "ja") {
        ("fig", true) => format!("図{number}　"),
        ("fig", false) => format!("Figure {number}. "),
        (_, true) => format!("表{number}　"),
        (_, false) => format!("Table {number}. "),
    }
}

/// `build._number_in_text`: the numbers of headings and captions as text, for Word.
pub(crate) fn number_in_text(line: &str, it: &Item, slides: bool, lang: &str) -> String {
    let ja = lang == "ja";
    match it.kind.as_str() {
        "sec" if !slides => {
            let Some(m) = crossref::HEADING.captures(line) else { return line.to_string() };
            let n = &it.number;
            let head = match (it.level, it.appendix, ja) {
                (1, true, true) => format!("付録{n}．"),
                (1, true, false) => format!("Appendix {n}. "),
                (1, false, _) => format!("{n}. "),
                (_, _, true) => format!("{n}　"),
                (_, _, false) => format!("{n} "),
            };
            format!("{} {head}{}", &m["hash"], line[m.name("title").unwrap().start()..].trim_start())
        }
        "fig" => line.replacen("![", &format!("![{}", caption_head("fig", &it.number, lang)), 1),
        "tbl" => match TABLE_LEAD.find(line) {
            Some(m) => format!("{}{}{}", m.as_str(), caption_head("tbl", &it.number, lang), &line[m.end()..]),
            None => line.to_string(),
        },
        _ => line.to_string(),
    }
}

/// `latex.numbered_equations`: only the labelled displays get a number.
fn numbered_equations(tex: &str) -> String {
    LABELLED.replace_all(tex, "\\begin{equation}$1\\end{equation}").into_owned()
}

/// `postprocess` of the LaTeX and Beamer backends.
pub(crate) fn postprocess(backend: &str, tex: &str) -> String {
    if backend == "beamer" {
        return format!("{}\n", numbered_equations(&NEWLINES.replace_all(tex, "\n\n")).trim());
    }
    let tex = HYPERTARGET.replace_all(tex, "$1\n");
    let tex = numbered_equations(&tex);
    // a table without a caption takes no number
    let tex = LONGTABLE.replace_all(&tex, |c: &regex::Captures<'_>| {
        if c[0].contains("\\caption") { c[0].to_string() } else { format!("{}\n\\addtocounter{{table}}{{-1}}", &c[0]) }
    });
    format!("{}\n", NEWLINES.replace_all(&tex, "\n\n").trim())
}
