//! Data of other projects and folders, declared under a name (`inputs` in octavo.toml): port of
//! `octavo/inputs.py`. Read only: nothing here writes into an input or runs its analysis.

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use crate::analysis::{run_with_timeout, which};
use crate::cli_json::{
    analysis_key, analysis_units, input_env_name, is_stale, py_json_dumps, read_stamp, slot_map, tr, tr_pairs,
};
use crate::config::{self, Config, py_resolve};
use crate::prepare::preprocess::py_strip;

static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[A-Za-z][A-Za-z0-9_-]+\z").unwrap());

#[derive(Clone)]
pub struct Input {
    pub name: String,
    /// The place as the settings give it.
    pub declared: String,
    /// The place looked at.
    pub path: PathBuf,
    /// Moved by `OCTAVO_INPUT_<NAME>`.
    pub from_env: bool,
}

/// `~` and `~/…` as `os.path.expanduser`; `~name` is refused.
pub fn expand_user(p: &str) -> Result<PathBuf, &'static str> {
    let Some(rest) = p.strip_prefix('~') else {
        return Ok(PathBuf::from(p));
    };
    if !(rest.is_empty() || rest.starts_with('/') || (cfg!(windows) && rest.starts_with('\\'))) {
        return Err("~name in a path");
    }
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = env::var(var).ok().filter(|h| !h.is_empty()).ok_or("no home folder")?;
    let home = home.trim_end_matches('/');
    Ok(PathBuf::from(if home.is_empty() && rest.is_empty() { "/".to_string() } else { format!("{home}{rest}") }))
}

/// The inputs in the order they are written; badly written ones are left out (`octavo check` says so).
pub fn declared(cfg: &Config) -> Result<Vec<Input>, &'static str> {
    let mut out = Vec::new();
    let Some(raw) = cfg.values.get("inputs").and_then(Value::as_object) else {
        return Ok(out);
    };
    for (name, place) in raw {
        let Some(place) = place.as_str().filter(|s| NAME.is_match(name) && !py_strip(s).is_empty()) else {
            continue;
        };
        let from_env = env::var(input_env_name(name)).unwrap_or_default();
        let from_env = py_strip(&from_env);
        let mut p = expand_user(if from_env.is_empty() { place } else { from_env })?;
        if !p.is_absolute() {
            p = cfg.root.join(p);
        }
        // a copy inside the project (a replication package) is used before the place in the settings
        let packed = cfg.root.join("inputs").join(name);
        if from_env.is_empty() && packed.is_dir() {
            p = packed;
        }
        out.push(Input {
            name: name.clone(),
            declared: place.to_string(),
            path: py_resolve(&p).map_err(|_| "cannot resolve input path")?,
            from_env: !from_env.is_empty(),
        });
    }
    Ok(out)
}

/// `commit` and `modified`, if the folder is in a git repository.
pub fn commit(path: &Path) -> Map<String, Value> {
    let none = Map::new();
    let Some(git) = which("git") else {
        return none;
    };
    let ask = |args: &[&str], secs| {
        let mut cmd = ProcessCommand::new(&git);
        cmd.arg("-C").arg(path).args(args);
        run_with_timeout(cmd, Duration::from_secs(secs)).ok()
    };
    let Some(head) = ask(&["rev-parse", "HEAD"], 30).filter(|r| r.code == 0) else {
        return none;
    };
    let Some(changes) = ask(&["status", "--porcelain", "--untracked-files=no"], 60) else {
        return none;
    };
    let head = String::from_utf8_lossy(&head.stdout).into_owned();
    let mut out = slot_map(&[("commit", Value::String(py_strip(&head).to_string()))]);
    if changes.code == 0 && !py_strip(&String::from_utf8_lossy(&changes.stdout)).is_empty() {
        out.insert("modified".into(), Value::Bool(true));
    }
    out
}

