//! Native Rust implementation of `octavo analysis run|mark-fresh|prose|missing|install`, plus
//! running stale `.qmd` units before `octavo build --json`.
//!
//! Ported from `octavo/analysis.py`, `octavo/cli.py` (`cmd_analysis`, `analysis_packages`,
//! `run_analysis`), `octavo/envsetup.py` (`install_missing`, `missing_packages`,
//! `_installed_lines`), `octavo/values.py::snapshot`, and `octavo/inputs.py::env`.
//!
//! Every refusal is decided before any external tool is started or any file
//! is written. Once quarto or Rscript starts, this module finishes the command itself.

use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value};

use crate::argparse;
use crate::cli_json::{
    self, AnalysisUnit, STAMP_NAME, analysis_key, analysis_units, declared_inputs, digest_paths,
    hex_sha256, input_env_name, is_stale, py_json_dumps, py_json_dumps_indent, py_stem, qmd_engine,
    read_stamp, slot_map, tr, tr_pairs, tr_slots, unit_digest, unit_newest,
};
use crate::config::{self, Config};
use crate::i18n;
use crate::prepare::preprocess::{py_strip, py_truthy};
use crate::prepare::values as prep_values;
use crate::values as val_loader;

// ---------------------------------------------------------------- R scripts (byte-for-byte from octavo/envsetup.py)

pub(crate) const R_REPOS: &str = r#"
octavo_repos <- function() {
  repos <- getOption("repos")
  if (is.null(repos)) repos <- character()
  cran <- if ("CRAN" %in% names(repos)) unname(repos[["CRAN"]]) else "@CRAN@"
  if (identical(cran, "@CRAN@")) {
    ppm <- "https://packagemanager.posit.co/cran/latest"
    ok <- identical(Sys.info()[["sysname"]], "Linux") && isTRUE(tryCatch(
      identical(attr(curlGetHeaders(paste0(ppm, "/src/contrib/PACKAGES"), timeout = 10L), "status"), 200L),
      error = function(e) FALSE))
    repos[["CRAN"]] <- if (ok) ppm else "https://cloud.r-project.org"
  }
  repos
}
"#;

pub(crate) const R_FUNCTIONS_TAIL: &str = r#"
options(repos = octavo_repos())
octavo_missing <- function(paths) {
  deps <- tryCatch(unique(renv::dependencies(paths, quiet = TRUE)$Package),
                   error = function(e) character())
  deps <- deps[nzchar(deps) & deps != "R"]
  setdiff(deps, rownames(utils::installed.packages()))
}
octavo_install <- function(pkgs) {
  pkgs <- unique(pkgs)
  if (!length(pkgs)) return(character())
  try(renv::install(pkgs, prompt = FALSE), silent = TRUE)
  for (p in pkgs[!vapply(pkgs, requireNamespace, logical(1), quietly = TRUE)]) {
    try(renv::install(p, prompt = FALSE), silent = TRUE)
  }
  ok <- pkgs[vapply(pkgs, requireNamespace, logical(1), quietly = TRUE)]
  cat("\nOCTAVO-INSTALLED:", ok, "\n")
  cat("OCTAVO-FAILED:", setdiff(pkgs, ok), "\n")
  ok
}
"#;

const MISSING_SCRIPT_TAIL: &str = r#"
ok <- octavo_install(octavo_missing(c(@@PATHS@@)))
if (length(ok)) renv::snapshot(prompt = FALSE)
"#;

const CHECK_SCRIPT: &str = r#"
deps <- tryCatch(unique(renv::dependencies(c(@@PATHS@@), quiet = TRUE)$Package),
                 error = function(e) character())
deps <- deps[nzchar(deps) & deps != "R"]
cat("\nOCTAVO-MISSING:", setdiff(deps, rownames(utils::installed.packages())), "\n")
"#;

fn build_missing_script(paths: &str) -> String {
    let mut out = String::with_capacity(
        R_REPOS.len() + R_FUNCTIONS_TAIL.len() + MISSING_SCRIPT_TAIL.len() + paths.len(),
    );
    out.push_str(R_REPOS);
    out.push_str(R_FUNCTIONS_TAIL);
    out.push_str(&MISSING_SCRIPT_TAIL.replace("@@PATHS@@", paths));
    out
}

fn build_check_script(paths: &str) -> String {
    CHECK_SCRIPT.replace("@@PATHS@@", paths)
}

// ---------------------------------------------------------------- CLI parsing

/// An `octavo analysis` subcommand answered natively in Rust (`status` stays with `cli_json` for
/// `--json` and with Python for the human-readable report).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// The list of the analyses, for a person.
    Status {
        config: Option<PathBuf>,
        names: Vec<String>,
    },
    Run {
        config: Option<PathBuf>,
        names: Vec<String>,
        force: bool,
        keep_cache: bool,
    },
    MarkFresh {
        config: Option<PathBuf>,
        names: Vec<String>,
    },
    Prose {
        config: Option<PathBuf>,
        names: Vec<String>,
        json: bool,
    },
    Missing {
        config: Option<PathBuf>,
        names: Vec<String>,
        json: bool,
    },
    Install {
        config: Option<PathBuf>,
        names: Vec<String>,
        json: bool,
    },
}

/// Parse arguments after `analysis`. Options may appear before or after the action and names, as
/// Python's argparse allows. Unknown options, `status`, invalid actions, or flag combinations
/// Python treats differently return `None`.
pub fn parse_args(args: &[String]) -> Option<Command> {
    let a = argparse::of("analysis", args)?;
    let config = a.config().map(Path::to_path_buf);
    let (force, keep_cache, json) = (a.has("--force"), a.has("--keep-cache"), a.has("--json"));
    let action = a.positional.first().map_or("status", String::as_str);
    let names = a.positional.get(1..).unwrap_or_default().to_vec();
    match action {
        "status" if !json => Some(Command::Status { config, names }),
        "run" => Some(Command::Run {
            config,
            names,
            force,
            keep_cache,
        }),
        "mark-fresh" if !json => Some(Command::MarkFresh { config, names }),
        "prose" => Some(Command::Prose {
            config,
            names,
            json,
        }),
        "missing" => Some(Command::Missing {
            config,
            names,
            json,
        }),
        "install" => Some(Command::Install {
            config,
            names,
            json,
        }),
        _ => None,
    }
}

// ---------------------------------------------------------------- PATH lookup (`shutil.which`)

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// Find an executable on `PATH` (and `PATHEXT` on Windows), matching `shutil.which`.
pub(crate) fn which(cmd: &str) -> Option<PathBuf> {
    let path_env = env::var_os("PATH");
    let pathext_env = env::var_os("PATHEXT");
    which_in(
        cmd,
        path_env.as_deref(),
        pathext_env.as_deref(),
        cfg!(windows),
        &is_executable_file,
    )
}

