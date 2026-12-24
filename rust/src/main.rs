//! Octavo's command, in Rust.
//!
//! Octavo is moving from Python to one Rust binary. Until a command has been ported, this binary
//! hands it, unchanged, to the Python `octavo` (see `handoff`): the same arguments, the same
//! standard input and output, the same exit code. So the binary can replace `octavo` on PATH, or
//! in the editor extension, at any step of the move.

mod ai;
mod analysis;
mod argparse;
mod audit;
mod bib;
mod bibcmd;
#[allow(dead_code)]
mod bibread;
mod build;
#[cfg(test)]
mod check_cases;
mod citeproc;
mod citestep;
#[cfg(test)]
mod cli_cases;
mod bundle;
mod cli_json;
mod cmdkit;
mod confedit;
mod envsetup;
mod cli_json_known;
mod collation;
mod config;
mod configmove;
mod dataset;
mod difflib;
mod doctor;
mod extract;
mod fontget;
mod linemap;
mod standalone;
mod syncmarks;
mod handmade;
mod handoff;
mod i18n;
mod inputs;
mod lint;
mod locks;
mod markdown;
mod migrate;
mod ported;
mod paragraphs;
mod prepare;
mod preview;
mod priorwork;
mod pytext;
mod qr;
mod rekey;
mod pydiff;
mod pyre;
mod revise;
mod rewrap;
mod release;
mod replication;
mod review;
mod scaffold;
#[cfg(test)]
mod scaffold_cases;
mod sharedenv;
mod slidecuts;
mod smallcmds;
mod toolget;
mod translation;
mod translate;
mod typeset;
mod values;
mod valuesdiff;
mod watch;
mod writing;
mod zotero;
mod zotero_tidy;
mod writing_cmd;
mod zipfile;

use std::process::ExitCode;

/// The version, the same as the Python package's (`octavo/__init__.py`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What this binary does itself; everything else is handed to the Python `octavo`.
#[derive(Debug, PartialEq, Eq)]
enum Native {
    /// Typst kept running for the preview (`typeset.rs`); internal, not in `octavo --help`.
    TypstServer,
    TypstServerProbe,
    /// Markdown to Typst on standard input/output (`markdown/`); internal, for comparing with pandoc.
    Md2Typst,
    /// Citation formatting on standard input/output (`citestep/`); internal.
    CiteFormat,
    /// Markdown preprocessing on standard input/output (`prepare/`); internal.
    Prepare,
    /// `prepare --probe`: which version of the prepare / deck / slide-cuts requests it reads.
    PrepareProbe,
    /// A slide deck's Typst after pandoc (`prepare/deck.rs`); internal.
    Deck,
    /// Slides that run over split into continuation slides (`slidecuts.rs`); internal.
    SlideCuts,
    /// The font families Typst sees (`typst fonts`), for `octavo doctor`; internal.
    TypstFonts,
    FontCache,
    /// Optional tool installer (`pandoc`, `uv`, `quarto`, `octavo-kit`; `toolget.rs`); internal.
    ToolGet,
    /// Project settings dump (`config/`); internal.
    ConfigDump,
    /// How the command line is read (`argparse.rs`); internal.
    ArgsDump,
    /// Typst build without typesetting (`build/`); internal.
    BuildTypst,
    /// `octavo build` (`build/command.rs`).
    Build(build::command::Args),
    /// Resident preview server (`preview.rs`).
    PreviewServer(Option<std::path::PathBuf>),
    PreviewServerProbe,
    /// Read-only `--json` CLI queries (`documents`, `config`, `values`, `analysis`, `checkbib`,
    /// `migrate`; `cli_json.rs`).
    JsonQuery(cli_json::Command),
    /// Native `octavo analysis run|mark-fresh|prose|missing|install` (`analysis.rs`).
    Analysis(analysis::Command),
    /// `octavo doctor` and `octavo doctor --json` (`doctor.rs`).
    Doctor(doctor::Args),
    /// `octavo env` and `octavo setup --r-editor` (`envsetup.rs`).
    EnvSetup(envsetup::Command),
    /// Project and document scaffolding (`init`, `new`; `scaffold.rs`).
    Scaffold(scaffold::Command),
}

