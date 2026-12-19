//! Native `octavo build ... --json` command in Rust (ported from `octavo/cli.py::cmd_build`,
//! `octavo/build.py::run`, and `octavo/fontfetch.py::ensure`).
//!
//! Answers Typst builds (`typst`, `typst-slides`, `typst-slides-handout`, `typst-notes`) wholly
//! in-process without starting Python. Anything it cannot answer identically (missing `--json`,
//! `--sessions`, `--force-analysis`, unknown flags, non-Typst targets including `all`/`print` and
//! `typst-poster`, stale `.qmd` analysis units, stale `figures/*.typ` or `tables/*.csv`, projects
//! with no documents, config errors, or any `Refused` / `BuildRefused` during the build) returns
//! `Err` without printing to stdout so `main.rs` hands the command unchanged to the Python CLI.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use serde_json::{Value, json};
use typst_kit::fonts::FontStore;

use crate::cli_json;
use crate::config::{self, Config};
use crate::fontget;
use crate::i18n;
use crate::prepare::preprocess::py_truthy;
use crate::preview::{self, BuildOpts, PreviewResult, PreviewState};
use crate::typeset;

/// Values of `OCTAVO_FONTS_FETCH` that disable automatic font fetching (`fontfetch.OFF`).
const FONTS_FETCH_OFF: &[&str] = &["off", "0", "no", "false"];

/// Parsed arguments for `octavo build ... --json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub config: Option<PathBuf>,
    pub documents: Vec<String>,
    pub to: Option<String>,
    pub appendix: bool,
    pub compile: bool,
    pub offline: bool,
    pub citations: bool,
    pub no_analysis: bool,
    pub anonymous: bool,
}

/// Parse `octavo build` arguments (after the `build` subcommand word).
///
/// Returns `None` whenever Python must handle the command: no `--json`, `--sessions`,
/// `--force-analysis`, missing option values, or any unknown option.
pub fn parse_args(args: &[String]) -> Option<Args> {
    let mut config: Option<PathBuf> = None;
    let mut documents: Vec<String> = Vec::new();
    let mut to: Option<String> = None;
    let mut appendix = false;
    let mut compile = false;
    let mut offline = false;
    let mut citations = true;
    let mut no_analysis = false;
    let mut anonymous = false;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if let Some((path, next)) = cli_json::parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else if a == "--to" || a == "-t" {
            let val = args.get(i + 1)?;
            if val.is_empty() || val.starts_with('-') {
                return None;
            }
            to = Some(val.clone());
            i += 2;
        } else if let Some(val) = a.strip_prefix("--to=") {
            if val.is_empty() {
                return None;
            }
            to = Some(val.to_string());
            i += 1;
        } else if let Some(val) = a.strip_prefix("-t")
            && !val.is_empty()
        {
            to = Some(val.to_string());
            i += 1;
        } else if a == "--appendix" {
            appendix = true;
            i += 1;
        } else if a == "--compile" {
            compile = true;
            i += 1;
        } else if a == "--offline" {
            offline = true;
            i += 1;
        } else if a == "--no-citations" {
            citations = false;
            i += 1;
        } else if a == "--no-analysis" {
            no_analysis = true;
            i += 1;
        } else if a == "--anonymous" {
            anonymous = true;
            i += 1;
        } else if a == "--json" {
            json = true;
            i += 1;
        } else if a == "--sessions" || a == "--force-analysis" || a.starts_with('-') {
            return None;
        } else {
            documents.push(a.to_string());
            i += 1;
        }
    }

    json.then_some(Args {
        config,
        documents,
        to,
        appendix,
        compile,
        offline,
        citations,
        no_analysis,
        anonymous,
    })
}

/// Port of `octavo/backends/__init__.py::resolve_targets`, refusing any target outside
/// `DECK_BACKENDS` (including `all`, `ALL`, `print`, `typst-poster`, Word, LaTeX, Beamer).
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

/// Check whether `cli.py::run_analysis` (with `auto=True`, `force=False`) would run or warn on any
/// stale `.qmd` unit.
fn analysis_would_run(cfg: &Config) -> Result<bool, &'static str> {
    if !cfg.values.get("analysis").is_some_and(py_truthy) {
        return Ok(false);
    }
    if !cfg.values.get("analysis_auto").is_some_and(py_truthy) {
        return Ok(false);
    }
    let units = cli_json::analysis_units(cfg)?;
    let auto_units: Vec<_> = units
        .into_iter()
        .filter(|u| u.src.is_file() && !u.manual)
        .collect();
    if auto_units.is_empty() {
        return Ok(false);
    }
    let stamp = cli_json::read_stamp(cfg);
    Ok(auto_units.iter().any(|u| cli_json::is_stale(cfg, u, &stamp)))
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

