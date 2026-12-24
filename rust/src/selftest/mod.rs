//! `octavo selftest`: one small manuscript built for real in every output, and how its citations
//! read (ported from `octavo/selftest.py`; the manuscript is kept equal to it by a test).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::json;

use crate::argparse;
use crate::build::{self, mdconvert, tag, tr_text};
use crate::cli_json;
use crate::config::{self, Config, Document};
use crate::fontget;
use crate::i18n;
use crate::prepare::preprocess::py_split_ws;
use crate::preview::{BuildOpts, PreviewState, build_and_compile_one};
use crate::scaffold;
use crate::typeset;
use crate::watch;

pub(crate) const DRAFT: &str = include_str!("draft.md");
pub(crate) const BIB: &str = include_str!("literature.bib");
pub(crate) const VALUES: &str = include_str!("values.json");

static XML_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static BLANK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n").unwrap());

const REF_HEADS: [&str; 4] = ["参考文献", "References", "Bibliography", "文献"];

type Check = (&'static str, fn(&str) -> bool);

fn values_in(t: &str) -> bool {
    t.contains("1,523") && !t.contains("{{n_obs}}")
}

fn cited(t: &str) -> bool {
    !t.contains("@smith2003") && t.contains("Smith")
}

/// What to look for in each output (`selftest.CHECKS`).
fn checks(backend: &str) -> Vec<Check> {
    let values: Check = ("the analysis values are filled in", values_in);
    match backend {
        "latex" => vec![
            values,
            ("citations are resolved", cited),
            ("the bibliography is there", |t| t.contains("CSLReferences")),
            ("cross-references are \\ref", |t| {
                t.contains("第\\ref{sec-analysis}節") && t.contains("式\\eqref{eq-model}")
            }),
            ("the figure is in, with its label", |t| t.contains("\\label{fig-trend}")),
            ("the labelled equation is numbered", |t| t.contains("\\begin{equation}")),
        ],
        "typst" => vec![
            values,
            ("citations are resolved by CSL", |t| cited(t) && !t.contains("#cite(")),
            ("cross-references are #ref(<label>)", |t| {
                t.contains("#ref(<sec-analysis>)") && t.contains("#ref(<eq-model>)")
            }),
            ("the figure, table and equation carry their labels", |t| {
                ["<fig-trend>", "<tbl-desc>", "<eq-model>"].iter().all(|l| t.contains(l))
            }),
        ],
        "typst-slides" => vec![
            values,
            ("citations are resolved by CSL", |t| !t.contains("#cite(") && t.contains("Smith")),
            ("the layout template is included", |t| t.contains("#let octavo = (")),
            ("the speaker notes are dropped", |t| !t.contains("#octavo-note[")),
        ],
        "typst-notes" => vec![
            ("the layout template is included", |t| t.contains("#let octavo = (")),
            ("the slides are placed as pictures", |t| t.contains("#octavo-script(")),
            ("the speaker notes are kept", |t| t.contains("#octavo-note[")),
        ],
        "beamer" => vec![
            values,
            ("frames are created", |t| t.contains("\\begin{frame}")),
            ("citations are resolved", cited),
        ],
        "docx" => vec![
            values,
            ("citations are resolved", cited),
            ("the bibliography is there", |t| t.contains("Journal of Examples")),
            ("the Japanese text is there", |t| t.contains("山田")),
            ("numbers are written in (Word does not number)", |t| {
                t.contains("図1") && t.contains("表1") && t.contains("(1)")
            }),
        ],
        _ => Vec::new(),
    }
}

fn docx_text(path: &Path) -> String {
    let xml = fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|data| fontget::unzip(&data, &["word/document.xml"]))
        .and_then(|m| m.into_iter().next_back().ok_or_else(|| "word/document.xml".to_string()));
    match xml {
        Ok((_, bytes)) => XML_TAG.replace_all(&String::from_utf8_lossy(&bytes), "").into_owned(),
        Err(why) => tr_text("(cannot read it: {error})", &[("error", json!(why))]),
    }
}

/// The folder it works in, removed at the end unless it is to be kept.
struct Work {
    top: PathBuf,
    keep: bool,
}

impl Drop for Work {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.top);
        }
    }
}

fn project(csl: &str) -> Result<(Work, PathBuf), String> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let top = std::env::temp_dir().join(format!("octavo-selftest-{}-{stamp}", std::process::id()));
    let work = Work { top: top.clone(), keep: false };
    let proj = top.join("selftest");
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(proj.join("assets/figures"))?;
        fs::create_dir_all(proj.join("assets/values"))?;
        fs::write(proj.join("draft.md"), DRAFT)?;
        fs::write(proj.join("literature.bib"), BIB)?;
        fs::write(
            proj.join("octavo.toml"),
            format!("draft = \"draft.md\"\nbib_file = \"literature.bib\"\ncsl = \"{csl}\"\nlang = \"ja\"\n"),
        )?;
        fs::write(proj.join("assets/values/selftest.json"), VALUES)
    };
    write().map_err(|e| e.to_string())?;
    scaffold::placeholder_figure(&proj.join("assets/figures/trend.png"))?;
    scaffold::placeholder_figure(&proj.join("assets/figures/trend.pdf"))?;
    Ok((work, proj))
}

/// (the paragraphs that cite, the reference list)
type Read = (Vec<String>, Vec<String>);

struct Tester<'a> {
    cfg: &'a Config,
    doc: &'a Document,
    state: PreviewState,
    opts: BuildOpts,
    today: String,
}

