//! `octavo build` in Rust, for a person and with `--json` (ported from `octavo/cli.py::cmd_build`,
//! `octavo/build.py::run`, and `octavo/fontfetch.py::ensure`).
//!
//! Answers Typst builds (`typst`, `typst-slides`, `typst-slides-handout`, `typst-notes`,
//! `typst-poster`) wholly in-process without starting Python, running any stale `.qmd` analysis
//! units, `figures/*.typ`, and `tables/*.csv` first. What it cannot answer identically (non-Typst
//! targets including `all`/`print`, refused settings, or any `Refused` / `BuildRefused` during the
//! build) returns `Err` so `main.rs` hands the command to the Python CLI.

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use serde_json::{Value, json};
use typst_kit::fonts::FontStore;

use crate::argparse;
use crate::analysis;
use crate::cli_json;
use crate::cmdkit;
use crate::config;
use crate::extract;
use crate::fontget;
use crate::handmade;
use crate::i18n;
use crate::prepare::preprocess::{py_str, py_truthy};
use crate::preview::{self, BuildOpts, PreviewResult, PreviewState};
use crate::typeset;
use crate::watch;

/// Reason `build/command.rs` handed a build to Python.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handoff {
    pub reason: &'static str,
    /// Analysis already ran and Python will find it up to date; omit `--force-analysis` on
    /// hand-off so Python does not run quarto a second time.
    pub analysis_done: bool,
}

impl Handoff {
    fn before(reason: &'static str) -> Self {
        Self {
            reason,
            analysis_done: false,
        }
    }
}

/// Values of `OCTAVO_FONTS_FETCH` that disable automatic font fetching (`fontfetch.OFF`).
const FONTS_FETCH_OFF: &[&str] = &["off", "0", "no", "false"];

/// Parsed arguments for `octavo build`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    pub config: Option<PathBuf>,
    pub documents: Vec<String>,
    pub to: Option<String>,
    pub appendix: bool,
    pub compile: bool,
    pub offline: bool,
    pub citations: bool,
    pub no_analysis: bool,
    pub force_analysis: bool,
    pub anonymous: bool,
    /// Lecture notes cut into one PDF per session as well.
    pub sessions: bool,
    pub json: bool,
}

/// Parse `octavo build` arguments (after the `build` subcommand word); `None` when they are wrong.
pub fn parse_args(args: &[String]) -> Option<Args> {
    let a = argparse::of("build", args)?.filled().ok()?;
    Some(Args {
        config: a.config().map(Path::to_path_buf),
        to: a.value("--to").map(str::to_string),
        appendix: a.has("--appendix"),
        compile: a.has("--compile"),
        offline: a.has("--offline"),
        citations: !a.has("--no-citations"),
        no_analysis: a.has("--no-analysis"),
        force_analysis: a.has("--force-analysis"),
        anonymous: a.has("--anonymous"),
        sessions: a.has("--sessions"),
        json: a.has("--json"),
        documents: a.positional,
    })
}

/// Port of `octavo/backends/__init__.py::resolve_targets`, refusing any target outside
/// `DECK_BACKENDS` (including `all`, `ALL`, `print`, Word, LaTeX, Beamer).
fn resolve_targets(spec: &str) -> Result<Vec<&'static str>, &'static str> {
    if spec == "all" || spec == "ALL" {
        return Err("target 'all' includes non-Typst backends");
    }
    if spec == "print" {
        return Err("target 'print' includes non-Typst backends");
    }
    let mut out = Vec::new();
    let compact = spec.replace(' ', "");
    for name in compact.split(',') {
        if name.is_empty() {
            continue;
        }
        let backend = config::backend_of(name).ok_or("unknown target")?;
        if !super::DECK_BACKENDS.contains(&backend) {
            return Err("non-Typst target");
        }
        if !out.contains(&backend) {
            out.push(backend);
        }
    }
    if out.is_empty() {
        return Err("empty target spec");
    }
    Ok(out)
}