fn which_in(
    cmd: &str,
    path_env: Option<&OsStr>,
    pathext_env: Option<&OsStr>,
    windows: bool,
    usable: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if cmd.is_empty() {
        return None;
    }

    let names: Vec<String> = if windows {
        let raw = pathext_env
            .and_then(OsStr::to_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(".COM;.EXE;.BAT;.CMD");
        let exts: Vec<String> = raw
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| {
                if e.starts_with('.') {
                    e.to_string()
                } else {
                    format!(".{e}")
                }
            })
            .collect();
        let lower = cmd.to_ascii_lowercase();
        let mut list = Vec::with_capacity(exts.len() + 1);
        if exts.iter().any(|e| lower.ends_with(&e.to_ascii_lowercase())) {
            list.push(cmd.to_string());
        }
        for e in &exts {
            list.push(format!("{cmd}{e}"));
        }
        list
    } else {
        vec![cmd.to_string()]
    };

    let has_sep = cmd.contains('/') || (windows && cmd.contains('\\'));
    if has_sep {
        for name in &names {
            let p = PathBuf::from(name);
            if usable(&p) {
                return Some(p);
            }
        }
        return None;
    }

    let path_val: OsString = match path_env {
        Some(v) if v.is_empty() => return None,
        Some(v) => v.to_os_string(),
        None => {
            if windows {
                OsString::new()
            } else {
                OsString::from("/bin:/usr/bin")
            }
        }
    };

    let mut dirs: Vec<PathBuf> = Vec::new();
    if windows {
        dirs.push(PathBuf::from("."));
    }
    for d in env::split_paths(&path_val) {
        if d.as_os_str().is_empty() {
            dirs.push(PathBuf::from("."));
        } else {
            dirs.push(d);
        }
    }

    for dir in dirs {
        for name in &names {
            let candidate = dir.join(name);
            if usable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

// ---------------------------------------------------------------- validated config + environment

/// Analysis settings validated up front before any external process runs or any file is written.
pub(crate) struct AnalysisPlan {
    pub(crate) values_dir: PathBuf,
    pub(crate) figure_dir: String,
    pub(crate) table_dir: String,
    value_float_format: String,
    value_thousands_sep: bool,
    pub(crate) analysis_to: Option<String>,
    pub(crate) analysis_args: Vec<String>,
    inputs: HashMap<String, PathBuf>,
    pub(crate) units: Vec<AnalysisUnit>,
}

/// Validate all config entries analysis needs. Returns `Err` only before anything runs or writes.
pub(crate) fn validate_config(cfg: &Config) -> Result<AnalysisPlan, &'static str> {
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or("missing values_dir")?;
    let figure_dir = cfg
        .values
        .get("figure_dir")
        .and_then(Value::as_str)
        .ok_or("missing figure_dir")?
        .to_string();
    let table_dir = cfg
        .values
        .get("table_dir")
        .and_then(Value::as_str)
        .ok_or("missing table_dir")?
        .to_string();
    let value_float_format = cfg
        .values
        .get("value_float_format")
        .and_then(Value::as_str)
        .ok_or("non-string value_float_format")?
        .to_string();
    let value_thousands_sep = cfg
        .values
        .get("value_thousands_sep")
        .is_some_and(py_truthy);

    let analysis_to = match cfg.values.get("analysis_to") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(Value::String(s)) => Some(s.clone()),
        _ => return Err("non-string analysis_to"),
    };

    let analysis_args = match cfg.values.get("analysis_args") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or("non-string analysis_args item")?;
                out.push(s.to_string());
            }
            out
        }
        _ => return Err("non-list analysis_args"),
    };

    let inputs = declared_inputs(cfg)?;
    let units = analysis_units(cfg)?;

    Ok(AnalysisPlan {
        values_dir: PathBuf::from(values_dir),
        figure_dir,
        table_dir,
        value_float_format,
        value_thousands_sep,
        analysis_to,
        analysis_args,
        inputs,
        units,
    })
}

fn venv_python(venv: &Path) -> PathBuf {
    if cfg!(windows) {
        venv.join("Scripts").join("python.exe")
    } else {
        venv.join("bin").join("python")
    }
}

/// Environment variables passed to quarto (`analysis.py::_env` and `inputs.py::env`).
pub(crate) fn child_env(cfg: &Config, plan: &AnalysisPlan) -> Vec<(String, String)> {
    let mut vars = vec![
        ("OCTAVO_ROOT".to_string(), path_str(&cfg.root)),
        ("OCTAVO_VALUES_DIR".to_string(), path_str(&plan.values_dir)),
        ("OCTAVO_FIGURE_DIR".to_string(), plan.figure_dir.clone()),
        ("OCTAVO_TABLE_DIR".to_string(), plan.table_dir.clone()),
    ];
    for (name, path) in &plan.inputs {
        vars.push((input_env_name(name), path_str(path)));
    }
    let py = venv_python(&cfg.root.join(".venv"));
    let quarto_py_set = env::var_os("QUARTO_PYTHON").is_some_and(|v| !v.is_empty());
    if py.exists() && !quarto_py_set {
        vars.push(("QUARTO_PYTHON".to_string(), path_str(&py)));
    }
    vars
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub(crate) fn decode_text(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    if s.contains('\r') {
        s.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        s.into_owned()
    }
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn f64_value(x: f64) -> Value {
    serde_json::Number::from_f64(x)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

// ---------------------------------------------------------------- stamp & value snapshots

fn unit_record(u: &AnalysisUnit) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("newest".into(), f64_value(unit_newest(u)));
    m.insert("hash".into(), Value::String(unit_digest(u)));
    m
}

/// Write the record. A failure is said and reported as `false`: without the record the unit would
/// silently run again next time.
fn write_stamp(values_dir: &Path, stamp: &Map<String, Value>) -> bool {
    let p = values_dir.join(STAMP_NAME);
    let mut text = py_json_dumps_indent(&Value::Object(stamp.clone()));
    text.push('\n');
    match fs::create_dir_all(values_dir).and_then(|()| fs::write(&p, text)) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("{}: {e}", p.display());
            false
        }
    }
}

pub(crate) const SNAPSHOT_NAME: &str = ".values-prev.json";

/// Save the current values before running any analysis.
fn snapshot_values(plan: &AnalysisPlan) {
    let vals = val_loader::load_ordered(&plan.values_dir);
    if vals.is_empty() {
        return;
    }
    let val_cfg = prep_values::Config {
        values_dir: plan.values_dir.clone(),
        value_thousands_sep: plan.value_thousands_sep,
        value_float_format: plan.value_float_format.clone(),
    };
    let mut values_map = Map::with_capacity(vals.len());
    for (k, v) in vals {
        let rendered = prep_values::render(&v, "", &val_cfg);
        let mut entry = Map::new();
        entry.insert("raw".into(), v.value);
        entry.insert("text".into(), Value::String(rendered));
        entry.insert("source".into(), Value::String(v.source));
        values_map.insert(k, Value::Object(entry));
    }
    let mut data = Map::new();
    data.insert(
        "_taken".into(),
        Value::String(chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()),
    );
    data.insert("values".into(), Value::Object(values_map));

    let p = plan.values_dir.join(SNAPSHOT_NAME);
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut text = py_json_dumps_indent(&Value::Object(data));
    text.push('\n');
    let _ = fs::write(p, text);
}

// ---------------------------------------------------------------- R package helpers

static SHARED_OBJECT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(lib[\w+.-]+?\.so[.\d]*): cannot open shared object file").unwrap());
static INSTALLED_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"OCTAVO-(INSTALLED|FAILED):([^\n]*)").unwrap());
static MISSING_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"OCTAVO-MISSING:([^\n]*)").unwrap());

pub(crate) const R_SYSLIBS: &[(&str, &str, &str)] = &[(
    "libglpk.so",
    "libglpk-dev",
    "igraph (quanteda.textplots, tidygraph, …)",
)];

fn syslib_notes(output: &str, lang: &str) -> Vec<String> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let mut names: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for caps in SHARED_OBJECT_RE.captures_iter(output) {
        let so = caps[1].to_string();
        if seen.insert(so.clone()) {
            names.push(so);
        }
    }
    if names.is_empty() {
        return Vec::new();
    }
    let prefix = format!("{}{} ", tr("[analysis]", lang), tr("[note]", lang));
    let mut out = Vec::with_capacity(names.len());
    for so in names {
        let apt = R_SYSLIBS
            .iter()
            .find(|(head, _, _)| so.starts_with(head))
            .map(|(_, pkg, _)| *pkg);
        if let Some(pkg) = apt {
            let cmd = format!("sudo apt install {pkg}");
            out.push(format!(
                "{prefix}{}",
                tr_pairs(
                    "R could not load {lib}, a system library an R package needs. Install it with: {cmd} (octavo setup installs it too)",
                    lang,
                    &[("lib", &so), ("cmd", &cmd)],
                )
            ));
        } else {
            out.push(format!(
                "{prefix}{}",
                tr_pairs(
                    "R could not load {lib}, a system library an R package needs. Install the apt package that has it (apt-file search {lib} names it; the -dev one brings it too)",
                    lang,
                    &[("lib", &so)],
                )
            ));
        }
    }
    out
}

