//! The outputs pandoc writes: LaTeX, Beamer and Word (`octavo/backends/{latex,beamer,docx}.py`).
//! Octavo's work around pandoc is here — its arguments, the files beside the output, what is
//! checked afterwards, and typesetting with latexmk. The Typst outputs do not pass here.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::{
    BuildRefused, Ctx, HYPERTARGET_RE, check_assets, check_cjk, mdconvert, put_text, tag, templates, tr_tagged, tr_text,
};
use crate::prepare::md;
use crate::prepare::preprocess::{py_str, py_strip, py_truthy};
use crate::prepare::tex;

static INPUTTABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\inputtable\{([^}]+)\}").unwrap());
static GRAPHICS_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\includegraphics(?:\[[^\]]*\])?\{[^}]*?/?([\w.-]+)\}").unwrap());
static GRAPHICS_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\includegraphics(?:\[[^\]]*\])?\{([^}]+)\}").unwrap());
static FRAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)\\begin\{frame\}.*?\\end\{frame\}").unwrap());
static INPUT_APPENDIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\(?:input|include)\{appendix(?:\.tex)?\}").unwrap());

fn template(ctx: &Ctx<'_>, rel: &str) -> Result<PathBuf, BuildRefused> {
    templates::find_template(rel, Some(&ctx.cfg.root)).ok_or(BuildRefused("missing template"))
}

fn template_text(ctx: &Ctx<'_>, rel: &str) -> Result<String, BuildRefused> {
    templates::read_template(rel, Some(&ctx.cfg.root)).map_err(|_| BuildRefused("unreadable template"))
}

fn text(ctx: &Ctx<'_>, key: &str) -> Option<String> {
    ctx.cfg.values.get(key).filter(|v| py_truthy(v)).map(py_str)
}

fn list(ctx: &Ctx<'_>, key: &str) -> Vec<String> {
    match ctx.cfg.values.get(key) {
        Some(Value::Array(a)) => a.iter().map(py_str).collect(),
        // Python walks a string letter by letter: no setting anyone means
        _ => Vec::new(),
    }
}

fn opt(ctx: &Ctx<'_>, key: &str) -> Result<bool, BuildRefused> {
    ctx.profile_opt(key).map_err(|_| BuildRefused("profile option"))
}

/// The code of a TeX line, without its comment (`latex.split_comment`).
pub(crate) fn code_of(line: &str) -> &str {
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if c == '%' && !escaped {
            return &line[..i];
        }
        escaped = c == '\\';
    }
    line
}

/// `LatexBackend.includes_appendix`.
pub(super) fn includes_appendix(layout: &str) -> bool {
    let code: Vec<&str> = layout.split('\n').map(code_of).collect();
    INPUT_APPENDIX.is_match(&code.join("\n"))
}

/// `Backend.input_extras`.
pub(super) fn input_extras(backend: &str) -> &'static [&'static str] {
    match backend {
        "latex" => &["raw_tex"],
        "beamer" => &["raw_tex", "fenced_divs"],
        _ => &["fenced_divs"],
    }
}

/// `latex.theorem_defs` and, before it, the counters numbered blocks have (`appendix_counters`).
fn theorem_defs(ctx: &Ctx<'_>) -> Result<(Vec<String>, Vec<String>), BuildRefused> {
    let envs = ctx.envs().map_err(|_| BuildRefused("invalid theorem_envs"))?;
    let within = if ctx.numbering_mode() == "section" { "[section]" } else { "" };
    let mut leaders: Vec<(String, String)> = Vec::new();
    let mut out: Vec<String> =
        ["\\usepackage{amsthm}", "\\theoremstyle{definition}", "\\makeatletter"].map(String::from).to_vec();
    for (_, env) in &envs {
        let (name, word) = (&env.name, &env.word);
        let def = match env.counter.as_ref() {
            None => format!("\\newtheorem*{{{name}}}{{{word}}}"),
            Some(c) => match leaders.iter().find(|(k, _)| k == c) {
                Some((_, leader)) => format!("\\newtheorem{{{name}}}[{leader}]{{{word}}}"),
                None => {
                    leaders.push((c.clone(), name.clone()));
                    format!("\\newtheorem{{{name}}}{{{word}}}{within}")
                }
            },
        };
        out.push(format!("\\@ifundefined{{{name}}}{{{def}}}{{}}"));
    }
    out.push("\\makeatother".into());
    let counters = leaders.into_iter().filter(|(k, _)| !k.is_empty()).map(|(_, n)| n).collect();
    Ok((out, counters))
}