/// Port of `octavo/fontfetch.py::ensure`: fetch any missing layout fonts before typesetting,
/// returning a `FontStore` that sees the fetched fonts.
fn ensure_fonts(offline: bool, quiet: bool) -> Arc<FontStore> {
    let disabled = offline
        || std::env::var("OCTAVO_FONTS_FETCH")
            .ok()
            .is_some_and(|v| FONTS_FETCH_OFF.contains(&v.trim().to_lowercase().as_str()));
    let mut fonts = typeset::fonts();
    if !disabled {
        let seen: HashSet<String> = fonts
            .book()
            .families()
            .map(|(f, _)| f.to_lowercase())
            .collect();
        let missing = fontget::missing(&seen);
        if !missing.is_empty() {
            let names = missing.join(", ");
            if !quiet {
                eprintln!(
                    "{}",
                    i18n::t(
                        "fetching the fonts the layouts use ({names}); only this once",
                        &[("names", &names)],
                    )
                );
            }
            let (got, error) = fontget::get(&missing);
            let still: Vec<&str> = missing
                .iter()
                .copied()
                .filter(|f| !got.iter().any(|g| g == f))
                .collect();
            if !got.is_empty() {
                fonts = typeset::fonts();
            }
            if error.is_some() || !still.is_empty() {
                let no_answer = i18n::t("no answer", &[]);
                let why = error.as_deref().unwrap_or(&no_answer);
                eprintln!(
                    "{}",
                    i18n::t(
                        "the fonts {names} could not be fetched ({why}); a fallback font is used, so the pages may break differently",
                        &[("names", &names), ("why", why)],
                    )
                );
            }
        }
    }
    Arc::new(fonts)
}

/// Hand a build refused at this point to Python. An analysis that has just run is not run again.
fn refuse_after_analysis(ran_analysis: usize, reason: &'static str) -> Handoff {
    Handoff {
        reason,
        analysis_done: ran_analysis > 0,
    }
}

/// A name in `--to` that is no output: what the Python CLI says (`backends.get`).
fn unknown_target(spec: &str, lang: &str) -> Option<String> {
    if matches!(spec, "all" | "ALL" | "print") {
        return None;
    }
    let compact = spec.replace(' ', "");
    let name = compact.split(',').find(|n| !n.is_empty() && config::backend_of(n).is_none())?;
    Some(format!(
        "{}\n  {}",
        cli_json::tr_pairs("unknown output format: {name}", lang, &[("name", name)]),
        cli_json::tr_pairs("available: {names}", lang, &[("names", &config::output_names().join(", "))]),
    ))
}

/// `Config.describe()`.
fn describe(cfg: &config::Config, lang: &str) -> String {
    let docs: Vec<String> = cfg.documents.iter().map(|d| format!("{}({})", d.name, d.profile)).collect();
    let text = |k: &str| cfg.values.get(k).map_or_else(|| "None".into(), py_str);
    let bib = text("bib_file");
    let bib = Path::new(&bib).file_name().unwrap_or_default().to_string_lossy();
    let (documents, bibliography) = (cli_json::tr("documents", lang), cli_json::tr("bib", lang));
    format!("{documents} [{}] / {bibliography} {bib} / CSL {} / lang {}\n", docs.join(", "), text("csl"), text("lang"))
}

/// `cli.build_sessions`: each lecture's handout cut into one PDF per session. What there is to say
/// goes in `out`; false: one could not be cut.
fn sessions(
    cfg: &config::Config,
    docs: &[config::Document],
    args: &Args,
    fonts: &Arc<FontStore>,
    out: &mut String,
    lang: &'static str,
) -> Result<bool, String> {
    let mut ok = true;
    for doc in docs.iter().filter(|d| d.profile == "handout" && d.src.is_file()) {
        let text = cli_json::read_text_universal(&doc.src)?;
        if !crate::prepare::md::has_session_markers(&text) {
            continue;
        }
        match extract::cut_all(cfg, doc, fonts, args.offline, lang)? {
            Ok(report) if !args.json => {
                let title = format!("{} -> {}", doc.name, cli_json::tr("handouts per session", lang));
                let lines = std::iter::once(handmade::rule(&title)).chain(report.iter().map(|l| format!("  {l}")));
                out.extend(lines.map(|l| l + "\n"));
            }
            Ok(_) => {}
            Err(why) => {
                ok = false;
                if !args.json {
                    eprintln!("{why}");
                }
            }
        }
    }
    Ok(ok)
}