fn installed_lines(out: &str) -> (Vec<String>, Vec<String>) {
    let mut installed = Vec::new();
    let mut failed = Vec::new();
    for caps in INSTALLED_LINE_RE.captures_iter(out) {
        let list: Vec<String> = caps[2].split_whitespace().map(str::to_string).collect();
        if &caps[1] == "INSTALLED" {
            installed = list;
        } else {
            failed = list;
        }
    }
    (installed, failed)
}

pub(crate) struct TempRScript {
    pub(crate) path: PathBuf,
}

impl TempRScript {
    pub(crate) fn create(prefix: &str, contents: &str) -> io::Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = env::temp_dir();
        let pid = std::process::id();
        for _ in 0..64 {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            // Underscore stays within `\w+`, matching how tests mask temp script names.
            let path = dir.join(format!("{prefix}{pid}_{n}.R"));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut f) => {
                    f.write_all(contents.as_bytes())?;
                    return Ok(Self { path });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not create unique temporary R script",
        ))
    }
}

impl Drop for TempRScript {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn format_r_paths(qmds: &[PathBuf]) -> String {
    qmds.iter()
        .map(|q| {
            let resolved = config::py_resolve(q).unwrap_or_else(|_| q.clone());
            let posix = resolved.to_string_lossy().replace('\\', "/");
            format!("\"{}\"", posix.replace('"', "\\\""))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Port of `octavo/envsetup.py::install_missing`. Returns `(installed, failed, last_output)`.
fn install_missing(root: &Path, qmds: &[PathBuf]) -> Option<(Vec<String>, Vec<String>, Vec<String>)> {
    let rscript = which("Rscript")?;
    if !root.join("renv").join("activate.R").exists() {
        return None;
    }
    let paths = format_r_paths(qmds);
    let script = TempRScript::create("octavo-missing-", &build_missing_script(&paths)).ok()?;
    let output = ProcessCommand::new(rscript)
        .arg(&script.path)
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let stdout = decode_text(&output.stdout);
    let stderr = decode_text(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    let last_output: Vec<String> = combined
        .lines()
        .filter(|ln| !py_strip(ln).is_empty())
        .map(str::to_string)
        .collect();
    let (installed, failed) = installed_lines(&stdout);
    Some((installed, failed, last_output))
}

pub(crate) struct TimedOutput {
    pub(crate) code: i32,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

/// Run a child command capturing stdout and stderr concurrently with a timeout, so pipes never
/// deadlock even if the child writes to both streams at once.
pub(crate) fn run_with_timeout(
    mut cmd: ProcessCommand,
    timeout: Duration,
) -> Result<TimedOutput, String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "missing stdout pipe".to_string())?;
    let mut err_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "missing stderr pipe".to_string())?;
    let out_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_pipe.read_to_end(&mut buf);
        buf
    });
    let err_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err_pipe.read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    // Detach pipe readers on timeout: a surviving grandchild may keep pipes open.
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("timed out".to_string());
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(TimedOutput {
        code: status.code().unwrap_or(1),
        stdout,
        stderr,
    })
}

fn missing_packages(root: &Path, qmds: &[PathBuf]) -> Option<Vec<String>> {
    let rscript = which("Rscript")?;
    let paths = format_r_paths(qmds);
    let script = TempRScript::create("octavo-check-", &build_check_script(&paths)).ok()?;
    let mut cmd = ProcessCommand::new(rscript);
    cmd.arg(&script.path).current_dir(root);
    let output = run_with_timeout(cmd, Duration::from_secs(120)).ok()?;
    let stdout = decode_text(&output.stdout);
    let caps = MISSING_LINE_RE.captures(&stdout)?;
    Some(caps[1].split_whitespace().map(str::to_string).collect())
}

// ---------------------------------------------------------------- quarto render + auto-install

fn render(
    cfg: &Config,
    plan: &AnalysisPlan,
    u: &AnalysisUnit,
    report: &mut Vec<String>,
    extra: &[&str],
    lang: &str,
) -> bool {
    let exe = which("quarto").unwrap_or_else(|| PathBuf::from("quarto"));
    let mut cmd = ProcessCommand::new(&exe);
    cmd.arg("render").arg(&u.src);
    if let Some(ref to) = plan.analysis_to {
        cmd.arg("--to").arg(to);
    }
    for a in &plan.analysis_args {
        cmd.arg(a);
    }
    for e in extra {
        cmd.arg(e);
    }
    cmd.current_dir(&cfg.root).stdin(Stdio::null());
    for (k, v) in child_env(cfg, plan) {
        cmd.env(k, v);
    }

    let _ = fs::create_dir_all(&plan.values_dir);
    let t0 = Instant::now();
    // `Command::output()` drains stdout and stderr concurrently, avoiding pipe deadlocks.
    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            report.push(format!(
                "{} {}",
                tr("[analysis]", lang),
                tr_pairs("cannot run it: {why}", lang, &[("why", &e.to_string())])
            ));
            return false;
        }
    };
    let took = t0.elapsed().as_secs_f64();
    let k = analysis_key(cfg, &u.src);
    if !output.status.success() {
        let stdout = decode_text(&output.stdout);
        let stderr = decode_text(&output.stderr);
        let combined = format!("{stdout}{stderr}");
        let lines: Vec<&str> = py_strip(&combined).split('\n').collect();
        let start = lines.len().saturating_sub(25);
        let tail = lines[start..].join("\n");
        report.push(format!(
            "{} {}\n{tail}",
            tr("[analysis]", lang),
            tr_pairs("failed: {unit}", lang, &[("unit", &k)])
        ));
        report.extend(syslib_notes(&combined, lang));
        return false;
    }
    let secs = format!("{took:.1}");
    report.push(format!(
        "{} {}",
        tr("[analysis]", lang),
        tr_pairs("ran {unit} ({secs}s)", lang, &[("unit", &k), ("secs", &secs)])
    ));
    true
}

fn render_installing(
    cfg: &Config,
    plan: &AnalysisPlan,
    u: &AnalysisUnit,
    report: &mut Vec<String>,
    mut on_note: Option<&mut dyn FnMut(&str)>,
    extra: &[&str],
    lang: &str,
) -> bool {
    let mut first = Vec::new();
    if render(cfg, plan, u, &mut first, extra, lang) {
        report.extend(first);
        return true;
    }
    if !qmd_engine(&u.src).split('+').any(|e| e == "r") {
        report.extend(first);
        return false;
    }
    if !cfg.root.join("renv").join("activate.R").exists() {
        report.extend(first);
        report.push(format!(
            "{}{} {}",
            tr("[analysis]", lang),
            tr("[note]", lang),
            tr(
                "this project has no renv yet: octavo env sets it up and installs the R packages the .qmd files use",
                lang,
            )
        ));
        return false;
    }
    let k = analysis_key(cfg, &u.src);
    if let Some(ref mut cb) = on_note {
        let msg = tr_pairs(
            "{unit} failed: looking for R packages it uses that are not installed…",
            lang,
            &[("unit", &k)],
        );
        cb(&msg);
    }
    let Some((installed, failed, last_output)) =
        install_missing(&cfg.root, std::slice::from_ref(&u.src))
    else {
        report.extend(first);
        return false;
    };
    for name in &failed {
        report.push(format!(
            "{}{} {}",
            tr("[analysis]", lang),
            tr("[warning]", lang),
            tr_pairs(
                "could not install the R package {pkg}. Install it into the project yourself, e.g. renv::install(\"{pkg}\") or renv::install(\"user/repo\") for GitHub, then renv::snapshot()",
                lang,
                &[("pkg", name)],
            )
        ));
    }
    if !failed.is_empty() {
        if cfg!(target_os = "linux") {
            report.push(format!(
                "{}{} {}",
                tr("[analysis]", lang),
                tr("[note]", lang),
                tr_pairs(
                    "If the package is on CRAN, compiling it from source probably failed. On Linux, take the ready-made packages from Posit Package Manager (octavo doctor tells how) or install the build tools: {cmd}",
                    lang,
                    &[(
                        "cmd",
                        "sudo apt install build-essential gfortran libglpk-dev libxml2-dev",
                    )],
                )
            ));
        }
        let start = last_output.len().saturating_sub(6);
        let tail = &last_output[start..];
        if !tail.is_empty() {
            report.push(format!(
                "{}{} {}",
                tr("[analysis]", lang),
                tr("[note]", lang),
                tr("the end of what R printed:", lang)
            ));
            for ln in tail {
                let clipped: String = py_strip(ln).chars().take(160).collect();
                report.push(format!("    {clipped}"));
            }
        }
    }
    if installed.is_empty() {
        report.extend(first);
        return false;
    }
    let pkgs = installed.join(", ");
    let slots = slot_map(&[
        ("n", Value::from(installed.len())),
        ("pkgs", Value::String(pkgs.clone())),
        ("unit", Value::String(k.clone())),
    ]);
    report.push(format!(
        "{} {}",
        tr("[analysis]", lang),
        tr_slots(
            "installed the R {n|package|packages} {pkgs} that {unit} uses (recorded in renv.lock), and ran it again",
            lang,
            &slots,
        )
    ));
    if let Some(ref mut cb) = on_note {
        let msg = tr_pairs(
            "installed {pkgs}; running {unit} again…",
            lang,
            &[("pkgs", &pkgs), ("unit", &k)],
        );
        cb(&msg);
    }
    render(cfg, plan, u, report, extra, lang)
}