/// Commands of this binary that are not in `octavo --help`; they read their own arguments.
fn internal(args: &[String]) -> bool {
    const NAMES: [&str; 11] = [
        "typst-server", "md2typst", "cite-format", "prepare", "deck", "slide-cuts", "typst-fonts", "font-cache",
        "config-dump", "build-typst", "args-dump",
    ];
    match args.first().map(String::as_str) {
        Some("preview-server" | "tool-get") => args.get(1).is_some_and(|a| a == "--probe"),
        Some(name) => NAMES.contains(&name),
        None => false,
    }
}

/// Which command the arguments ask for, if this binary has it. Options before the command are
/// left to the Python CLI (it knows which of them take a value).
fn native(args: &[String]) -> Option<Native> {
    let force_python = std::env::var_os(preview::FORCE_PYTHON_VAR).is_some_and(|v| !v.is_empty());
    native_with(args, force_python)
}

fn native_with(args: &[String], force_python_preview: bool) -> Option<Native> {
    match args.first().map(String::as_str) {
        Some("typst-server") if args.len() == 1 => Some(Native::TypstServer),
        Some("typst-server") if args.len() == 2 && args[1] == "--probe" => Some(Native::TypstServerProbe),
        Some("md2typst") => Some(Native::Md2Typst),
        Some("cite-format") => Some(Native::CiteFormat),
        Some("prepare") if args.len() == 2 && args[1] == "--probe" => Some(Native::PrepareProbe),
        Some("prepare") => Some(Native::Prepare),
        Some("deck") => Some(Native::Deck),
        Some("slide-cuts") => Some(Native::SlideCuts),
        Some("typst-fonts") if args.len() == 1 => Some(Native::TypstFonts),
        Some("font-cache") => Some(Native::FontCache),
        Some("tool-get") => Some(Native::ToolGet),
        Some("config-dump") => Some(Native::ConfigDump),
        Some("args-dump") => Some(Native::ArgsDump),
        Some("build-typst") => Some(Native::BuildTypst),
        Some("build") => build::command::parse_args(&args[1..]).map(Native::Build),
        Some("preview-server") if !force_python_preview => {
            if args.len() == 2 && args[1] == "--probe" {
                Some(Native::PreviewServerProbe)
            } else {
                preview::parse_args(&args[1..]).map(Native::PreviewServer)
            }
        }
        Some("analysis") => analysis::parse_args(&args[1..])
            .map(Native::Analysis)
            .or_else(|| cli_json::parse_args(args).map(Native::JsonQuery)),
        Some("documents" | "config" | "values" | "check" | "lint" | "checkbib" | "migrate") => {
            cli_json::parse_args(args).map(Native::JsonQuery)
        }
        Some("doctor") => doctor::parse_args(&args[1..]).map(Native::Doctor),
        Some("env" | "setup") => envsetup::parse_args(args).map(Native::EnvSetup),
        Some("init" | "new") => scaffold::parse_args(args).map(Native::Scaffold),
        _ => None,
    }
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if !internal(&args) {
        match argparse::read(&args, i18n::language()) {
            argparse::Asked::Run(given) => args = given.plain(),
            argparse::Asked::Print(s) => {
                print!("{s}");
                return ExitCode::SUCCESS;
            }
            argparse::Asked::Wrong(s) => {
                eprint!("{s}");
                return ExitCode::from(2);
            }
        }
    }
    match native(&args) {
        Some(Native::TypstServer) => typeset::serve(),
        Some(Native::TypstServerProbe) => {
            println!("{}", typeset::PROBE);
            ExitCode::SUCCESS
        }
        Some(Native::Md2Typst) => markdown::command(&args[1..]),
        Some(Native::CiteFormat) => citestep::command(&args[1..]),
        Some(Native::PrepareProbe) => {
            println!("{}", prepare::PROBE);
            ExitCode::SUCCESS
        }
        Some(Native::Prepare) => prepare::preprocess::command(),
        Some(Native::Deck) => prepare::deck::command(),
        Some(Native::SlideCuts) => slidecuts::command(),
        Some(Native::TypstFonts) => typeset::list_fonts(),
        Some(Native::FontCache) => fontget::command(&args[1..]),
        Some(Native::ToolGet) => toolget::command(&args[1..]),
        Some(Native::ArgsDump) => {
            argparse::dump(&args[1..], i18n::language());
            ExitCode::SUCCESS
        }
        Some(Native::ConfigDump) => config::command(&args[1..]),
        Some(Native::BuildTypst) => build::command(&args[1..]),
        Some(Native::Build(ref cmd)) => match build::command::run(cmd) {
            Ok((out, code)) => {
                print!("{out}");
                code
            }
            Err(handoff) => {
                if std::env::var_os("OCTAVO_RUST_WHY").is_some() {
                    eprintln!("octavo (rust): handed to Python: {}", handoff.reason);
                }
                let mut args = args;
                if handoff.analysis_done {
                    // What just ran must not run a second time
                    args.retain(|a| a != "--force-analysis");
                    args.push("--no-analysis".to_string());
                }
                handoff::run(&args)
            }
        },
        Some(Native::PreviewServer(cfg)) => preview::serve(cfg),
        Some(Native::PreviewServerProbe) => {
            println!("{}", preview::PROBE);
            ExitCode::SUCCESS
        }
        Some(Native::JsonQuery(ref cmd)) => match cli_json::run(cmd) {
            Ok((out, code)) => {
                print!("{out}");
                code
            }
            Err(why) => {
                // OCTAVO_RUST_WHY=1 says why the Rust octavo handed the command to Python
                if std::env::var_os("OCTAVO_RUST_WHY").is_some() {
                    eprintln!("octavo (rust): handed to Python: {why}");
                }
                handoff::run(&args)
            }
        },
        Some(Native::Analysis(ref cmd)) => match analysis::run(cmd) {
            Ok(code) => code,
            Err(why) => {
                if std::env::var_os("OCTAVO_RUST_WHY").is_some() {
                    eprintln!("octavo (rust): handed to Python: {why}");
                }
                handoff::run(&args)
            }
        },
        Some(Native::Doctor(ref cmd)) => doctor::run(cmd),
        Some(Native::EnvSetup(ref cmd)) => match envsetup::run(cmd) {
            Ok(code) => code,
            Err(why) => {
                if std::env::var_os("OCTAVO_RUST_WHY").is_some() {
                    eprintln!("octavo (rust): handed to Python: {why}");
                }
                handoff::run(&args)
            }
        },
        Some(Native::Scaffold(ref cmd)) => match scaffold::run(cmd) {
            Ok(out) => {
                print!("{}", out.stdout);
                eprint!("{}", out.stderr);
                match scaffold::env_after(&args).filter(|_| out.code == 0) {
                    Some(project) => {
                        println!();
                        let after = vec!["env".to_string(), format!("--config={}", project.display())];
                        envsetup::run(&envsetup::Command::Env { config: Some(project) })
                            .unwrap_or_else(|_| handoff::run(&after))
                    }
                    None => ExitCode::from(out.code),
                }
            }
            Err(_) => handoff::run(&args),
        },
        None => match ported::find(&args).map(|run| run(&args)) {
            Some(Ok(code)) => code,
            Some(Err(why)) => {
                if std::env::var_os("OCTAVO_RUST_WHY").is_some() {
                    eprintln!("octavo (rust): handed to Python: {why}");
                }
                handoff::run(&args)
            }
            None => handoff::run(&args),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_what_this_binary_has_is_answered_here() {
        for line in [&["build"][..], &["build", "--sessions", "--json"], &["build", "lec", "--compile"]] {
            assert!(matches!(native(&v(line)), Some(Native::Build(_))), "{line:?}");
        }
        assert_eq!(native(&v(&["build", "--unknown", "--json"])), None);
        assert_eq!(native(&v(&[])), None);
        assert_eq!(native(&v(&["typst-server"])), Some(Native::TypstServer));
        assert_eq!(native(&v(&["typst-server", "--probe"])), Some(Native::TypstServerProbe));
        assert_eq!(native(&v(&["cite-format", "--probe"])), Some(Native::CiteFormat));
        assert_eq!(
            native(&v(&["cite-format", "/tmp", "--", "-t", "typst-citations"])),
            Some(Native::CiteFormat)
        );
        assert_eq!(native(&v(&["prepare"])), Some(Native::Prepare));
        assert_eq!(native(&v(&["prepare", "--probe"])), Some(Native::PrepareProbe));
        assert_eq!(native(&v(&["deck"])), Some(Native::Deck));
        assert_eq!(native(&v(&["slide-cuts"])), Some(Native::SlideCuts));
        assert_eq!(native(&v(&["typst-fonts"])), Some(Native::TypstFonts));
        assert_eq!(native(&v(&["font-cache"])), Some(Native::FontCache));
        assert_eq!(native(&v(&["tool-get", "--probe"])), Some(Native::ToolGet));
        assert_eq!(native(&v(&["tool-get", "pandoc"])), Some(Native::ToolGet));
        assert_eq!(native(&v(&["tool-get", "uv"])), Some(Native::ToolGet));
        assert_eq!(native(&v(&["tool-get", "quarto"])), Some(Native::ToolGet));
        assert_eq!(native(&v(&["tool-get", "octavo-kit"])), Some(Native::ToolGet));
        assert_eq!(native(&v(&["config-dump", "octavo.toml"])), Some(Native::ConfigDump));
        assert_eq!(
            native(&v(&["build-typst", "octavo.toml", "paper", "typst"])),
            Some(Native::BuildTypst)
        );
        assert_eq!(
            native_with(&v(&["preview-server"]), false),
            Some(Native::PreviewServer(None))
        );
        assert_eq!(
            native_with(&v(&["preview-server", "--config", "octavo.toml"]), false),
            Some(Native::PreviewServer(Some(std::path::PathBuf::from("octavo.toml"))))
        );
        assert_eq!(
            native_with(&v(&["preview-server", "-c", "sub"]), false),
            Some(Native::PreviewServer(Some(std::path::PathBuf::from("sub"))))
        );
        assert_eq!(
            native_with(&v(&["preview-server", "--probe"]), false),
            Some(Native::PreviewServerProbe)
        );
        assert_eq!(native_with(&v(&["preview-server", "--help"]), false), None);
        assert_eq!(native_with(&v(&["preview-server"]), true), None);
        assert_eq!(native_with(&v(&["preview-server", "--probe"]), true), None);
        assert_eq!(
            native(&v(&["documents", "--json"])),
            Some(Native::JsonQuery(cli_json::Command::Documents { config: None }))
        );
        assert!(matches!(native(&v(&["documents"])), Some(Native::JsonQuery(cli_json::Command::DocumentsText { .. }))));
        assert_eq!(
            native(&v(&["config", "--doc", "paper", "--json"])),
            Some(Native::JsonQuery(cli_json::Command::Config {
                config: None,
                doc: Some("paper".into()),
            }))
        );
        assert_eq!(native(&v(&["config", "set", "lang", "en", "--json"])), None);
        assert_eq!(
            native(&v(&["values", "-c", "sub", "--json"])),
            Some(Native::JsonQuery(cli_json::Command::Values {
                config: Some(std::path::PathBuf::from("sub")),
            }))
        );
        assert_eq!(native(&v(&["values", "--diff", "--json"])), None);
        assert_eq!(
            native(&v(&["analysis", "--json"])),
            Some(Native::JsonQuery(cli_json::Command::Analysis { config: None }))
        );
        assert_eq!(
            native(&v(&["analysis", "status", "-c", "sub", "--json"])),
            Some(Native::JsonQuery(cli_json::Command::Analysis {
                config: Some(std::path::PathBuf::from("sub")),
            }))
        );
        assert!(matches!(native(&v(&["analysis"])), Some(Native::Analysis(analysis::Command::Status { .. }))));
        assert_eq!(
            native(&v(&["analysis", "run", "--force", "a.qmd"])),
            Some(Native::Analysis(analysis::Command::Run {
                config: None,
                names: vec!["a.qmd".into()],
                force: true,
                keep_cache: false,
            }))
        );
        assert_eq!(
            native(&v(&["analysis", "prose", "a.qmd", "--json"])),
            Some(Native::Analysis(analysis::Command::Prose {
                config: None,
                names: vec!["a.qmd".into()],
                json: true,
            }))
        );
        assert_eq!(
            native(&v(&["analysis", "missing", "--json"])),
            Some(Native::Analysis(analysis::Command::Missing {
                config: None,
                names: vec![],
                json: true,
            }))
        );
        assert_eq!(
            native(&v(&["analysis", "install", "--json"])),
            Some(Native::Analysis(analysis::Command::Install {
                config: None,
                names: vec![],
                json: true,
            }))
        );
        assert_eq!(
            native(&v(&["analysis", "mark-fresh", "a.qmd"])),
            Some(Native::Analysis(analysis::Command::MarkFresh {
                config: None,
                names: vec!["a.qmd".into()],
            }))
        );
        assert_eq!(
            native(&v(&["checkbib", "--json"])),
            Some(Native::JsonQuery(cli_json::Command::Checkbib { config: None }))
        );
        assert_eq!(
            native(&v(&["checkbib", "--list", "--unused", "--config", "p", "--json"])),
            Some(Native::JsonQuery(cli_json::Command::Checkbib {
                config: Some(std::path::PathBuf::from("p")),
            }))
        );
        assert_eq!(
            native(&v(&["checkbib"])),
            Some(Native::JsonQuery(cli_json::Command::CheckbibText {
                config: None,
                list: false,
                unused: false,
            }))
        );
        assert_eq!(
            native(&v(&["check"])),
            Some(Native::JsonQuery(cli_json::Command::Check {
                config: None,
                strict: false,
                verbose: false,
                anonymous: false,
                json: false,
            }))
        );
        assert_eq!(
            native(&v(&["check", "--strict", "-v", "--anonymous", "--json", "-c", "sub"])),
            Some(Native::JsonQuery(cli_json::Command::Check {
                config: Some(std::path::PathBuf::from("sub")),
                strict: true,
                verbose: true,
                anonymous: true,
                json: true,
            }))
        );
        assert_eq!(native(&v(&["check", "unknown"])), None);
        assert_eq!(
            native(&v(&["check", "cites", "--list", "--unused"])),
            Some(Native::JsonQuery(cli_json::Command::CheckbibText {
                config: None,
                list: true,
                unused: true,
            }))
        );
        assert_eq!(native(&v(&["check", "cites", "--json"])), None);
        assert_eq!(
            native(&v(&["check", "lint", "-c", "p"])),
            Some(Native::JsonQuery(cli_json::Command::LintText {
                config: Some(std::path::PathBuf::from("p")),
            }))
        );
        assert_eq!(native(&v(&["check", "lint", "--json"])), None);
        assert_eq!(native(&v(&["check", "lint", "--unused"])), None);
        assert_eq!(native(&v(&["lint"])), Some(Native::JsonQuery(cli_json::Command::LintText { config: None })));
        assert_eq!(native(&v(&["lint", "--json"])), None);
        assert_eq!(
            native(&v(&["migrate", "--json"])),
            Some(Native::JsonQuery(cli_json::Command::Migrate { config: None }))
        );
        assert_eq!(
            native(&v(&["migrate", "-c", "sub", "--json"])),
            Some(Native::JsonQuery(cli_json::Command::Migrate {
                config: Some(std::path::PathBuf::from("sub")),
            }))
        );
        assert_eq!(native(&v(&["migrate", "--docs", "--json"])), None);
        assert_eq!(native(&v(&["migrate", "--rules"])), None);
        assert_eq!(
            native(&v(&["doctor"])),
            Some(Native::Doctor(doctor::Args { verbose: false, json: false }))
        );
        assert_eq!(
            native(&v(&["doctor", "--json"])),
            Some(Native::Doctor(doctor::Args { verbose: false, json: true }))
        );
        assert_eq!(
            native(&v(&["doctor", "-v"])),
            Some(Native::Doctor(doctor::Args { verbose: true, json: false }))
        );
        assert_eq!(
            native(&v(&["doctor", "--verbose", "--json"])),
            Some(Native::Doctor(doctor::Args { verbose: true, json: true }))
        );
        assert_eq!(native(&v(&["doctor", "--help"])), None);
        assert_eq!(native(&v(&["doctor", "extra"])), None);
        assert_eq!(
            native(&v(&["init", "proj", "--lang", "en"])),
            Some(Native::Scaffold(scaffold::Command::Init {
                dir: std::path::PathBuf::from("proj"),
                lang: "en".into(),
                with_parts: None,
                all: false,
                example: false,
                engine: "r".into(),
                force: false,
            }))
        );
        assert!(matches!(native(&v(&["init", "proj", "--env"])), Some(Native::Scaffold(_))));
        assert_eq!(
            native(&v(&["new", "paper", "p1", "--json"])),
            Some(Native::Scaffold(scaffold::Command::New {
                config: None,
                kind: "paper".into(),
                name: "p1".into(),
                example: false,
                appendix: false,
                tex: false,
                lang: None,
                engine: "r".into(),
                json: true,
                force: false,
            }))
        );
        assert!(matches!(native(&v(&["new", "analysis", "a1", "--env"])), Some(Native::Scaffold(_))));
    }
}
