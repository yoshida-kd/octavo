//! What the extension reads: `documents`, `config`, `values`, `analysis`, `checkbib` and `migrate` with `--json`.
//! Here the arguments are read and the command is chosen; each command is in a file of its own.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode};
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::argparse;
use crate::bib;
use crate::build::templates;
use crate::cli_json_known;
use crate::config::{self, Config, Document};
use crate::jaforms;
use crate::prepare::crossref;
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_strip, py_truthy};
use crate::prepare::values::{self as prep_values, py_float_str};
use crate::values as val_loader;

mod analysis;
mod checkbib;
mod documents;
mod migrate;
mod pyjson;
mod settings;
mod units;
mod values;
mod words;
#[cfg(test)]
mod tests;

use analysis::*;
pub(crate) use checkbib::*;
use documents::*;
pub(crate) use migrate::*;
pub(crate) use pyjson::*;
pub(crate) use settings::*;
pub(crate) use units::*;
pub(crate) use values::*;
pub(crate) use words::*;

// ---------------------------------------------------------------- CLI argument parsing

/// A read-only `--json` CLI command that Rust can attempt to answer natively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Documents {
        config: Option<PathBuf>,
    },
    Config {
        config: Option<PathBuf>,
        doc: Option<String>,
    },
    /// `octavo documents` without `--json`: the list for a person.
    DocumentsText {
        config: Option<PathBuf>,
    },
    Values {
        config: Option<PathBuf>,
    },
    /// `octavo values` without `--json`, and `octavo check values` (same output): the text report.
    ValuesText {
        config: Option<PathBuf>,
        unused: bool,
    },
    Analysis {
        config: Option<PathBuf>,
    },
    Checkbib {
        config: Option<PathBuf>,
    },
    Lint {
        config: Option<PathBuf>,
    },
    /// `octavo lint` (or `check lint`) without `--json`: the text report (`lint.rs`).
    LintText {
        config: Option<PathBuf>,
    },
    /// `octavo check [--strict] [--verbose] [--anonymous] [--json] [--config PATH]` (`audit.rs`).
    Check {
        config: Option<PathBuf>,
        strict: bool,
        verbose: bool,
        anonymous: bool,
        json: bool,
    },
    /// `octavo checkbib` (or `check cites`) without `--json`: the text report.
    CheckbibText {
        config: Option<PathBuf>,
        list: bool,
        unused: bool,
    },
    Migrate {
        config: Option<PathBuf>,
    },
}

/// Parse arguments for `documents`, `config` (read-only `show`), `values`, `analysis` (status),
/// `checkbib`, or `migrate` (pending list) when `--json` is requested. Returns `None` for any
/// argument shape that should stay with Python.
pub fn parse_args(args: &[String]) -> Option<Command> {
    let a = argparse::given(args).ok()?;
    let config = a.config().map(Path::to_path_buf);
    let json = a.has("--json");
    let words: Vec<&str> = a.positional.iter().map(String::as_str).collect();
    let text = |config| Command::ValuesText { config, unused: a.has("--unused") };
    let cites = |config| Command::CheckbibText { config, list: a.has("--list"), unused: a.has("--unused") };
    Some(match (a.command.as_str(), &words[..]) {
        ("documents", []) => if json { Command::Documents { config } } else { Command::DocumentsText { config } },
        ("config", [] | ["show"]) if json && a.value("--doc") != Some("") => {
            Command::Config { config, doc: a.value("--doc").map(str::to_string) }
        }
        // one part of the check, by its own name too (`--diff`: valuesdiff.rs)
        ("values", []) | ("check", ["values"]) if a.has("--diff") => return None,
        ("values", []) | ("check", ["values"]) => if json { Command::Values { config } } else { text(config) },
        ("checkbib", []) | ("check", ["cites"]) => if json { Command::Checkbib { config } } else { cites(config) },
        ("lint", []) | ("check", ["lint"]) => if json { Command::Lint { config } } else { Command::LintText { config } },
        ("check", []) if a.only(&["--strict", "--verbose", "--anonymous", "--json"]) => Command::Check {
            config,
            strict: a.has("--strict"),
            verbose: a.has("--verbose"),
            anonymous: a.has("--anonymous"),
            json,
        },
        ("analysis", [] | ["status" | "mark-fresh", ..]) if json => Command::Analysis { config },
        ("migrate", []) if json && a.only(&["--json"]) => Command::Migrate { config },
        _ => return None,
    })
}

// ---------------------------------------------------------------- shared file/config helpers

pub(crate) fn load_config(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<Config, &'static str> {
    let owned: PathBuf;
    let target: Option<&Path> = match (config_arg, cwd) {
        (Some(p), Some(dir)) if !p.is_absolute() => {
            owned = dir.join(p);
            Some(&owned)
        }
        (Some(p), _) => Some(p),
        (None, Some(dir)) => Some(dir),
        (None, None) => None,
    };
    config::load(target).map_err(|_| "config::load refused")
}

pub(crate) fn read_text_universal(path: &Path) -> Result<String, &'static str> {
    let bytes = fs::read(path).map_err(|_| "cannot read manuscript file")?;
    let s = String::from_utf8(bytes).map_err(|_| "non-UTF-8 manuscript file")?;
    if s.contains('\r') {
        Ok(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Ok(s)
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ---------------------------------------------------------------- execution entry points

/// Execute a parsed native `--json` command using the current working directory and environment
/// language. Returns `Ok((stdout, exit_code))` or `Err(reason)`.
pub fn run(cmd: &Command) -> Result<(String, ExitCode), &'static str> {
    let lang = crate::i18n::language();
    let (out, code) = run_with(cmd, None, lang)?;
    Ok((out, ExitCode::from(code)))
}

/// Execute a parsed native `--json` command with an explicit working directory (for in-process
/// tests) and language (`"en"` or `"ja"`).
pub fn run_with(
    cmd: &Command,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    match cmd {
        Command::Documents { config } => run_documents(config.as_deref(), cwd),
        Command::DocumentsText { config } => run_documents_text(config.as_deref(), cwd, lang),
        Command::Config { config, doc } => run_config(config.as_deref(), doc.as_deref(), cwd, lang),
        Command::Values { config } => run_values(config.as_deref(), cwd, lang),
        Command::ValuesText { config, unused } => {
            run_values_text(config.as_deref(), cwd, lang, *unused)
        }
        Command::Analysis { config } => run_analysis(config.as_deref(), cwd),
        Command::Checkbib { config } => run_checkbib(config.as_deref(), cwd, lang),
        Command::CheckbibText {
            config,
            list,
            unused,
        } => run_checkbib_text(config.as_deref(), cwd, lang, *list, *unused),
        Command::Check {
            config,
            strict,
            verbose,
            anonymous,
            json,
        } => crate::audit::run_text(
            config.as_deref(),
            cwd,
            lang,
            *strict,
            *verbose,
            *anonymous,
            *json,
        ),
        Command::Lint { config } => crate::lint::run_json(config.as_deref(), cwd, lang),
        Command::LintText { config } => crate::lint::run_text(config.as_deref(), cwd, lang),
        Command::Migrate { config } => run_migrate(config.as_deref(), cwd, lang),
    }
}