// ---------------------------------------------------------------- prose-only rebuild + cache

static PROSE_FM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---[ \t]*\n.*?\n---[ \t]*(?:\n|\z)").unwrap());
static CODE_FENCE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\s*(`{3,}|~{3,})\s*(.*)\z").unwrap());
static INLINE_CODE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`(?:\{(?:r|python)\}|r)\s[^`\n]*`").unwrap());
static NO_CACHE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mi)^\s*#\|\s*cache\s*:\s*false\b|^\s*`{3,}\s*\{[^}\n]*cache\s*=\s*(?:FALSE|F)\b")
        .unwrap()
});

fn read_text_lossy(src: &Path) -> String {
    match fs::read(src) {
        Ok(bytes) => decode_text(&bytes),
        Err(_) => String::new(),
    }
}

fn code_parts_str(raw: &str) -> Vec<String> {
    let mut text = raw.replace("\r\n", "\n").replace('\r', "\n");
    if text.starts_with('\u{feff}') {
        text = text.trim_start_matches('\u{feff}').to_string();
    }
    let mut rest = text.as_str();
    let mut parts: Vec<String> = Vec::new();
    if let Some(m) = PROSE_FM_RE.find(rest) {
        parts.push(m.as_str().to_string());
        rest = &rest[m.end()..];
    }
    let mut fence: Option<String> = None;
    let mut run = false;
    let mut chunk: Vec<&str> = Vec::new();
    for line in rest.split('\n') {
        let f = CODE_FENCE_RE.captures(line);
        if let Some(ref open) = fence {
            if let Some(caps) = f
                && caps[1].starts_with(open.as_str())
                && py_strip(&caps[2]).is_empty()
            {
                if run {
                    parts.push(chunk.join("\n"));
                }
                fence = None;
                chunk.clear();
            } else {
                chunk.push(line);
            }
        } else if let Some(caps) = f {
            let info = &caps[2];
            let ib = info.as_bytes();
            run = ib.len() >= 2 && ib[0] == b'{' && ib[1].is_ascii_alphabetic();
            fence = Some(caps[1].to_string());
            chunk.clear();
            chunk.push(line);
        } else {
            for m in INLINE_CODE_RE.find_iter(line) {
                parts.push(m.as_str().to_string());
            }
        }
    }
    parts
}

fn cache_mark(u: &AnalysisUnit) -> Map<String, Value> {
    let joined = code_parts_str(&read_text_lossy(&u.src)).join("\0");
    let code = hex_sha256(joined.as_bytes());
    let mut sorted_deps: Vec<&Path> = u.deps.iter().map(PathBuf::as_path).collect();
    sorted_deps.sort_by_key(|p| path_str(p));
    let deps = digest_paths(&sorted_deps);
    let mut m = Map::new();
    m.insert("code".into(), Value::String(code));
    m.insert("deps".into(), Value::String(deps));
    m
}

fn cache_dir(u: &AnalysisUnit) -> PathBuf {
    let parent = u.src.parent().unwrap_or_else(|| Path::new("."));
    if qmd_engine(&u.src) == "python" {
        parent.join(".jupyter_cache")
    } else {
        parent.join(format!("{}_cache", py_stem(&u.src)))
    }
}

fn can_cache(
    cfg: &Config,
    plan: &AnalysisPlan,
    u: &AnalysisUnit,
    report: &mut Vec<String>,
    lang: &str,
) -> bool {
    if qmd_engine(&u.src) != "python" {
        return true;
    }
    let env_map: HashMap<String, String> = child_env(cfg, plan).into_iter().collect();
    let py: PathBuf = env_map
        .get("QUARTO_PYTHON")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("QUARTO_PYTHON").filter(|v| !v.is_empty()).map(PathBuf::from))
        .or_else(|| which("python3"))
        .unwrap_or_else(|| PathBuf::from("python"));
    let found = ProcessCommand::new(py)
        .args(["-c", "import jupyter_cache"])
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success());
    if !found {
        let k = analysis_key(cfg, &u.src);
        report.push(format!(
            "{}{} {}",
            tr("[analysis]", lang),
            tr("[note]", lang),
            tr_pairs(
                "{unit} ran without keeping its results, because jupyter-cache is not installed: add jupyter-cache to requirements.txt and run octavo env",
                lang,
                &[("unit", &k)],
            )
        ));
    }
    found
}

fn hide_cache(u: &AnalysisUnit) {
    let d = cache_dir(u);
    let gi = d.join(".gitignore");
    if d.is_dir() && !gi.exists() {
        let _ = fs::write(gi, "*\n");
    }
}

fn render_prose(
    cfg: &Config,
    plan: &AnalysisPlan,
    cwd: &Path,
    name: &str,
    lang: &str,
) -> (&'static str, String) {
    let hits = named(cfg, &plan.units, cwd, name);
    if hits.is_empty() || !hits[0].src.is_file() {
        return (
            "skipped",
            tr_pairs("no registered analysis called {name}", lang, &[("name", name)]),
        );
    }
    let u = hits[0];
    let k = analysis_key(cfg, &u.src);
    let mut stamp = read_stamp(cfg);
    let rec = stamp.get(&k).and_then(Value::as_object).cloned().unwrap_or_default();

    if rec.get("hash").and_then(Value::as_str) == Some(unit_digest(u).as_str()) {
        return (
            "skipped",
            tr_pairs("{unit} has not changed", lang, &[("unit", &k)]),
        );
    }
    let mark = rec.get("cache");
    if !mark.is_some_and(py_truthy) || !cache_dir(u).is_dir() {
        return (
            "needs-run",
            tr_pairs(
                "{unit} has no kept results yet: run the analysis once with this setting on, and saving will update the HTML",
                lang,
                &[("unit", &k)],
            ),
        );
    }
    let current_mark = Value::Object(cache_mark(u));
    if mark != Some(&current_mark) {
        return (
            "needs-run",
            tr_pairs(
                "the code or the inputs of {unit} changed: run the analysis to update the HTML",
                lang,
                &[("unit", &k)],
            ),
        );
    }
    if NO_CACHE_RE.is_match(&read_text_lossy(&u.src)) {
        return (
            "needs-run",
            tr_pairs(
                "{unit} has a chunk with cache: false, which would run on every save: run the analysis to update the HTML",
                lang,
                &[("unit", &k)],
            ),
        );
    }
    if which("quarto").is_none() {
        let dir_name = plan
            .values_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return (
            "skipped",
            tr_pairs(
                "no quarto, so {units} cannot be run. The numbers in {dir}/ may be stale (octavo doctor says how to install it)",
                lang,
                &[("units", &k), ("dir", &dir_name)],
            ),
        );
    }

    let values_path = plan.values_dir.join(format!("{}.json", py_stem(&u.src)));
    let before = if values_path.is_file() {
        fs::read(&values_path).ok()
    } else {
        None
    };
    let mut report = Vec::new();
    if !render(cfg, plan, u, &mut report, &["--cache"], lang) {
        return ("failed", report.join("\n"));
    }
    let after = if values_path.is_file() {
        fs::read(&values_path).ok()
    } else {
        None
    };
    if after != before {
        match before {
            None => {
                let _ = fs::remove_file(&values_path);
            }
            Some(bytes) => {
                let _ = fs::write(&values_path, bytes);
            }
        }
        return (
            "rendered",
            tr_pairs(
                "{unit}: a chunk ran although its code did not change. Its values were not kept: run the analysis",
                lang,
                &[("unit", &k)],
            ),
        );
    }

    // Preserve unknown keys and existing key order in `rec`, updating `newest` and `hash`.
    let mut updated = rec;
    for (rk, rv) in unit_record(u) {
        updated.insert(rk, rv);
    }
    stamp.insert(k.clone(), Value::Object(updated));
    if !write_stamp(&plan.values_dir, &stamp) {
        return ("failed", plan.values_dir.join(STAMP_NAME).display().to_string());
    }
    (
        "rendered",
        tr_pairs(
            "{unit}: updated the HTML without running the code",
            lang,
            &[("unit", &k)],
        ),
    )
}