/// `latex.crossref_tex`: how figures, tables, equations and blocks are numbered.
fn crossref_tex(ctx: &Ctx<'_>) -> Result<String, BuildRefused> {
    let (theorems, theorem_counters) = theorem_defs(ctx)?;
    let mut lines: Vec<String> = vec![
        "% octavo build が毎回書き換える。手で直さない（振り方は crossref_numbering）。".into(),
        "\\usepackage{amsmath}".into(),
    ];
    if ctx.numbering_mode() == "section" {
        lines.extend(
            [
                "\\counterwithin{figure}{section}",
                "\\counterwithin{table}{section}",
                "\\numberwithin{equation}{section}",
            ]
            .map(String::from),
        );
    } else {
        lines.extend(["\\makeatletter", "\\g@addto@macro\\appendix{%"].map(String::from));
        let counters = ["figure", "table", "equation"].map(String::from).into_iter().chain(theorem_counters);
        lines.extend(
            counters.map(|c| format!("  \\setcounter{{{c}}}{{0}}\\renewcommand{{\\the{c}}}{{A\\arabic{{{c}}}}}%")),
        );
        lines.extend(["}", "\\makeatother"].map(String::from));
    }
    lines.extend(theorems);
    if ctx.standalone() {
        let first = ctx.first_section();
        if first != 1 {
            lines.push(format!("\\AtBeginDocument{{\\setcounter{{section}}{{{}}}}}", first - 1));
        }
        let brk = text(ctx, "pagebreak").unwrap_or_default();
        if brk == "section" || (brk == "session" && !ctx.has_sessions) {
            lines.push("\\let\\octavosection\\section".into());
            lines.push("\\renewcommand{\\section}{\\clearpage\\octavosection}".into());
        }
    }
    Ok(lines.join("\n") + "\n")
}

fn figure_note_tex(ctx: &Ctx<'_>) -> Result<String, BuildRefused> {
    Ok(format!("\n{}", template_text(ctx, "latex/figure-note.tex")?))
}

fn no_babel_for_japanese(ctx: &Ctx<'_>) -> Vec<String> {
    if ctx.lang() == "ja" { vec!["-V".into(), "lang=".into()] } else { Vec::new() }
}

/// `Backend.pandoc_args`. LaTeX's own headers are written on the way.
pub(super) fn pandoc_args(ctx: &mut Ctx<'_>) -> Result<Vec<String>, BuildRefused> {
    match ctx.backend.name.as_str() {
        "latex" => latex_args(ctx),
        "beamer" => beamer_args(ctx),
        "docx" => docx_args(ctx),
        _ => Err(BuildRefused("not a pandoc output")),
    }
}

/// The last filter of a Word file (`citations/clean-meta.lua`).
pub(super) fn clean_meta(ctx: &Ctx<'_>) -> Result<String, BuildRefused> {
    Ok(template(ctx, "citations/clean-meta.lua")?.to_string_lossy().into_owned())
}

fn var(args: &mut Vec<String>, name: &str, value: &str) {
    args.extend(["-V".to_string(), format!("{name}={value}")]);
}