/// The analyses of an Octavo project that changed since they last ran there.
pub(crate) fn upstream_stale(path: &Path) -> Result<Vec<Value>, &'static str> {
    if config::find(path).is_none() {
        return Ok(Vec::new());
    }
    let other = config::load(Some(path)).map_err(|_| "the settings of an input were refused")?;
    let stamp = read_stamp(&other);
    Ok(analysis_units(&other)?
        .iter()
        .filter(|u| u.src.is_file() && is_stale(&other, u, &stamp))
        .map(|u| Value::String(analysis_key(&other, &u.src)))
        .collect())
}

fn describe(rows: &[Input]) -> Result<Vec<Map<String, Value>>, &'static str> {
    let mut out = Vec::new();
    for i in rows {
        let exists = i.path.is_dir();
        let mut row = slot_map(&[
            ("name", Value::String(i.name.clone())),
            ("declared", Value::String(i.declared.clone())),
            ("path", Value::String(i.path.to_string_lossy().into_owned())),
            ("exists", Value::Bool(exists)),
            ("from_env", Value::Bool(i.from_env)),
            ("env", Value::String(input_env_name(&i.name))),
            ("project", Value::Bool(config::find(&i.path).is_some())),
        ]);
        if exists {
            row.extend(commit(&i.path));
            row.insert("stale".into(), Value::Array(upstream_stale(&i.path)?));
        }
        out.push(row);
    }
    Ok(out)
}

/// `octavo data inputs [NAME]`. With a name, its folder alone (the helpers' `ov_input()` reads it).
pub fn run(cfg: &Config, name: Option<&str>, json: bool, lang: &str) -> Result<ExitCode, String> {
    let rows = declared(cfg)?;
    if let Some(name) = name {
        let Some(i) = rows.iter().find(|i| i.name == name) else {
            eprintln!("{}", tr_pairs("no input named {name} (inputs in octavo.toml)", lang, &[("name", name)]));
            return Ok(ExitCode::from(1));
        };
        println!("{}", i.path.display());
        return Ok(ExitCode::SUCCESS);
    }
    if json {
        let list = describe(&rows)?.into_iter().map(Value::Object).collect();
        println!("{}", py_json_dumps(&Value::Object(slot_map(&[("inputs", Value::Array(list))]))));
        return Ok(ExitCode::SUCCESS);
    }
    if rows.is_empty() {
        println!(
            "{}\n    [inputs]\n    prep = \"../survey-prep\"",
            tr(
                "no inputs are declared. To use data from another project or folder, write this in octavo.toml:",
                lang
            )
        );
        return Ok(ExitCode::SUCCESS);
    }
    let mut bad = false;
    for row in describe(&rows)? {
        let text = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or_default();
        let yes = |k: &str| row.get(k) == Some(&Value::Bool(true));
        let kind = tr(if yes("project") { "Octavo project" } else { "folder" }, lang);
        println!("{}: {}  ({kind})", text("name"), text("path"));
        if yes("from_env") {
            let slots = [("env", text("env")), ("declared", text("declared"))];
            println!("    {}", tr_pairs("from {env} (octavo.toml says {declared})", lang, &slots));
        }
        if !yes("exists") {
            bad = true;
            let why = tr_pairs("no such folder (set {env}, or fix inputs in octavo.toml)", lang, &[("env", text("env"))]);
            println!("    {} {why}", tr("[warning]", lang));
            continue;
        }
        if !text("commit").is_empty() {
            let short: String = text("commit").chars().take(12).collect();
            let more = if yes("modified") { format!("  {}", tr("(with uncommitted changes)", lang)) } else { String::new() };
            println!("    {}{more}", tr_pairs("commit {commit}", lang, &[("commit", &short)]));
        }
        for k in row.get("stale").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            let why = "{unit} there has changed since it last ran (run it in that project; octavo does not run it from here)";
            println!("    {} {}", tr("[note]", lang), tr_pairs(why, lang, &[("unit", k)]));
        }
    }
    Ok(ExitCode::from(u8::from(bad)))
}