// ---------------------------------------------------------------- unit selection (`_named`, `pick`)

fn named<'a>(
    cfg: &Config,
    units: &'a [AnalysisUnit],
    cwd: &Path,
    name: &str,
) -> Vec<&'a AnalysisUnit> {
    let want = name.replace('\\', "/");
    let want_path = Path::new(&want);
    let abs = if want_path.is_absolute() {
        want_path.to_path_buf()
    } else {
        cwd.join(want_path)
    };
    let want_resolved = config::py_resolve(&abs).ok();
    units
        .iter()
        .filter(|u| {
            let k = analysis_key(cfg, &u.src);
            let fname = u
                .src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let stem = py_stem(&u.src);
            want == k
                || want == fname
                || want == stem
                || want_resolved.as_ref().is_some_and(|r| r == &u.src)
        })
        .collect()
}

fn pick<'a>(
    cfg: &Config,
    units: &'a [AnalysisUnit],
    cwd: &Path,
    names: &[String],
    lang: &str,
) -> Result<Vec<&'a AnalysisUnit>, String> {
    let mut out: Vec<&'a AnalysisUnit> = Vec::new();
    let mut seen: HashSet<&Path> = HashSet::new();
    for n in names {
        let hits = named(cfg, units, cwd, n);
        if hits.is_empty() {
            let reg: Vec<String> = units.iter().map(|u| analysis_key(cfg, &u.src)).collect();
            let reg_names = if reg.is_empty() {
                tr("(none)", lang).to_string()
            } else {
                reg.join(", ")
            };
            let msg = format!(
                "{}\n  {}",
                tr_pairs("no registered analysis called {name}", lang, &[("name", n)]),
                tr_pairs("registered: {names}", lang, &[("names", &reg_names)])
            );
            return Err(msg);
        }
        for u in hits {
            if seen.insert(u.src.as_path()) {
                out.push(u);
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- run / mark-fresh / packages

struct RunOutcome {
    ran: usize,
    ok: bool,
    report: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
fn run_units(
    cfg: &Config,
    plan: &AnalysisPlan,
    cwd: &Path,
    mut force: bool,
    keep_cache: bool,
    names: Option<&[String]>,
    auto: bool,
    lang: &str,
    mut on_start: Option<&mut dyn FnMut(&str)>,
    mut on_note: Option<&mut dyn FnMut(&str)>,
) -> Result<RunOutcome, String> {
    let mut report = Vec::new();
    if plan.units.is_empty() {
        return Ok(RunOutcome {
            ran: 0,
            ok: true,
            report,
        });
    }
    let chosen: Option<HashSet<PathBuf>> = match names {
        Some(ns) if !ns.is_empty() => {
            let picked = pick(cfg, &plan.units, cwd, ns, lang)?;
            force = true;
            Some(picked.into_iter().map(|u| u.src.clone()).collect())
        }
        _ => None,
    };

    for u in &plan.units {
        if !u.src.is_file() {
            let k = analysis_key(cfg, &u.src);
            report.push(format!(
                "{}{} {}",
                tr("[analysis]", lang),
                tr("[warning]", lang),
                tr_pairs("not found: {unit}", lang, &[("unit", &k)])
            ));
        }
    }
    let mut us: Vec<&AnalysisUnit> = plan.units.iter().filter(|u| u.src.is_file()).collect();
    if us.is_empty() {
        return Ok(RunOutcome {
            ran: 0,
            ok: true,
            report,
        });
    }

    // Drop records for unregistered units while preserving key order.
    let valid_keys: HashSet<String> = us.iter().map(|u| analysis_key(cfg, &u.src)).collect();
    let mut stamp: Map<String, Value> = read_stamp(cfg)
        .into_iter()
        .filter(|(k, _)| valid_keys.contains(k))
        .collect();

    if auto {
        for u in &us {
            if u.manual && is_stale(cfg, u, &stamp) {
                let k = analysis_key(cfg, &u.src);
                report.push(format!(
                    "{}{} {}",
                    tr("[analysis]", lang),
                    tr("[note]", lang),
                    tr_pairs(
                        "{unit} is stale but runs only when asked (manual) — octavo analysis run {unit}",
                        lang,
                        &[("unit", &k)],
                    )
                ));
            }
        }
        us.retain(|u| !u.manual);
        if us.is_empty() {
            return Ok(RunOutcome {
                ran: 0,
                ok: true,
                report,
            });
        }
    }
    if let Some(ref picked) = chosen {
        us.retain(|u| picked.contains(&u.src));
    }

    let todo: Vec<&AnalysisUnit> = if force {
        us.clone()
    } else {
        us.iter().copied().filter(|u| is_stale(cfg, u, &stamp)).collect()
    };
    if todo.is_empty() {
        let slots = slot_map(&[("n", Value::from(us.len()))]);
        report.push(format!(
            "{} {}",
            tr("[analysis]", lang),
            tr_slots(
                "{n|the one is|all # are} up to date (not running {n|it|them})",
                lang,
                &slots,
            )
        ));
        return Ok(RunOutcome {
            ran: 0,
            ok: true,
            report,
        });
    }

    if which("quarto").is_none() {
        let sep = if lang == "ja" { "、" } else { ", " };
        let units_str = todo
            .iter()
            .map(|u| analysis_key(cfg, &u.src))
            .collect::<Vec<_>>()
            .join(sep);
        let dir_name = plan
            .values_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        report.push(format!(
            "{}{} {}",
            tr("[analysis]", lang),
            tr("[warning]", lang),
            tr_pairs(
                "no quarto, so {units} cannot be run. The numbers in {dir}/ may be stale (octavo doctor says how to install it)",
                lang,
                &[("units", &units_str), ("dir", &dir_name)],
            )
        ));
        return Ok(RunOutcome {
            ran: 0,
            ok: true,
            report,
        });
    }

    snapshot_values(plan);
    let mut ok = true;
    let mut ran = 0usize;
    // Re-check staleness in order: an earlier unit can write files a later unit depends on.
    for u in us {
        if !(force || is_stale(cfg, u, &stamp)) {
            continue;
        }
        ran += 1;
        let k = analysis_key(cfg, &u.src);
        if let Some(ref mut cb) = on_start {
            cb(&k);
        }
        let mark = if keep_cache && can_cache(cfg, plan, u, &mut report, lang) {
            Some(cache_mark(u))
        } else {
            None
        };
        let extra: &[&str] = if mark.is_some() {
            &["--cache-refresh"]
        } else {
            &[]
        };
        if render_installing(
            cfg,
            plan,
            u,
            &mut report,
            on_note.as_mut().map(|cb| &mut **cb as &mut dyn FnMut(&str)),
            extra,
            lang,
        ) {
            let mut rec = unit_record(u);
            rec.insert("rendered_at".into(), f64_value(now_secs()));
            if let Some(m) = mark {
                rec.insert("cache".into(), Value::Object(m));
                hide_cache(u);
            }
            stamp.insert(k, Value::Object(rec));
            ok &= write_stamp(&plan.values_dir, &stamp);
        } else {
            ok = false;
        }
    }
    Ok(RunOutcome { ran, ok, report })
}

fn run_packages(
    cfg: &Config,
    cwd: &Path,
    action: &str,
    names: &[String],
    as_json: bool,
    lang: &str,
) -> ExitCode {
    if names.is_empty() {
        eprintln!(
            "{}",
            tr_pairs(
                "name the .qmd: octavo analysis {action} <qmd>",
                lang,
                &[("action", action)],
            )
        );
        return ExitCode::from(1);
    }
    let qmds: Vec<PathBuf> = names
        .iter()
        .map(|n| {
            let p = Path::new(n);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                cwd.join(p)
            }
        })
        .collect();
    let renv = cfg.root.join("renv").join("activate.R").exists();

    if action == "missing" {
        let got = missing_packages(&cfg.root, &qmds);
        if as_json {
            let mut obj = Map::new();
            obj.insert("ok".into(), Value::Bool(got.is_some()));
            obj.insert("renv".into(), Value::Bool(renv));
            obj.insert(
                "missing".into(),
                Value::Array(
                    got.clone()
                        .unwrap_or_default()
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                ),
            );
            println!("{}", py_json_dumps(&Value::Object(obj)));
        } else if let Some(ref pkgs) = got {
            if !pkgs.is_empty() {
                println!(
                    "{}",
                    tr_pairs("not installed: {pkgs}", lang, &[("pkgs", &pkgs.join(", "))])
                );
            } else {
                println!("{}", tr("every R package it uses is installed", lang));
            }
        } else {
            eprintln!("{}", tr("could not check (is R installed?)", lang));
        }
        return if got.is_some() {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
    }

    if !renv {
        let msg = tr(
            "this project has no renv yet: run octavo env first (it installs what the .qmd use)",
            lang,
        );
        if as_json {
            let mut obj = Map::new();
            obj.insert("ok".into(), Value::Bool(false));
            obj.insert("error".into(), Value::String(msg.to_string()));
            println!("{}", py_json_dumps(&Value::Object(obj)));
        } else {
            eprintln!("{msg}");
        }
        return ExitCode::from(1);
    }

    let got = install_missing(&cfg.root, &qmds);
    let (installed, failed) = match &got {
        Some((ins, fail, _)) => (ins.clone(), fail.clone()),
        None => (Vec::new(), Vec::new()),
    };
    let ok = got.is_some() && failed.is_empty();
    if as_json {
        let mut obj = Map::new();
        obj.insert("ok".into(), Value::Bool(ok));
        obj.insert(
            "installed".into(),
            Value::Array(installed.into_iter().map(Value::String).collect()),
        );
        obj.insert(
            "failed".into(),
            Value::Array(failed.into_iter().map(Value::String).collect()),
        );
        println!("{}", py_json_dumps(&Value::Object(obj)));
    } else {
        if !installed.is_empty() {
            println!(
                "{}",
                tr_pairs(
                    "installed {pkgs} (recorded in renv.lock)",
                    lang,
                    &[("pkgs", &installed.join(", "))],
                )
            );
        }
        for p in &failed {
            eprintln!(
                "{}",
                tr_pairs(
                    "could not install the R package {pkg}. Install it into the project yourself, e.g. renv::install(\"{pkg}\") or renv::install(\"user/repo\") for GitHub, then renv::snapshot()",
                    lang,
                    &[("pkg", p)],
                )
            );
        }
        if installed.is_empty() && failed.is_empty() {
            println!("{}", tr("every R package it uses is installed", lang));
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// The analyses, whether each is up to date, and what they read and wrote (`cli.cmd_analysis`).
fn status(cfg: &Config, names: &[String], lang: &str) -> Result<ExitCode, &'static str> {
    let units = analysis_units(cfg)?;
    if units.is_empty() {
        print_no_analysis(cfg, lang);
        return Ok(ExitCode::SUCCESS);
    }
    if !names.is_empty() {
        let names = names.join(" ");
        eprintln!("{}", tr_pairs("name a .qmd only with run: octavo analysis run {names}", lang, &[("names", &names)]));
        return Ok(ExitCode::from(1));
    }
    let count = |n: usize| slot_map(&[("n", Value::from(n))]);
    let warning = tr("[warning]", lang);
    let values_dir = cfg.values.get("values_dir").and_then(Value::as_str).ok_or("missing values_dir")?;
    let mut out = String::new();
    let mut line = |s: String| {
        out.push_str(&s);
        out.push('\n');
    };
    let quarto = cli_json::quarto_version();
    line(format!("quarto: {}", quarto.as_deref().unwrap_or(tr("not found (see octavo doctor)", lang))));
    line(tr_pairs("results go in: {path}", lang, &[("path", values_dir)]) + "\n");
    let stamp = read_stamp(cfg);
    let (mut stale, mut manual_stale) = (0, 0);
    for u in &units {
        let mut mark = if !u.src.is_file() {
            tr("gone", lang)
        } else if is_stale(cfg, u, &stamp) {
            *(if u.manual { &mut manual_stale } else { &mut stale }) += 1;
            tr("stale", lang)
        } else {
            tr("fresh", lang)
        }
        .to_string();
        if u.manual {
            mark = format!("{mark} · {}", tr("manual", lang));
        }
        let deps = match u.deps.len() {
            0 => String::new(),
            n => format!("  {}", tr_slots("({n} watched {n|input|inputs})", lang, &count(n))),
        };
        line(format!("  [{mark}] {}{deps}", analysis_key(cfg, &u.src)));
        for (dep, why) in &u.unmatched {
            line(format!("      {warning} {}", crate::audit::unmatched_note(dep, why, lang)));
        }
    }
    let inputs = crate::inputs::declared(cfg)?;
    if !inputs.is_empty() {
        line(format!("\n{}", tr("inputs:", lang)));
    }
    for i in &inputs {
        let place = format!("  {}: {}", i.name, i.path.display());
        if !i.path.is_dir() {
            let text = "no such folder (set {env}, or fix inputs in octavo.toml)";
            let env = cli_json::input_env_name(&i.name);
            line(format!("{place}  {warning} {}", tr_pairs(text, lang, &[("env", &env)])));
            continue;
        }
        line(place);
        for k in crate::inputs::upstream_stale(&i.path)? {
            let text = "{unit} there has changed since it last ran (run it in that project; octavo does not run it from here)";
            let unit = k.as_str().unwrap_or_default();
            line(format!("      {} {}", tr("[note]", lang), tr_pairs(text, lang, &[("unit", unit)])));
        }
    }
    let dir = Path::new(values_dir);
    let loaded = crate::values::load_ordered_strict(dir).map_err(|()| "unreadable or invalid values JSON")?;
    for w in &loaded.warnings {
        line(format!("  {}", cli_json::render_values_warning(w, lang)));
    }
    let slots = slot_map(&[
        ("values", Value::from(loaded.values.len())),
        ("files", Value::from(crate::values::files(dir).len())),
    ]);
    line(format!("\n{}", tr_slots("{values} {values|value|values} in {files} {files|file|files}", lang, &slots)));
    let orphans = cli_json::orphan_results(cfg, dir)?;
    if !orphans.is_empty() {
        line(format!("\n{}", tr("value files with no matching .qmd:", lang)));
        for name in &orphans {
            line(format!("  {name}"));
        }
        let text = "if you deleted or renamed the .qmd, delete this too (stale numbers keep reaching the text). If you wrote it by hand, leave it";
        line(format!("  -> {}", tr(text, lang)));
    }
    if stale > 0 {
        let text = "{n} {n|is|are} stale. Run {n|it|them} with octavo analysis run (octavo build runs {n|it|them} too)";
        line(format!("\n{}", tr_slots(text, lang, &count(stale))));
    }
    if manual_stale > 0 {
        let text = "{n} manual {n|one is|ones are} stale. octavo build does not run {n|it|them}: run {n|it|them} with octavo analysis run";
        line(format!("{}{}", if stale > 0 { "" } else { "\n" }, tr_slots(text, lang, &count(manual_stale))));
    }
    print!("{out}");
    Ok(ExitCode::SUCCESS)
}

fn print_no_analysis(cfg: &Config, lang: &str) {
    if cfg.values.get("analysis").is_some_and(py_truthy) {
        println!(
            "{}",
            tr_pairs(
                "no analysis yet. Add one with: {cmd}",
                lang,
                &[("cmd", "octavo new analysis <name>")],
            )
        );
    } else {
        println!(
            "{}\n    [[analysis]]\n    src = \"analysis/*.qmd\"",
            tr("no analysis is registered. Write this in octavo.toml:", lang)
        );
    }
}

// ---------------------------------------------------------------- public entry points

/// Execute a parsed `octavo analysis` command. Returns `Err(reason)` only before anything is run
/// or written, so nothing is half done.
pub fn run(cmd: &Command) -> Result<ExitCode, &'static str> {
    let lang = i18n::language();
    let cwd = env::current_dir().map_err(|_| "cannot read current working directory")?;

    match cmd {
        Command::Status { config, names } => {
            let cfg = config::load(config.as_deref()).map_err(|_| "config::load refused")?;
            status(&cfg, names, lang)
        }
        Command::Missing {
            config,
            names,
            json,
        } => {
            let cfg = config::load(config.as_deref()).map_err(|_| "config::load refused")?;
            Ok(run_packages(&cfg, &cwd, "missing", names, *json, lang))
        }
        Command::Install {
            config,
            names,
            json,
        } => {
            let cfg = config::load(config.as_deref()).map_err(|_| "config::load refused")?;
            Ok(run_packages(&cfg, &cwd, "install", names, *json, lang))
        }
        Command::Prose {
            config,
            names,
            json,
        } => {
            let cfg = config::load(config.as_deref()).map_err(|_| "config::load refused")?;
            let plan = validate_config(&cfg)?;
            if names.len() != 1 {
                eprintln!("{}", tr("name one .qmd: octavo analysis prose <qmd>", lang));
                return Ok(ExitCode::from(1));
            }
            let (status, message) = render_prose(&cfg, &plan, &cwd, &names[0], lang);
            if *json {
                let mut obj = Map::new();
                obj.insert("status".into(), Value::String(status.to_string()));
                obj.insert("message".into(), Value::String(message));
                println!("{}", py_json_dumps(&Value::Object(obj)));
            } else {
                println!("{message}");
            }
            Ok(if status == "failed" {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            })
        }
        Command::MarkFresh { config, names } => {
            let cfg = config::load(config.as_deref()).map_err(|_| "config::load refused")?;
            let plan = validate_config(&cfg)?;
            if plan.units.is_empty() {
                print_no_analysis(&cfg, lang);
                return Ok(ExitCode::SUCCESS);
            }
            if names.is_empty() {
                eprintln!(
                    "{}",
                    tr(
                        "name the .qmd to record as up to date: octavo analysis mark-fresh <qmd>",
                        lang,
                    )
                );
                return Ok(ExitCode::from(1));
            }
            let chosen = match pick(&cfg, &plan.units, &cwd, names, lang) {
                Ok(c) => c,
                Err(msg) => {
                    eprintln!("{msg}");
                    return Ok(ExitCode::from(1));
                }
            };
            let mut stamp = read_stamp(&cfg);
            let mut report = Vec::with_capacity(chosen.len());
            for u in chosen {
                let k = analysis_key(&cfg, &u.src);
                let old_rendered_at = stamp
                    .get(&k)
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("rendered_at"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let mut rec = unit_record(u);
                rec.insert("rendered_at".into(), old_rendered_at);
                rec.insert("marked_at".into(), f64_value(now_secs()));
                stamp.insert(k.clone(), Value::Object(rec));
                report.push(format!(
                    "{} {}",
                    tr("[analysis]", lang),
                    tr_pairs("recorded as up to date (not run): {unit}", lang, &[("unit", &k)])
                ));
            }
            if !write_stamp(&plan.values_dir, &stamp) {
                return Ok(ExitCode::from(1));
            }
            for line in report {
                println!("  {line}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Run {
            config,
            names,
            force,
            keep_cache,
        } => {
            let cfg = config::load(config.as_deref()).map_err(|_| "config::load refused")?;
            let plan = validate_config(&cfg)?;
            if plan.units.is_empty() {
                print_no_analysis(&cfg, lang);
                return Ok(ExitCode::SUCCESS);
            }
            let mut on_start = |unit: &str| {
                // Flush before quarto starts so the editor extension shows progress live.
                println!("  {}", tr_pairs("running {unit}…", lang, &[("unit", unit)]));
                let _ = io::stdout().flush();
            };
            let mut on_note = |msg: &str| {
                println!("  {msg}");
                let _ = io::stdout().flush();
            };
            let outcome = match run_units(
                &cfg,
                &plan,
                &cwd,
                *force,
                *keep_cache,
                if names.is_empty() { None } else { Some(names.as_slice()) },
                false,
                lang,
                Some(&mut on_start),
                Some(&mut on_note),
            ) {
                Ok(o) => o,
                Err(msg) => {
                    eprintln!("{msg}");
                    return Ok(ExitCode::from(1));
                }
            };
            for line in outcome.report {
                println!("  {line}");
            }
            Ok(if outcome.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            })
        }
    }
}

/// Run stale (or forced) analysis units quietly before `octavo build --json`, matching
/// `cli.py::run_analysis(..., quiet=True)`.
///
/// Returns `Ok(ran_count)` on success (including nothing to run or no quarto), or
/// `Err(stderr_text)` if an analysis failed (never hand off after failure).
pub(crate) fn run_for_build(
    cfg: &Config,
    plan: &AnalysisPlan,
    cwd: &Path,
    force: bool,
    lang: &str,
) -> Result<usize, String> {
    if !cfg.values.get("analysis").is_some_and(py_truthy) {
        return Ok(0);
    }
    if !cfg.values.get("analysis_auto").is_some_and(py_truthy) && !force {
        return Ok(0);
    }
    let outcome = run_units(cfg, plan, cwd, force, false, None, true, lang, None, None)
        .expect("run_units without names never fails pick");
    if !outcome.ok {
        return Err(build_stops(lang));
    }
    Ok(outcome.ran)
}

fn build_stops(lang: &str) -> String {
    format!(
        "\n{}\n  {}\n",
        tr(
            "the analysis failed. Building around stale numbers would contradict the text, so this stops here.",
            lang,
        ),
        tr(
            "Fix it, then octavo build. To build with assets/values/ as it is: octavo build --no-analysis",
            lang,
        ),
    )
}

/// `cli.py::run_analysis` before a build a person looks at: what is stale (`force`: everything) is run,
/// and said. How many ran; None: one failed, and there is to be no build.
pub(crate) fn run_and_say(cfg: &Config, plan: &AnalysisPlan, cwd: &Path, force: bool, lang: &str) -> Option<usize> {
    let mut on_note = |msg: &str| eprintln!("  {msg}");
    let outcome = run_units(cfg, plan, cwd, force, false, None, true, lang, None, Some(&mut on_note))
        .expect("run_units without names never fails pick");
    if !outcome.report.is_empty() {
        println!("{}", crate::handmade::rule(tr("Analysis", lang)));
        for line in &outcome.report {
            println!("  {line}");
        }
        let _ = io::stdout().flush();
    }
    if !outcome.ok {
        eprint!("{}", build_stops(lang));
        return None;
    }
    Some(outcome.ran)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_args_accepts_flags_before_or_after_names_and_rejects_unknowns() {
        assert_eq!(parse_args(&v(&[])), Some(Command::Status { config: None, names: vec![] }));
        assert_eq!(parse_args(&v(&["status", "--json"])), None);
        assert_eq!(parse_args(&v(&["bogus"])), None);
        assert_eq!(parse_args(&v(&["run", "--unknown"])), None);
        assert_eq!(parse_args(&v(&["mark-fresh", "a", "--json"])), None);
        assert_eq!(parse_args(&v(&["install", "--config"])), None);
        // as argparse: the names stand together
        assert_eq!(parse_args(&v(&["run", "a.qmd", "--force", "b"])), None);

        assert_eq!(
            parse_args(&v(&["--force", "-c", "sub", "run", "a.qmd", "b", "--keep-cache"])),
            Some(Command::Run {
                config: Some(PathBuf::from("sub")),
                names: vec!["a.qmd".into(), "b".into()],
                force: true,
                keep_cache: true,
            })
        );
        assert_eq!(
            parse_args(&v(&["--json", "prose", "a.qmd", "--config=proj"])),
            Some(Command::Prose {
                config: Some(PathBuf::from("proj")),
                names: vec!["a.qmd".into()],
                json: true,
            })
        );
        assert_eq!(
            parse_args(&v(&["missing", "a.qmd", "--json"])),
            Some(Command::Missing {
                config: None,
                names: vec!["a.qmd".into()],
                json: true,
            })
        );
        assert_eq!(
            parse_args(&v(&["install"])),
            Some(Command::Install {
                config: None,
                names: vec![],
                json: false,
            })
        );
        assert_eq!(
            parse_args(&v(&["mark-fresh", "m"])),
            Some(Command::MarkFresh {
                config: None,
                names: vec!["m".into()],
            })
        );
    }

    #[test]
    fn which_in_finds_unix_and_windows_pathext_executables() {
        let unix_files: HashSet<PathBuf> = [PathBuf::from("/tools/quarto")].into_iter().collect();
        // PATH's separator is the machine's the test runs on (`;` on Windows)
        let path_unix = env::join_paths([Path::new("/empty"), Path::new("/tools")]).unwrap();
        assert_eq!(
            which_in("quarto", Some(&path_unix), None, false, &|p| unix_files.contains(p)),
            Some(PathBuf::from("/tools/quarto"))
        );
        assert_eq!(
            which_in("quarto", Some(OsStr::new("")), None, false, &|p| unix_files.contains(p)),
            None
        );

        let win_files: HashSet<PathBuf> = [
            PathBuf::from("/bin/quarto.cmd"),
            PathBuf::from("/bin/Rscript.EXE"),
        ]
        .into_iter()
        .collect();
        let path_win = env::join_paths([Path::new("/none"), Path::new("/bin")]).unwrap();
        let pathext = OsStr::new(".EXE;.CMD;.BAT");
        // Windows does not tell cases apart; compared as paths, `/` and `\` are the same there too
        let there = |p: &Path| {
            let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
            win_files.iter().any(|f| lower(f) == lower(p))
        };
        assert_eq!(
            which_in("quarto", Some(&path_win), Some(pathext), true, &there),
            Some(PathBuf::from("/bin/quarto.CMD"))
        );
        assert_eq!(
            which_in("Rscript", Some(&path_win), Some(pathext), true, &there),
            Some(PathBuf::from("/bin/Rscript.EXE"))
        );
    }

    #[test]
    fn code_parts_extracts_frontmatter_executable_chunks_and_inline_code() {
        let doc = "\u{feff}---\ntitle: Test\n---\n\n\
                   Prose with `r x + 1` and `{python} y` and `plain`.\n\n\
                   ```r\nnot run\n```\n\n\
                   ```{r}\nrun_me <- 1\n```\n";
        let parts = code_parts_str(doc);
        assert_eq!(
            parts,
            vec![
                "---\ntitle: Test\n---\n",
                "`r x + 1`",
                "`{python} y`",
                "```{r}\nrun_me <- 1",
            ]
        );
    }

    #[test]
    fn installed_lines_handles_progress_prefix_and_multiple_packages() {
        let out = "progress \nOCTAVO-INSTALLED: pkgA pkgB \nOCTAVO-FAILED: pkgC\n";
        assert_eq!(
            installed_lines(out),
            (vec!["pkgA".into(), "pkgB".into()], vec!["pkgC".into()])
        );
        let ansi = "\x1b[?25l  (0/1) Downloading\x1b[?25h\nOCTAVO-INSTALLED: a b \nOCTAVO-FAILED: c \n";
        assert_eq!(
            installed_lines(ansi),
            (vec!["a".into(), "b".into()], vec!["c".into()])
        );
        assert_eq!(
            installed_lines("\x1b[?25hOCTAVO-INSTALLED: a\n"),
            (vec!["a".into()], Vec::<String>::new())
        );
        assert_eq!(
            installed_lines("nothing here"),
            (Vec::<String>::new(), Vec::<String>::new())
        );
    }

    #[test]
    fn r_script_templates_substitute_paths_cleanly() {
        let missing = build_missing_script("\"/a/b.qmd\"");
        assert!(missing.starts_with("\noctavo_repos <- function() {"));
        assert!(missing.contains("octavo_missing(c(\"/a/b.qmd\"))"));
        assert!(missing.ends_with("if (length(ok)) renv::snapshot(prompt = FALSE)\n"));

        let check = build_check_script("\"/a/b.qmd\"");
        assert!(check.starts_with("\ndeps <- tryCatch("));
        assert!(check.contains("renv::dependencies(c(\"/a/b.qmd\")"));
        assert!(check.contains("OCTAVO-MISSING:"));
    }

    #[test]
    fn py_json_dumps_indent_matches_python_format() {
        let mut inner = Map::new();
        inner.insert("raw".into(), f64_value(1523.0));
        inner.insert("e".into(), f64_value(1e-7));
        inner.insert("empty".into(), Value::Object(Map::new()));
        inner.insert("名".into(), Value::String("字".into()));
        let mut root = Map::new();
        root.insert("values".into(), Value::Object(inner));
        assert_eq!(
            py_json_dumps_indent(&Value::Object(root)),
            "{\n \"values\": {\n  \"raw\": 1523.0,\n  \"e\": 1e-07,\n  \"empty\": {},\n  \"名\": \"字\"\n }\n}"
        );
    }

    #[test]
    fn setup_sh_installs_every_r_syslib() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let text = fs::read_to_string(repo.join("setup.sh")).unwrap();
        let start = text.find("RPKGS=(r-base r-base-dev)").expect("RPKGS loop");
        let after = &text[start..];
        let end = after.find("done").expect("done");
        let block = &after[..end];
        for &(_, apt, _) in R_SYSLIBS {
            assert!(block.contains(apt), "setup.sh missing {apt}");
        }
    }

    #[test]
    fn syslib_notes_names_the_apt_package() {
        let out = "Error: package or namespace load failed for 'quanteda.textplots':\n\
                   .onLoad failed in loadNamespace() for 'igraph', details:\n\
                   unable to load shared object '/x/igraph/libs/igraph.so':\n\
                   libglpk.so.40: cannot open shared object file: No such file or directory\n";
        let notes = syslib_notes(out, "en");
        if cfg!(target_os = "linux") {
            assert_eq!(notes.len(), 1);
            assert!(notes[0].contains("sudo apt install libglpk-dev"), "{}", notes[0]);
            let other = syslib_notes("libfoo.so.3: cannot open shared object file", "en");
            assert_eq!(other.len(), 1);
            assert!(other[0].contains("apt-file search libfoo.so.3"), "{}", other[0]);
            assert!(syslib_notes("Error: object x not found", "en").is_empty());
        } else {
            assert!(notes.is_empty());
        }
    }

    #[test]
    fn child_env_uses_project_venv_when_present() {
        let dir = env::temp_dir().join(format!("octavo-analysis-venv-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("octavo.toml"), "lang = \"en\"\n").unwrap();
        let cfg = config::load(Some(&dir.join("octavo.toml"))).unwrap();
        let plan = validate_config(&cfg).unwrap();
        let find_qp = |vars: &[(String, String)]| {
            vars.iter().find(|(k, _)| k == "QUARTO_PYTHON").map(|(_, v)| v.clone())
        };
        assert!(find_qp(&child_env(&cfg, &plan)).is_none());

        let py = venv_python(&cfg.root.join(".venv"));
        fs::create_dir_all(py.parent().unwrap()).unwrap();
        fs::write(&py, "").unwrap();
        if env::var_os("QUARTO_PYTHON").is_none_or(|v| v.is_empty()) {
            let got = find_qp(&child_env(&cfg, &plan)).expect("QUARTO_PYTHON set");
            assert_eq!(PathBuf::from(got).canonicalize().unwrap(), py.canonicalize().unwrap());
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