fn latex_args(ctx: &Ctx<'_>) -> Result<Vec<String>, BuildRefused> {
    let mut args: Vec<String> =
        ["-t", "latex", "--wrap=preserve", "--top-level-division=section"].map(String::from).to_vec();
    if ctx.standalone() {
        args.push("--standalone".into());
        args.push(format!("--pdf-engine={}", engine(ctx)));
        var(&mut args, "documentclass", &ctx.cfg.values.get("latex_documentclass").map(py_str).unwrap_or_default());
        if let Some(size) = text(ctx, "latex_fontsize") {
            var(&mut args, "fontsize", &size);
        }
        for o in list(ctx, "latex_classoptions") {
            var(&mut args, "classoption", &o);
        }
        let header = |p: &Path| ["--include-in-header".to_string(), p.to_string_lossy().into_owned()];
        args.extend(header(&template(ctx, "handout/handout-header.tex")?));
        let own = ctx.out_dir.join(format!("{}-crossref.tex", ctx.doc_name));
        fs::write(&own, crossref_tex(ctx)? + &figure_note_tex(ctx)?).map_err(|_| BuildRefused("cannot write"))?;
        args.extend(header(&own));
        args.extend(no_babel_for_japanese(ctx));
        if opt(ctx, "toc")? {
            args.push("--toc".into());
            args.push(format!("--toc-depth={}", text(ctx, "toc_depth").unwrap_or_default()));
        }
    }
    if opt(ctx, "number_sections")? {
        args.push("--number-sections".into());
    }
    args.push("--lua-filter".into());
    args.push(template(ctx, "latex/figure-note.lua")?.to_string_lossy().into_owned());
    Ok(args)
}

fn beamer_args(ctx: &Ctx<'_>) -> Result<Vec<String>, BuildRefused> {
    let int = |k: &str| ctx.cfg.values.get(k).and_then(Value::as_i64);
    // slide_level counts the manuscript's `#`; pandoc wants the level after the shift
    let level = match int("slide_level").filter(|n| *n != 0) {
        Some(n) => (n + ctx.shift_headings).max(1),
        None => int("beamer_slide_level").ok_or(BuildRefused("beamer_slide_level"))?,
    };
    let mut args: Vec<String> = ["-t", "beamer", "--wrap=preserve", "--standalone"].map(String::from).to_vec();
    args.push(format!("--pdf-engine={}", engine(ctx)));
    args.push(format!("--slide-level={level}"));
    for (key, name) in [
        ("beamer_theme", "theme"),
        ("beamer_colortheme", "colortheme"),
        ("beamer_fonttheme", "fonttheme"),
        ("beamer_aspectratio", "aspectratio"),
    ] {
        if let Some(v) = text(ctx, key) {
            var(&mut args, name, &v);
        }
    }
    for o in list(ctx, "beamer_classoptions") {
        var(&mut args, "classoption", &o);
    }
    if text(ctx, "beamer_notes").is_some() {
        var(&mut args, "classoption", "notes=show");
    }
    args.push("--include-in-header".into());
    args.push(template(ctx, beamer_header(ctx))?.to_string_lossy().into_owned());
    if text(ctx, "beamer_toc").is_some() {
        args.extend(["--toc", "--toc-depth=1"].map(String::from));
    }
    args.extend(no_babel_for_japanese(ctx));
    Ok(args)
}