/// Execute `octavo build ... --json`.
///
/// Returns `Ok((json_stdout, exit_code))` when handled natively, or `Err(reason)` to hand off
/// unchanged to the Python CLI (having printed nothing to stdout).
pub fn run(args: &Args) -> Result<(String, ExitCode), &'static str> {
    let cfg = config::load(args.config.as_deref()).map_err(|_| "config::load refused")?;

    // Validate document names up front (matching cmd_build)
    let docs = if !args.documents.is_empty() {
        args.documents
            .iter()
            .map(|name| cfg.document(name).map_err(|_| "unknown document"))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        if cfg.documents.is_empty() {
            return Err("no documents in config");
        }
        cfg.documents.clone()
    };

    // Validate targets up front (both explicit --to and each document's configured targets)
    let explicit_targets = match args.to.as_deref() {
        Some(spec) => Some(resolve_targets(spec)?),
        None => None,
    };
    if explicit_targets.is_none() {
        for doc in &docs {
            for t in &doc.targets {
                let backend = config::backend_of(t).ok_or("unknown document target")?;
                if !super::DECK_BACKENDS.contains(&backend) {
                    return Err("non-Typst document target");
                }
            }
        }
    }

    // Hand off if analysis, figures/*.typ, or tables/*.csv need work
    if !args.no_analysis && analysis_would_run(&cfg)? {
        return Err("analysis unit is stale");
    }
    if preview::diagrams_stale(&cfg) {
        return Err("figures/*.typ stale");
    }
    if preview::tables_need_work(&cfg) {
        return Err("tables/*.csv need work");
    }

    let fonts = ensure_fonts(args.offline, true);
    let mut state = PreviewState::new(fonts);
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let opts = BuildOpts {
        anonymous: args.anonymous,
        citations: args.citations,
        offline: args.offline,
    };

    let mut results: Vec<PreviewResult> = Vec::new();
    for doc in &docs {
        let tgts: Vec<&'static str> = match &explicit_targets {
            Some(t) => t.clone(),
            None => doc
                .targets
                .iter()
                .map(|t| config::backend_of(t).ok_or("unknown document target"))
                .collect::<Result<Vec<_>, _>>()?,
        };
        let parts = if doc.sessions && doc.part.is_none() {
            Some(cfg.parts(doc).map_err(|_| "config::parts failed")?)
        } else {
            None
        };
        let with_appendix = doc.appendix.is_some() && (args.appendix || doc.profile == "paper");

        for tgt in tgts {
            let backend = config::backend_attrs(tgt).ok_or("unknown backend")?;
            let defer = if with_appendix && doc.profile == "paper" {
                let doc_cfg = cfg
                    .for_document(doc)
                    .map_err(|_| "for_document refused")?;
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
                        ok: false,
                        outputs: Vec::new(),
                        compiled: None,
                        lines: None,
                        report: vec![super::tr_tagged(
                            "stopped",
                            "{file} has no `#` headings, so the slides cannot be split by session",
                            &[("file", json!(src_name))],
                        )],
                    });
                }
                let empty = preview::empty_sessions(doc);
                let doc_cfg = cfg
                    .for_document(doc)
                    .map_err(|_| "for_document refused")?;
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
                            ok: true,
                            outputs: Vec::new(),
                            compiled: None,
                            lines: None,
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
                            ok: true,
                            outputs: Vec::new(),
                            compiled: None,
                            lines: None,
                            report: vec![super::tr_tagged(
                                "split",
                                "session {key} has nothing in it yet, so it gets no slides",
                                &[("key", json!(key))],
                            )],
                        });
                        continue;
                    }
                    built.push(part.name.clone());
                    let r = preview::build_and_compile_one(
                        &mut state,
                        &cfg,
                        part,
                        tgt,
                        false,
                        args.compile,
                        false,
                        opts,
                        &today,
                    )
                    .map_err(|e| e.0)?;
                    results.push(r);
                }

                let gone = preview::clear_old_sessions(&cfg, doc, tgt, &built);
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

            let r = preview::build_and_compile_one(
                &mut state,
                &cfg,
                doc,
                tgt,
                false,
                args.compile && !defer,
                false,
                opts,
                &today,
            )
            .map_err(|e| e.0)?;
            results.push(r);

            if with_appendix {
                let r = preview::build_and_compile_one(
                    &mut state,
                    &cfg,
                    doc,
                    tgt,
                    true,
                    args.compile,
                    false,
                    opts,
                    &today,
                )
                .map_err(|e| e.0)?;
                results.push(r);
            }
        }
    }

    let all_ok = results.iter().all(|r| r.ok);
    let serialized: Vec<Value> = results.iter().map(PreviewResult::to_json).collect();
    let payload = json!({
        "ok": all_ok,
        "results": serialized,
    });
    let out = format!("{}\n", cli_json::py_json_dumps(&payload));
    let code = if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    };
    Ok((out, code))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_args_accepts_known_json_flags_and_rejects_handoff_flags() {
        assert_eq!(parse_args(&v(&[])), None);
        assert_eq!(parse_args(&v(&["--compile"])), None);
        assert_eq!(parse_args(&v(&["--json", "--sessions"])), None);
        assert_eq!(parse_args(&v(&["--json", "--force-analysis"])), None);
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
                anonymous: true,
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
        assert!(resolve_targets("poster").is_err());
        assert!(resolve_targets("typst-poster").is_err());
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
        Args {
            config: Some(dir.to_path_buf()),
            documents: Vec::new(),
            to: None,
            appendix: false,
            compile: false,
            offline: true,
            citations: true,
            no_analysis: false,
            anonymous: false,
        }
    }

    #[test]
    fn hands_off_on_stale_analysis_diagrams_tables_no_docs_and_non_typst() {
        // 1. Project with .qmd unit but no documents -> handoff
        let d1 = temp_dir("nodocs");
        std::fs::write(
            d1.join("octavo.toml"),
            "lang = \"en\"\nanalysis = [\"analysis/*.qmd\"]\n",
        )
        .unwrap();
        std::fs::create_dir_all(d1.join("analysis")).unwrap();
        std::fs::write(d1.join("analysis/a.qmd"), "---\ntitle: A\n---\n").unwrap();
        assert!(run(&base_args(&d1)).is_err());
        let _ = std::fs::remove_dir_all(&d1);

        // 2. Stale .qmd unit -> handoff unless --no-analysis
        let d2 = temp_dir("stale-analysis");
        std::fs::write(
            d2.join("octavo.toml"),
            "lang = \"en\"\nanalysis = [\"analysis/*.qmd\"]\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(d2.join("analysis")).unwrap();
        std::fs::write(d2.join("analysis/a.qmd"), "---\ntitle: A\n---\n").unwrap();
        std::fs::create_dir_all(d2.join("docs/p")).unwrap();
        std::fs::write(d2.join("docs/p/p.md"), "---\ntitle: P\noutputs: [pdf]\n---\n\n# Hi\n\nText.\n")
            .unwrap();
        std::fs::write(d2.join("literature.bib"), "").unwrap();

        assert!(run(&base_args(&d2)).is_err());
        let mut no_an = base_args(&d2);
        no_an.no_analysis = true;
        let (out, code) = run(&no_an).expect("should succeed with --no-analysis");
        assert_eq!(code, ExitCode::SUCCESS);
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["ok"], json!(true));
        let _ = std::fs::remove_dir_all(&d2);

        // 3. Stale figures/*.typ and tables/*.csv -> handoff
        let d3 = temp_dir("stale-assets");
        std::fs::write(
            d3.join("octavo.toml"),
            "lang = \"en\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(d3.join("docs/p")).unwrap();
        std::fs::write(d3.join("docs/p/p.md"), "---\ntitle: P\noutputs: [pdf]\n---\n\n# Hi\n")
            .unwrap();
        std::fs::create_dir_all(d3.join("figures")).unwrap();
        std::fs::write(d3.join("figures/dag.typ"), "hello\n").unwrap();
        assert!(run(&base_args(&d3)).is_err());
        std::fs::remove_file(d3.join("figures/dag.typ")).unwrap();

        std::fs::create_dir_all(d3.join("tables")).unwrap();
        std::fs::write(d3.join("tables/t.csv"), "a,b\n1,2\n").unwrap();
        assert!(run(&base_args(&d3)).is_err());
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