impl Tester<'_> {
    fn build(&mut self, target: &str) -> Result<crate::preview::PreviewResult, String> {
        build_and_compile_one(
            &mut self.state,
            self.cfg,
            self.doc,
            target,
            false,
            false,
            false,
            self.opts,
            &self.today,
        )
        .map_err(|e| e.0.to_string())
    }

    /// Word's output read back as plain text.
    fn readable_citations(&mut self) -> Result<Result<Read, String>, String> {
        let r = self.build("docx")?;
        let Some(out) = r.outputs.first().filter(|_| r.ok) else {
            let last = r.report.len().saturating_sub(2);
            return Ok(Err(r.report[last..].join("; ")));
        };
        let args = ["-f", "docx", "-t", "plain", "--wrap=none", &out.to_string_lossy()].map(String::from);
        let plain = match mdconvert::pandoc_text("", &args, &self.cfg.root, true) {
            Ok(p) => p,
            Err(why) => return Ok(Err(why)),
        };
        let paras: Vec<String> =
            BLANK.split(&plain).map(|p| py_split_ws(p).join(" ")).filter(|p| !p.is_empty()).collect();
        let at = paras.iter().rposition(|p| REF_HEADS.contains(&p.as_str())).unwrap_or(paras.len());
        let cites = |p: &&String| ["Smith", "山田", "Example Organization"].iter().any(|k| p.contains(k));
        let text = paras[..at].iter().filter(cites).cloned().collect();
        Ok(Ok((text, paras.get(at + 1..).unwrap_or_default().to_vec())))
    }

    /// What it is all about: how the citations and the reference list read once typeset.
    fn show_citations(&mut self, csl: &str, out: &mut String) -> Result<(), String> {
        let head = tr_text("How the citations read (CSL {csl}, as typeset)", &[("csl", json!(csl))]);
        let _ = writeln!(out, "== {head}");
        match self.readable_citations()? {
            Err(why) => {
                let _ = writeln!(out, "   {}\n", tr_text("could not show them: {why}", &[("why", json!(why))]));
            }
            Ok((text, refs)) => {
                for (head, items) in [("In the text", text), ("Bibliography", refs)] {
                    let _ = writeln!(out, "   {}:", tr_text(head, &[]));
                    for p in items {
                        for (i, line) in argparse::wrap_hanging(&p, 96 - 5, 96 - 7).iter().enumerate() {
                            let _ = writeln!(out, "{}{line}", if i == 0 { "     " } else { "       " });
                        }
                    }
                }
                out.push('\n');
            }
        }
        Ok(())
    }
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = argparse::given(args)?;
    let lang = i18n::language();
    let targets = match a.value("--to").filter(|t| !t.is_empty()) {
        Some(spec) => watch::targets(spec)?,
        None => config::backend_names(),
    };
    let csl = a.value("--csl").unwrap_or("chicago-author-date");
    let (mut work, proj) = project(csl)?;
    let cfg = cli_json::load_config(Some(&proj.join("octavo.toml")), None)?;
    let doc = cfg.document("paper").map_err(|_| "the document")?;
    let opts = BuildOpts { anonymous: false, citations: true, offline: a.has("--offline") };
    let mut tester = Tester {
        cfg: &cfg,
        doc: &doc,
        state: PreviewState::new(Arc::new(typeset::fonts())),
        opts,
        today: chrono::Local::now().format("%Y-%m-%d").to_string(),
    };

    let pandoc = mdconvert::pandoc_version_str().unwrap_or_else(|_| "—".into());
    let mut out = format!("pandoc {pandoc} / CSL {csl}\n");
    let _ = writeln!(out, "{}\n", tr_text("working in: {path}", &[("path", json!(proj.to_string_lossy()))]));
    let mut wrong = 0;
    for name in targets {
        let backend = config::backend_attrs(name).ok_or("unknown backend")?;
        let _ = writeln!(out, "== {name}  ({})", cli_json::tr(&backend.label, lang));
        let (major, minor) = backend.min_pandoc;
        if backend.pandoc_to != "typst" && !mdconvert::pandoc_at_least(&[major, minor]) {
            let ver = json!(format!("{major}.{minor}"));
            let _ = writeln!(out, "   {}\n", tr_text("skipped: needs pandoc {ver} or newer", &[("ver", ver)]));
            continue;
        }
        let r = tester.build(name)?;
        let Some(made) = r.outputs.first().filter(|_| r.ok) else {
            wrong += 1;
            for line in r.report.iter().filter(|l| l.starts_with(&tag("stopped"))) {
                let _ = writeln!(out, "   {line}");
            }
            out.push('\n');
            continue;
        };
        let text = if name == "docx" {
            docx_text(made)
        } else {
            String::from_utf8_lossy(&fs::read(made).map_err(|e| e.to_string())?).into_owned()
        };
        for (label, check) in checks(name) {
            let ok = check(&text);
            wrong += usize::from(!ok);
            let _ = writeln!(out, "   [{}] {}", if ok { "ok" } else { "NG" }, cli_json::tr(label, lang));
        }
        let size = fs::metadata(made).map_or(0, |m| m.len()) as usize;
        let _ = writeln!(out, "   -> {}  ({} bytes)\n", made.display(), build::comma_usize(size));
    }
    tester.show_citations(csl, &mut out)?;
    if a.has("--keep") {
        work.keep = true;
        let _ = writeln!(out, "{}", tr_text("kept: {path}", &[("path", json!(proj.to_string_lossy()))]));
    }
    let end =
        if wrong == 0 { tr_text("nothing wrong", &[]) } else { tr_text("{n} to look at", &[("n", json!(wrong))]) };
    println!("{out}{end}");
    Ok(ExitCode::from(u8::from(wrong > 0)))
}