fn beamer_header(ctx: &Ctx<'_>) -> &'static str {
    if ctx.lang() == "ja" { "slides/beamer-header-ja.tex" } else { "slides/beamer-header-en.tex" }
}

fn docx_args(ctx: &mut Ctx<'_>) -> Result<Vec<String>, BuildRefused> {
    let mut args: Vec<String> =
        ["-t", "docx", "--wrap=preserve", "--standalone", "--top-level-division=section"].map(String::from).to_vec();
    let look = text(ctx, "docx_reference")
        .or_else(|| Some(template(ctx, "word/reference.docx").ok()?.to_string_lossy().into_owned()));
    if let Some(path) = look {
        let p = Path::new(&path);
        if p.exists() {
            let file = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            args.extend(["--reference-doc".to_string(), path.clone()]);
            ctx.say(tr_tagged("Word", "using the styles from {file}", &[("file", json!(file))]));
        } else {
            ctx.say(tr_tagged(
                "Word",
                "no reference document at {path} — using pandoc's default look",
                &[("path", json!(path))],
            ));
        }
    }
    if opt(ctx, "toc")? {
        args.push("--toc".into());
        args.push(format!("--toc-depth={}", text(ctx, "toc_depth").unwrap_or_default()));
    }
    if opt(ctx, "number_sections")? {
        args.push("--number-sections".into());
    }
    if text(ctx, "docx_track_changes_ready").is_some() {
        args.push("-M".into());
        args.push(format!("lang={}", if ctx.lang() == "ja" { "ja-JP" } else { "en-US" }));
    }
    Ok(args)
}

fn engine(ctx: &Ctx<'_>) -> String {
    ctx.cfg.values.get("latex_engine").map(py_str).unwrap_or_default()
}

/// What follows from pandoc's text to the text of the file.
pub(super) fn finish(ctx: &Ctx<'_>, text: &str) -> String {
    let macros: Vec<&str> = ctx.math_macros.iter().map(String::as_str).collect();
    tex::postprocess(&ctx.backend.name, &md::drop_output_macros(text, &macros))
}

/// The abstract, which main.tex reads (`\input{abstract}`): `args` are the body's own.
pub(super) fn abstract_text(ctx: &Ctx<'_>, markdown: &str, args: &[String]) -> String {
    let args: Vec<String> = args
        .iter()
        .filter(|a| {
            !matches!(a.as_str(), "--standalone" | "--toc" | "--number-sections" | "-s") && !a.starts_with("--toc-depth")
        })
        .cloned()
        .collect();
    let out = match mdconvert::pandoc_text(markdown, &args, &ctx.out_dir, true) {
        Ok(s) => {
            let macros: Vec<&str> = ctx.math_macros.iter().map(String::as_str).collect();
            md::drop_output_macros(&s, &macros)
        }
        Err(_) => markdown.to_string(),
    };
    format!("{}\n", py_strip(&HYPERTARGET_RE.replace_all(&out, "$1\n")))
}

/// The files main.tex reads besides the body: `flags.tex`, `crossref.tex`.
pub(super) fn write_parts(ctx: &Ctx<'_>) -> Result<Result<Vec<PathBuf>, std::io::Error>, BuildRefused> {
    if ctx.standalone() || ctx.backend.name != "latex" {
        return Ok(Ok(Vec::new()));
    }
    let flags = format!(
        "% octavo build が毎回書き換える。手で直さない。\n\\newif\\ifanonymous\n\\anonymous{}\n",
        if ctx.anonymous { "true" } else { "false" }
    );
    let cross = crossref_tex(ctx)? + &template_text(ctx, "paper/pandoc-body.tex")? + &figure_note_tex(ctx)?;
    let mut out = Vec::new();
    for (name, body) in [("flags.tex", flags), ("crossref.tex", cross)] {
        let p = ctx.out_dir.join(name);
        if let Err(e) = put_text(&p, &body) {
            return Ok(Err(e));
        }
        out.push(p);
    }
    Ok(Ok(out))
}

/// `Backend.check` of LaTeX and Beamer (Word's file is not looked into).
pub(super) fn check(text: &str, ctx: &mut Ctx<'_>) -> Result<(), BuildRefused> {
    let beamer = ctx.backend.name == "beamer";
    let all = |re: &Regex| re.captures_iter(text).map(|c| c[1].to_string()).collect::<Vec<_>>();
    let tables = if beamer {
        Vec::new()
    } else {
        all(&INPUTTABLE)
            .iter()
            .map(|t| Path::new(t).file_name().unwrap_or_default().to_string_lossy().into_owned())
            .collect()
    };
    check_assets(ctx, tables, all(&GRAPHICS_NAME), all(&GRAPHICS_PATH));
    if beamer {
        let header = beamer_header(ctx);
        let hint = tr_text("keep luatexja-preset in the Beamer header (templates/slides/beamer-header-ja.tex)", &[]);
        check_cjk(text, ctx, ".tex", &hint, &[header], None)?;
        let frames = text.matches("\\begin{frame}").count();
        ctx.say(tr_tagged("slides", "{n} {n|frame|frames}", &[("n", json!(frames))]));
        let limit = ctx.cfg.values.get("beamer_warn_lines").and_then(Value::as_f64).unwrap_or(f64::MAX);
        let long = FRAME.find_iter(text).filter(|f| f.as_str().matches('\n').count() as f64 > limit).count();
        if long > 0 {
            let shown = ctx.cfg.values.get("beamer_warn_lines").cloned().unwrap_or(Value::Null);
            ctx.say(tr_tagged(
                "slides",
                "{n} {n|frame looks|frames look} likely to overflow (over {limit} lines) — split {n|it|them}, or use a smaller font",
                &[("n", json!(long)), ("limit", shown)],
            ));
        }
        return Ok(());
    }
    let header: &[&str] = if ctx.standalone() { &["handout/handout-header.tex"] } else { &[] };
    check_cjk(text, ctx, ".tex", &tr_text("keep luatexja / ltjsarticle in main.tex", &[]), header, None)?;
    if text.contains("\\begin{CSLReferences}")
        && !ctx.standalone()
        && fs::read_to_string(ctx.out_dir.join("main.tex")).is_ok_and(|main| !main.contains("CSLReferences"))
    {
        ctx.say(tr_tagged(
            "bib",
            "main.tex does not define the CSLReferences environment the bibliography uses — octavo template copy paper/csl-preamble.tex has the definition",
            &[],
        ));
    }
    Ok(())
}

/// What typesetting needs to know of a LaTeX or Beamer output.
#[derive(Debug, Clone)]
pub(crate) struct Latex {
    engine: String,
    out_dir: PathBuf,
    out_path: PathBuf,
    standalone: bool,
}

/// How a build through pandoc goes on: `None` for Word, which has nothing to typeset.
pub(super) fn latex(ctx: &Ctx<'_>, out_path: &Path) -> Option<Latex> {
    (ctx.backend.name != "docx").then(|| Latex {
        engine: engine(ctx),
        out_dir: ctx.out_dir.clone(),
        out_path: out_path.to_path_buf(),
        standalone: ctx.standalone(),
    })
}

impl Latex {
    /// `next_step`: the command that typesets it.
    pub(crate) fn next_step(&self) -> String {
        let name = self.out_path.file_name().unwrap_or_default().to_string_lossy();
        let head = format!("cd {} && latexmk -{}", self.out_dir.display(), self.engine);
        if self.standalone {
            format!("{head} {name}")
        } else {
            let where_ = tr_text("({name} lives beside the manuscript)", &[("name", json!("main.tex"))]);
            format!("{head} main.tex   {where_}")
        }
    }

    /// `build._typeset`: false when latexmk failed.
    pub(crate) fn compile(&self, report: &mut Vec<String>) -> (bool, Option<PathBuf>) {
        if !self.standalone {
            // where a journal's main.tex goes (bibtex or not, …) is the author's to know
            report.push(tr_tagged(
                "typeset",
                "this is the main.* arrangement, so --compile does not typeset it ({next})",
                &[("next", json!(self.next_step()))],
            ));
            return (true, None);
        }
        let Some(exe) = crate::analysis::which("latexmk") else {
            report.push(tr_tagged("typeset", "no {cmd}, so it was skipped", &[("cmd", json!("latexmk"))]));
            return (true, None);
        };
        let name = self.out_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let args = [format!("-{}", self.engine), "-interaction=nonstopmode".into(), "-halt-on-error".into(), name];
        report.push(format!("{} latexmk {}", tag("typeset"), args.join(" ")));
        let failed = |why: &str| {
            format!("{} {}\n{}", tag("typeset"), tr_text("failed:", &[]), crate::preview::compile_failure(why, 25))
        };
        match Command::new(exe).args(&args).current_dir(&self.out_dir).output() {
            Err(e) => {
                report.push(failed(&e.to_string()));
                (false, None)
            }
            Ok(o) if !o.status.success() => {
                let said = [o.stdout, o.stderr].concat();
                let said = String::from_utf8_lossy(&said).replace("\r\n", "\n").replace('\r', "\n");
                report.push(failed(&said));
                (false, None)
            }
            Ok(_) => {
                let pdf = Some(self.out_path.with_extension("pdf")).filter(|p| p.exists());
                let shown = pdf.as_ref().unwrap_or(&self.out_dir).display().to_string();
                report.push(tr_tagged("typeset", "made {path}", &[("path", json!(shown))]));
                (true, pdf)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latex_main_layout_is_not_compiled() {
        let tex = Latex {
            out_dir: PathBuf::from("build/tex/paper"),
            out_path: PathBuf::from("build/tex/paper/body.tex"),
            standalone: false,
            engine: "lualatex".to_string(),
        };
        let mut report = Vec::new();
        let (ok, pdf) = tex.compile(&mut report);
        assert!(ok);
        assert!(pdf.is_none());
        assert!(report.iter().any(|l| l.contains("main.tex")));
    }
}