/// Execute `octavo build`.
///
/// Returns `Ok((stdout, exit_code))` when handled natively, or `Err(handoff)` to hand off to the
/// Python CLI (having printed nothing to stdout but, for a person, how the analysis went).
pub fn run(args: &Args) -> Result<(String, ExitCode), Handoff> {
    let cfg = config::load(args.config.as_deref()).map_err(|_| Handoff::before("config::load refused"))?;

    // Check every reason to refuse that can be known beforehand before running any analysis.
    let lang = i18n::language();
    let stop = |why: &str| {
        eprintln!("{why}");
        Ok((String::new(), ExitCode::from(1)))
    };
    let docs = if args.documents.is_empty() {
        cfg.documents.clone()
    } else {
        match args.documents.iter().map(|name| cmdkit::document(&cfg, name, lang)).collect::<Result<Vec<_>, _>>() {
            Ok(docs) => docs,
            Err(why) => return stop(&why),
        }
    };
    if args.sessions && docs.iter().any(|d| d.part.is_some()) {
        return Err(Handoff::before("one session of a lecture"));
    }

    if let Some(why) = args.to.as_deref().and_then(|spec| unknown_target(spec, lang)) {
        return stop(&why);
    }
    let explicit_targets = match args.to.as_deref() {
        Some(spec) => Some(resolve_targets(spec).map_err(Handoff::before)?),
        None => None,
    };
    if explicit_targets.is_none() {
        for doc in &docs {
            for t in &doc.targets {
                let backend = config::backend_of(t).ok_or(Handoff::before("unknown document target"))?;
                if !super::DECK_BACKENDS.contains(&backend) {
                    return Err(Handoff::before("non-Typst document target"));
                }
            }
        }
    }

    for doc in &docs {
        cfg.for_document(doc)
            .map_err(|_| Handoff::before("for_document refused"))?;
        if doc.sessions && doc.part.is_none() {
            cfg.parts(doc)
                .map_err(|_| Handoff::before("config::parts failed"))?;
        }
    }

    let analysis_enabled = !args.no_analysis
        && cfg.values.get("analysis").is_some_and(py_truthy)
        && (cfg.values.get("analysis_auto").is_some_and(py_truthy) || args.force_analysis);
    let analysis_setup = if analysis_enabled {
        let cwd = env::current_dir()
            .map_err(|_| Handoff::before("cannot read current working directory"))?;
        let plan = analysis::validate_config(&cfg).map_err(Handoff::before)?;
        Some((cwd, plan))
    } else {
        None
    };

    // Run stale (or forced) analysis units before reading values or building manuscripts.
    let ran_analysis = if let Some((cwd, plan)) = analysis_setup {
        let ran = if args.json {
            analysis::run_for_build(&cfg, &plan, &cwd, args.force_analysis, lang).map_err(|why| eprint!("{why}")).ok()
        } else {
            analysis::run_and_say(&cfg, &plan, &cwd, args.force_analysis, lang)
        };
        match ran {
            Some(ran) => ran,
            None => return Ok((String::new(), ExitCode::from(1))),
        }
    } else {
        0
    };

    // Fetch layout fonts before drawing figures/*.typ (they use them too).
    let fonts = ensure_fonts(args.offline, args.json);
    if !handmade::run_and_say(&cfg, &fonts, args.json, lang) {
        return Ok((String::new(), ExitCode::from(1)));
    }
    if docs.is_empty() {
        let units = cli_json::analysis_units(&cfg).map_err(|why| refuse_after_analysis(ran_analysis, why))?;
        if units.is_empty() {
            if args.to.is_none() && !args.json {
                print!("{}", describe(&cfg, lang));
            }
            return stop(cli_json::tr(
                "no documents to build. Add a manuscript with octavo new paper|slides|lecture <name>, or write it into documents in octavo.toml",
                lang,
            ));
        }
        // a project of .qmd files alone: the analysis was all there is to do
        let out = if args.json {
            cli_json::py_json_dumps(&json!({"ok": true, "results": []}))
        } else {
            cli_json::tr("no manuscripts to typeset — each .qmd's output is beside it", lang).to_string()
        };
        return Ok((out + "\n", ExitCode::SUCCESS));
    }

    let results = build_docs(&cfg, &docs, explicit_targets.as_deref(), args, fonts.clone(), ran_analysis)?;
    let all_ok = results.iter().all(|r| r.ok);
    let mut out = if args.json {
        let serialized: Vec<Value> = results.iter().map(PreviewResult::to_json).collect();
        cli_json::py_json_dumps(&json!({"ok": all_ok, "results": serialized})) + "\n"
    } else {
        let about = if args.to.is_none() && args.documents.is_empty() { describe(&cfg, lang) } else { String::new() };
        about + &watch::results_text(&results, true, lang)
    };
    let cut = if args.sessions && all_ok {
        sessions(&cfg, &docs, args, &fonts, &mut out, lang).map_err(|why| {
            if std::env::var_os("OCTAVO_RUST_WHY").is_some() {
                eprintln!("octavo (rust): {why}");
            }
            refuse_after_analysis(ran_analysis, "the handouts per session")
        })?
    } else {
        true
    };
    let code = if all_ok && cut {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    };
    Ok((out, code))
}

