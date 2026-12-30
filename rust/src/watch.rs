//! `octavo watch`: the manuscripts, the analysis, figures and tables looked at once a second, and what
//! changed built again. Ported from `octavo/cli.py::cmd_watch`. A build Rust cannot do itself (Word,
//! LaTeX, what `build_docs` refuses) is run as `octavo build` in a process of its own.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime};

use serde_json::json;
use typst_kit::fonts::FontStore;

use crate::analysis;
use crate::build::command::{Args, build_docs};
use crate::argparse;
use crate::cli_json::{self, analysis_units, slot_map, tr, tr_pairs, tr_slots};
use crate::confedit;
use crate::config::{self, Config, Document};
use crate::handmade;
use crate::i18n;
use crate::preview::PreviewResult;
use crate::typeset;

// ---------------------------------------------------------------- Ctrl-C

/// Ctrl-C ends the command in good order, whatever it is doing (Python: KeyboardInterrupt). Any other
/// signal ends it as it ends any program.
mod interrupt {
    use super::*;

    static PRESSED: AtomicBool = AtomicBool::new(false);
    const SIGINT: i32 = 2;
    const SIG_IGN: usize = 1;

    // the C library's own; std links it on every platform
    unsafe extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }

    extern "C" fn pressed(_: i32) {
        PRESSED.store(true, Ordering::Relaxed);
    }

    pub fn watch(lang: &'static str) {
        let handler: extern "C" fn(i32) = pressed;
        // SAFETY: the handler only stores to an atomic
        unsafe {
            // started with the signal ignored (nohup, `&` in a script): it stays so
            if signal(SIGINT, handler as usize) == SIG_IGN {
                signal(SIGINT, SIG_IGN);
                return;
            }
        }
        thread::spawn(move || {
            while !PRESSED.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(50));
            }
            println!("\n{}", tr("stopped", lang));
            let _ = io::stdout().flush();
            std::process::exit(0);
        });
    }
}

// ---------------------------------------------------------------- what is watched

fn files_in(cfg: &Config, key: &str, ext: &str, all: bool) -> Vec<PathBuf> {
    let Some(dir) = cfg.values.get(key).and_then(|v| v.as_str()) else { return Vec::new() };
    let mut out: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    out.retain(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.ends_with(ext) && (all || !name.starts_with(['_', '.']))
    });
    out.sort();
    out
}

fn watched(cfg: &Config, docs: &[Document]) -> Result<Vec<PathBuf>, &'static str> {
    let mut out = Vec::new();
    for d in docs {
        out.push(d.src.clone());
        out.extend(d.appendix.clone());
    }
    out.extend(cfg.values.get("bib_file").and_then(|v| v.as_str()).map(PathBuf::from));
    let mut analysis: Vec<PathBuf> = Vec::new();
    for u in analysis_units(cfg)? {
        for p in std::iter::once(u.src).chain(u.deps) {
            if !analysis.contains(&p) {
                analysis.push(p);
            }
        }
    }
    out.extend(analysis);
    out.extend(files_in(cfg, "figure_src_dir", ".typ", true)); // with the parts figures share
    out.extend(files_in(cfg, "table_src_dir", ".csv", false));
    out.extend(cfg.source.clone());
    Ok(out)
}

fn stamps(files: &[PathBuf]) -> HashMap<&Path, SystemTime> {
    files.iter().filter_map(|p| Some((p.as_path(), fs::metadata(p).ok()?.modified().ok()?))).collect()
}

// ---------------------------------------------------------------- a build

struct Job<'a> {
    cfg: &'a Config,
    names: &'a [String],
    /// `--to` as backends; `None`: what each document says
    targets: Option<Vec<&'static str>>,
    args: Args,
    plan: Option<analysis::AnalysisPlan>,
    cwd: PathBuf,
    fonts: Arc<FontStore>,
    lang: &'static str,
}

/// `--to` (`backends.resolve_targets`). The names Rust has no backend for are kept: they are handed over.
pub(crate) fn targets(spec: &str) -> Result<Vec<&'static str>, String> {
    let mut out = Vec::new();
    match spec {
        "all" | "ALL" => out = config::backend_names(),
        "print" => out = vec!["typst", "docx"],
        _ => {
            for name in spec.replace(' ', "").split(',').filter(|n| !n.is_empty()) {
                let b = config::backend_of(name).ok_or("an output there is none of")?;
                if !out.contains(&b) {
                    out.push(b);
                }
            }
        }
    }
    if out.is_empty() { Err("no output named".into()) } else { Ok(out) }
}

/// `cli.print_results`: what was built, for a person; `hints`: and how to typeset what was not.
pub(crate) fn results_text(results: &[PreviewResult], hints: bool, lang: &str) -> String {
    let mut out = String::new();
    for r in results {
        let label = config::backend_attrs(&r.target).map_or("", |b| b.label.as_str());
        let _ = writeln!(out, "\n{}", handmade::rule(&format!("{} -> {}", r.doc, tr(label, lang))));
        for line in &r.report {
            let _ = writeln!(out, "  {line}");
        }
        if let Some(hint) = r.hint.as_ref().filter(|_| hints && r.ok) {
            let _ = writeln!(out, "  {} {hint}", tr("next:", lang));
        }
    }
    let count = |n: usize| slot_map(&[("n", json!(n))]);
    let made = results.iter().map(|r| r.outputs.len()).sum();
    let bad = results.iter().filter(|r| !r.ok).count();
    let failed = if bad > 0 { format!(" / {}", tr_slots("{n} failed", lang, &count(bad))) } else { String::new() };
    let _ = writeln!(out, "\n{}{failed}", tr_slots("made {n} {n|file|files}", lang, &count(made)));
    out
}

impl Job<'_> {
    /// `Err`: the command cannot go on, and why.
    fn build(&self) -> Result<(), String> {
        if let Some(plan) = &self.plan
            && analysis::run_and_say(self.cfg, plan, &self.cwd, false, self.lang).is_none()
        {
            return Ok(());
        }
        if !handmade::run_and_say(self.cfg, &self.fonts, false, self.lang) {
            return Ok(());
        }
        let docs = documents(self.cfg, self.names, self.lang)?;
        if docs.is_empty() {
            return Err(tr(
                "no documents to build. Add a manuscript with octavo new paper|slides|lecture <name>, or write it into documents in octavo.toml",
                self.lang,
            )
            .to_string());
        }
        match build_docs(self.cfg, &docs, self.targets.as_deref(), &self.args, self.fonts.clone()) {
            Ok(results) => {
                print!("{}", results_text(&results, false, self.lang));
                return Ok(());
            }
            Err(why) => eprintln!("{}", crate::refused::why("build", why)),
        }
        Ok(())
    }
}

fn documents(cfg: &Config, names: &[String], lang: &str) -> Result<Vec<Document>, String> {
    if names.is_empty() {
        return Ok(cfg.documents.clone());
    }
    names.iter().map(|n| confedit::document(cfg, n, lang)).collect()
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let lang = i18n::language();
    let a = argparse::given(args)?.filled()?;
    let cfg = cli_json::load_config(a.config(), None)?;
    let to = a.value("--to").map(targets).transpose()?;
    let stop = |why: String| {
        eprintln!("{why}");
        Ok(ExitCode::from(1))
    };
    let docs = match documents(&cfg, &a.positional, lang) {
        Ok(docs) => docs,
        Err(why) => return stop(why),
    };
    let on = |k: &str| cfg.values.get(k).is_some_and(crate::prepare::preprocess::py_truthy);
    let runs_analysis = !a.has("--no-analysis") && on("analysis") && on("analysis_auto");
    let job = Job {
        cfg: &cfg,
        names: &a.positional,
        targets: to,
        args: Args {
            appendix: a.has("--appendix"),
            compile: a.has("--compile"),
            offline: true,
            citations: !a.has("--no-citations"),
            ..Args::default()
        },
        plan: if runs_analysis { Some(analysis::validate_config(&cfg)?) } else { None },
        cwd: std::env::current_dir().map_err(|e| e.to_string())?,
        fonts: Arc::new(typeset::fonts()),
        lang,
    };
    let files = watched(&cfg, &docs)?;
    interrupt::watch(lang);
    let names: Vec<_> = files.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy()).collect();
    println!("{}\n  {}", tr_pairs("watching: {files}", lang, &[("files", &names.join(", "))]), tr("Ctrl-C to stop", lang));
    let _ = io::stdout().flush();
    let mut last = stamps(&files);
    loop {
        thread::sleep(Duration::from_secs(1));
        let now = stamps(&files);
        if now == last {
            continue;
        }
        last = now;
        println!("\n--- {} {}", tr("something changed, rebuilding", lang), chrono::Local::now().format("%H:%M:%S"));
        let _ = io::stdout().flush();
        if let Err(why) = job.build() {
            return stop(why);
        }
        let _ = io::stdout().flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn watched_includes_qmd_and_deps() {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "octavo-watch-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("analysis")).unwrap();
        fs::create_dir_all(dir.join("data")).unwrap();
        fs::write(dir.join("draft.md"), "# x\n").unwrap();
        fs::write(dir.join("analysis/one.qmd"), "---\n---\n").unwrap();
        fs::write(dir.join("analysis/two.qmd"), "---\n---\n").unwrap();
        fs::write(dir.join("data/x.csv"), "a,b\n").unwrap();
        fs::write(
            dir.join("octavo.toml"),
            "lang = \"ja\"\nanalysis = [\"analysis/*.qmd\"]\nanalysis_deps = [\"data/*.csv\"]\n",
        )
        .unwrap();

        let cfg = config::load(Some(&dir)).unwrap();
        let files = watched(&cfg, &cfg.documents).unwrap();
        let names: HashSet<String> = files
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        for expected in ["one.qmd", "two.qmd", "x.csv"] {
            assert!(names.contains(expected), "missing {expected} in {names:?}");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_targets_handles_lists_groups_and_unknowns() {
        assert_eq!(targets("latex,docx").unwrap(), vec!["latex", "docx"]);
        assert_eq!(targets("print").unwrap(), vec!["typst", "docx"]);
        assert_eq!(targets("all").unwrap().len(), config::backend_names().len());
        for bad in ["epub", "html", "revealjs"] {
            assert!(targets(bad).is_err(), "{bad} should fail");
        }
    }
}