/// Convert and (`args.compile`) typeset the documents, as `octavo/build.py::run` does.
pub(crate) fn build_docs(
    cfg: &config::Config,
    docs: &[config::Document],
    explicit_targets: Option<&[&'static str]>,
    args: &Args,
    fonts: Arc<FontStore>,
    ran_analysis: usize,
) -> Result<Vec<PreviewResult>, Handoff> {
    let mut state = PreviewState::new(fonts);
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let opts = BuildOpts {
        anonymous: args.anonymous,
        citations: args.citations,
        offline: args.offline,
    };

    let mut results: Vec<PreviewResult> = Vec::new();
    for doc in docs {
        let tgts: Vec<&'static str> = match explicit_targets {
            Some(t) => t.to_vec(),
            None => doc
                .targets
                .iter()
                .map(|t| config::backend_of(t).ok_or("unknown document target"))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|why| Handoff {
                    reason: why,
                    analysis_done: ran_analysis > 0,
                })?,
        };
        let parts = if doc.sessions && doc.part.is_none() {
            match cfg.parts(doc) {
                Ok(p) => Some(p),
                Err(_) => return Err(refuse_after_analysis(ran_analysis, "config::parts failed")),
            }
        } else {
            None
        };
        let with_appendix = doc.appendix.is_some() && (args.appendix || doc.profile == "paper");

        for tgt in tgts {
            let Some(backend) = config::backend_attrs(tgt) else {
                return Err(refuse_after_analysis(ran_analysis, "unknown backend"));
            };
            let defer = if with_appendix && doc.profile == "paper" {
                let doc_cfg = match cfg.for_document(doc) {
                    Ok(c) => c,
                    Err(_) => {
                        return Err(refuse_after_analysis(ran_analysis, "for_document refused"));
                    }
                };
                !super::appendix_apart(&doc_cfg, doc, backend)
            } else {
                false
            };

            if let Some(ref parts) = parts
                && backend.is_slides
            {
                if parts.is_empty() {
                    let src_name = doc
                        .src
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    results.push(PreviewResult {
                        doc: doc.name.clone(),
                        target: tgt.to_string(),
                        appendix: false,
                        ok: false,
                        outputs: Vec::new(),
                        compiled: None,
                        lines: None,
                        hint: None,
                        report: vec![super::tr_tagged(
                            "stopped",
                            "{file} has no `#` headings, so the slides cannot be split by session",
                            &[("file", json!(src_name))],
                        )],
                    });
                }
                let empty = preview::empty_sessions(doc);
                let doc_cfg = match cfg.for_document(doc) {
                    Ok(c) => c,
                    Err(_) => {
                        return Err(refuse_after_analysis(ran_analysis, "for_document refused"));
                    }
                };
                let sel_mark = preview::marked_only(&doc_cfg, backend);
                let unmarked = sel_mark
                    .as_deref()
                    .map(|m| preview::unmarked_sessions(doc, m))
                    .unwrap_or_default();
                let mut built = Vec::new();

                for part in parts {
                    let key = part.part.as_deref().unwrap_or("");
                    if unmarked.contains(key) && !empty.contains(key) {
                        let mark = sel_mark.as_deref().unwrap_or("");
                        results.push(PreviewResult {
                            doc: part.name.clone(),
                            target: tgt.to_string(),
                            appendix: false,
                            ok: true,
                            outputs: Vec::new(),
                            compiled: None,
                            lines: None,
                            hint: None,
                            report: vec![super::tr_tagged(
                                "split",
                                "session {key} has nothing marked .{mark}, so it gets no slides",
                                &[("key", json!(key)), ("mark", json!(mark))],
                            )],
                        });
                        continue;
                    }
                    if empty.contains(key) {
                        results.push(PreviewResult {
                            doc: part.name.clone(),
                            target: tgt.to_string(),
                            appendix: false,
                            ok: true,
                            outputs: Vec::new(),
                            compiled: None,
                            lines: None,
                            hint: None,
                            report: vec![super::tr_tagged(
                                "split",
                                "session {key} has nothing in it yet, so it gets no slides",
                                &[("key", json!(key))],
                            )],
                        });
                        continue;
                    }
                    built.push(part.name.clone());
                    let r = match preview::build_and_compile_one(
                        &mut state,
                        cfg,
                        part,
                        tgt,
                        false,
                        args.compile,
                        false,
                        opts,
                        &today,
                    ) {
                        Ok(r) => r,
                        Err(e) => return Err(refuse_after_analysis(ran_analysis, e.0)),
                    };
                    results.push(r);
                }

                let gone = preview::clear_old_sessions(cfg, doc, tgt, &built);
                if !gone.is_empty()
                    && let Some(last) = results.last_mut()
                {
                    last.report.push(super::tr_tagged(
                        "split",
                        "removed {n} old session {n|file|files} that no longer match the notes: {files}",
                        &[("n", json!(gone.len())), ("files", json!(gone.join(", ")))],
                    ));
                }
                continue;
            }

            let r = match preview::build_and_compile_one(
                &mut state,
                cfg,
                doc,
                tgt,
                false,
                args.compile && !defer,
                false,
                opts,
                &today,
            ) {
                Ok(r) => r,
                Err(e) => return Err(refuse_after_analysis(ran_analysis, e.0)),
            };
            results.push(r);

            if with_appendix {
                let r = match preview::build_and_compile_one(
                    &mut state,
                    cfg,
                    doc,
                    tgt,
                    true,
                    args.compile,
                    false,
                    opts,
                    &today,
                ) {
                    Ok(r) => r,
                    Err(e) => return Err(refuse_after_analysis(ran_analysis, e.0)),
                };
                results.push(r);
            }
        }
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_args_accepts_known_json_flags_and_rejects_handoff_flags() {
        assert_eq!(parse_args(&v(&[])), Some(Args { citations: true, ..Args::default() }));
        assert!(parse_args(&v(&["--json", "--sessions"])).is_some_and(|a| a.json && a.sessions));
        assert_eq!(parse_args(&v(&["--json", "--unknown"])), None);
        assert_eq!(parse_args(&v(&["--json", "--to"])), None);
        assert_eq!(parse_args(&v(&["--json", "--config"])), None);

        let parsed = parse_args(&v(&[
            "lec",
            "paper",
            "--to",
            "pdf,slides",
            "--appendix",
            "--compile",
            "--offline",
            "--no-citations",
            "--no-analysis",
            "--force-analysis",
            "--anonymous",
            "-c",
            "sub",
            "--json",
        ]))
        .expect("should parse");
        assert_eq!(
            parsed,
            Args {
                config: Some(PathBuf::from("sub")),
                documents: vec!["lec".into(), "paper".into()],
                to: Some("pdf,slides".into()),
                appendix: true,
                compile: true,
                offline: true,
                citations: false,
                no_analysis: true,
                force_analysis: true,
                anonymous: true,
                sessions: false,
                json: true,
            }
        );

        let short = parse_args(&v(&["-tslides", "--config=proj/octavo.toml", "--json"]))
            .expect("should parse attached short options");
        assert_eq!(short.to.as_deref(), Some("slides"));
        assert_eq!(short.config, Some(PathBuf::from("proj/octavo.toml")));
        assert!(short.citations);
    }

    #[test]
    fn resolve_targets_allows_only_typst_deck_backends() {
        assert_eq!(
            resolve_targets("pdf, slides , script, slides-handout").unwrap(),
            vec!["typst", "typst-slides", "typst-notes", "typst-slides-handout"]
        );
        assert_eq!(resolve_targets("pdf,typst").unwrap(), vec!["typst"]);
        assert!(resolve_targets("all").is_err());
        assert!(resolve_targets("ALL").is_err());
        assert!(resolve_targets("print").is_err());
        assert!(resolve_targets("word").is_err());
        assert!(resolve_targets("latex").is_err());
        assert_eq!(resolve_targets("poster").unwrap(), vec!["typst-poster"]);
        assert_eq!(resolve_targets("typst-poster").unwrap(), vec!["typst-poster"]);
        assert!(resolve_targets("no-such-target").is_err());
        assert!(resolve_targets(" , ").is_err());
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "octavo-build-cmd-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn base_args(dir: &std::path::Path) -> Args {
        Args { config: Some(dir.to_path_buf()), citations: true, offline: true, json: true, ..Args::default() }
    }

    #[test]
    fn hands_off_on_diagrams_tables_no_docs_and_non_typst() {
        // 1. Project with .qmd unit but no documents: the analysis is all there is
        let d1 = temp_dir("nodocs");
        std::fs::write(
            d1.join("octavo.toml"),
            "lang = \"en\"\nanalysis = [\"analysis/*.qmd\"]\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(d1.join("analysis")).unwrap();
        std::fs::write(d1.join("analysis/a.qmd"), "---\ntitle: A\n---\n").unwrap();
        let (out, _) = run(&Args { no_analysis: true, ..base_args(&d1) }).unwrap();
        assert_eq!(out, "{\"ok\": true, \"results\": []}\n");
        let _ = std::fs::remove_dir_all(&d1);

        // 2. Manual stale .qmd unit does not run automatically and does not hand off
        let d2 = temp_dir("manual-analysis");
        std::fs::write(
            d2.join("octavo.toml"),
            "lang = \"en\"\nanalysis = [\"analysis/*.qmd\"]\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(d2.join("analysis")).unwrap();
        std::fs::write(
            d2.join("analysis/a.qmd"),
            "---\ntitle: A\noctavo:\n  manual: true\n---\n",
        )
        .unwrap();
        std::fs::create_dir_all(d2.join("docs/p")).unwrap();
        std::fs::write(d2.join("docs/p/p.md"), "---\ntitle: P\noutputs: [pdf]\n---\n\n# Hi\n\nText.\n")
            .unwrap();
        std::fs::write(d2.join("literature.bib"), "").unwrap();

        let (out, code) = run(&base_args(&d2)).expect("manual unit should not hand off");
        assert_eq!(code, ExitCode::SUCCESS);
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["ok"], json!(true));
        let mut no_an = base_args(&d2);
        no_an.no_analysis = true;
        let (out, code) = run(&no_an).expect("should succeed with --no-analysis");
        assert_eq!(code, ExitCode::SUCCESS);
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["ok"], json!(true));
        let _ = std::fs::remove_dir_all(&d2);

        // 3. Stale figures/*.typ and tables/*.csv are now built natively
        let d3 = temp_dir("stale-assets");
        std::fs::write(
            d3.join("octavo.toml"),
            "lang = \"en\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(d3.join("docs/p")).unwrap();
        std::fs::write(d3.join("docs/p/p.md"), "---\ntitle: P\noutputs: [pdf]\n---\n\n# Hi\n")
            .unwrap();
        std::fs::write(d3.join("literature.bib"), "").unwrap();
        std::fs::create_dir_all(d3.join("figures")).unwrap();
        std::fs::write(d3.join("figures/dag.typ"), "hello\n").unwrap();
        std::fs::create_dir_all(d3.join("tables")).unwrap();
        std::fs::write(d3.join("tables/t.csv"), "a,b\n1,2\n").unwrap();
        let (out, code) = run(&base_args(&d3)).expect("figures and tables should build natively");
        assert_eq!(code, ExitCode::SUCCESS);
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["ok"], json!(true));
        assert!(d3.join("assets/figures/dag.pdf").is_file());
        assert!(d3.join("assets/figures/dag.png").is_file());
        assert!(d3.join("assets/tables/t.typ").is_file());
        assert!(d3.join("assets/tables/t.tex").is_file());
        assert!(d3.join("assets/tables/t.md").is_file());
        let _ = std::fs::remove_dir_all(&d3);

        // 4. Document with word output -> handoff unless --to pdf overrides
        let d4 = temp_dir("non-typst-doc");
        std::fs::write(
            d4.join("octavo.toml"),
            "lang = \"en\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(d4.join("docs/p")).unwrap();
        std::fs::write(
            d4.join("docs/p/p.md"),
            "---\ntitle: P\noutputs: [pdf, word]\n---\n\n# Hi\n\nBody.\n",
        )
        .unwrap();
        std::fs::write(d4.join("literature.bib"), "").unwrap();
        assert!(run(&base_args(&d4)).is_err());
        let mut only_pdf = base_args(&d4);
        only_pdf.to = Some("pdf".into());
        let (out, code) = run(&only_pdf).expect("--to pdf should build natively");
        assert_eq!(code, ExitCode::SUCCESS);
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["ok"], json!(true));
        let _ = std::fs::remove_dir_all(&d4);
    }

    #[test]
    fn builds_sessions_with_empty_unmarked_old_cleanup_and_flags() {
        let dir = temp_dir("sessions-flags");
        std::fs::write(
            dir.join("octavo.toml"),
            "lang = \"en\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("docs/lec")).unwrap();
        std::fs::write(
            dir.join("docs/lec/lec.md"),
            "---\ntitle: Course\nauthor: Alice\noutputs: [slides]\nslides_select: marked\n---\n\n\
             \\session{One} {#w1}\n\n# Intro\n\n## Shown {.on-slides}\n\nVisible.\n\n\
             ::: {.no-anonymous}\nSecret.\n:::\n\n\
             \\session{Two} {#w2}\n\n# Unmarked\n\nNo slide mark here.\n\n\
             \\session{Three} {#w3}\n\n<!-- only a comment -->\n",
        )
        .unwrap();
        std::fs::write(dir.join("literature.bib"), "").unwrap();
        // Plant an old session file that clear_old_sessions should remove
        std::fs::create_dir_all(dir.join("build/slides")).unwrap();
        let old_file = dir.join("build/slides/lec-slides-old.pdf");
        std::fs::write(&old_file, "stale").unwrap();

        let mut args = base_args(&dir);
        args.compile = true;
        args.anonymous = true;
        args.citations = false;
        let (out, code) = run(&args).expect("sessions build should succeed");
        assert_eq!(code, ExitCode::SUCCESS);
        assert!(!old_file.exists(), "old session file should be deleted");

        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["ok"], json!(true));
        let results = parsed["results"].as_array().unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[0]["doc"], json!("lec-w1"));
        assert!(results[0]["compiled"].as_str().is_some_and(|p| p.ends_with("lec-slides-w1.pdf")));
        assert_eq!(results[1]["doc"], json!("lec-w2"));
        assert_eq!(results[2]["doc"], json!("lec-w3"));
        // the report's text follows the display language: its English words checked in English
        if crate::i18n::language() == "en" {
            assert!(results[1]["report"][0]
                .as_str()
                .unwrap()
                .contains("session w2 has nothing marked .on-slides"));
            assert!(results[2]["report"][0]
                .as_str()
                .unwrap()
                .contains("session w3 has nothing in it yet"));
            assert!(results[2]["report"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l.as_str().unwrap().contains("removed 1 old session file")));
        }

        // Verify --anonymous and --no-citations took effect
        let typ = std::fs::read_to_string(dir.join("build/slides/lec-slides-w1.typ")).unwrap();
        assert!(!typ.contains("Secret."));
        assert!(results[0]["report"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().unwrap().contains("--no-citations")));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
