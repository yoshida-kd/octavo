//! `octavo values --diff [REF]`: how the numbers the text prints have moved since the analysis last
//! ran, or since a git tag or commit. Port of `octavo/cli.py::_values_diff` and the second half of
//! `octavo/values.py`. What is compared is the printed text, not the raw value.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command as ProcessCommand, ExitCode};

use serde_json::Value;

use crate::analysis::{SNAPSHOT_NAME, decode_text, which};
use crate::cli_json::{has_unported_str_value, load_config, slot_map, tr, tr_pairs, tr_slots};
use crate::cliargs;
use crate::config::Config;
use crate::i18n;
use crate::prepare::preprocess::{py_str, py_strip, py_truthy};
use crate::prepare::values as prep_values;
use crate::values as val_loader;

type Texts = BTreeMap<String, String>;

/// Why git could not answer, in the display language.
struct GitError(String);

enum Stop {
    Git(GitError),
    Python(&'static str),
}

/// Run git in `root` and give its standard output.
fn git(root: &Path, args: &[&str], lang: &str) -> Result<String, GitError> {
    let cannot = |why: &str| GitError(tr_pairs("cannot run git: {why}", lang, &[("why", why)]));
    let exe = which("git").ok_or_else(|| cannot("[Errno 2] No such file or directory: 'git'"))?;
    let r = ProcessCommand::new(exe).args(args).current_dir(root).output().map_err(|e| cannot(&e.to_string()))?;
    if r.status.success() {
        return Ok(decode_text(&r.stdout));
    }
    let said = decode_text(if r.stderr.is_empty() { &r.stdout } else { &r.stderr });
    Err(GitError(py_strip(&said).split('\n').next().unwrap_or_default().to_string()))
}

fn rendered(v: &val_loader::Value, cfg: &prep_values::Config) -> Result<String, &'static str> {
    if has_unported_str_value(&v.value) {
        return Err("complex JSON value in values file");
    }
    Ok(prep_values::render(v, "", cfg))
}

/// The values as they were at `at` in git.
fn at_ref(cfg: &Config, vcfg: &prep_values::Config, at: &str, lang: &str) -> Result<Texts, Stop> {
    let rel = vcfg.values_dir.strip_prefix(&cfg.root).map_err(|_| {
        let why = "values_dir is outside the repository, so it cannot be compared with git";
        Stop::Git(GitError(tr(why, lang).to_string()))
    })?;
    let rel = rel.to_string_lossy().replace('\\', "/");
    let rel = if rel.is_empty() { "." } else { &rel };
    let names = git(&cfg.root, &["ls-tree", "-r", "--name-only", at, "--", rel], lang).map_err(Stop::Git)?;
    let mut out = Texts::new();
    for name in names.split('\n').map(py_strip) {
        let base = name.rsplit('/').next().unwrap_or(name);
        if !name.ends_with(".json") || base.starts_with('.') {
            continue;
        }
        let Ok(text) = git(&cfg.root, &["show", &format!("{at}:{name}")], lang) else {
            continue;
        };
        let Ok(Value::Object(raw)) = serde_json::from_str(&text) else {
            continue;
        };
        for (k, v) in raw {
            if !k.starts_with('_') {
                let text = rendered(&val_loader::_value(&k, v, base), vcfg).map_err(Stop::Python)?;
                out.insert(k, text);
            }
        }
    }
    Ok(out)
}

/// When the values were last put aside (just before the analysis ran), and their text.
fn snapshot(values_dir: &Path) -> Result<(String, Texts), &'static str> {
    let nothing = Ok((String::new(), Texts::new()));
    let Ok(text) = fs::read_to_string(values_dir.join(SNAPSHOT_NAME)) else {
        return nothing;
    };
    let Ok(d) = serde_json::from_str::<Value>(&text) else {
        return nothing;
    };
    let Some(values) = d.get("values").and_then(Value::as_object) else {
        return nothing;
    };
    let mut out = Texts::new();
    for (k, v) in values {
        let v = v.as_object().ok_or("malformed .values-prev.json")?;
        let text = v.get("text").map_or(Some(""), Value::as_str).ok_or("malformed .values-prev.json")?;
        out.insert(k.clone(), text.to_string());
    }
    Ok((d.get("_taken").map_or_else(String::new, py_str), out))
}

const SPEC: cliargs::Spec = cliargs::Spec {
    flags: &["--json", "--unused"],
    values: &[cliargs::CONFIG],
    optional: &["--diff"],
    positional: (0, 0),
};

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = cliargs::parse(&args[1..], &SPEC)?;
    let at = a.value("--diff").ok_or("only --diff is answered here")?;
    let cfg = load_config(a.config(), None)?;
    let lang = i18n::language();
    let setting = |k: &str| cfg.values.get(k).and_then(Value::as_str).map(str::to_string);
    let vcfg = prep_values::Config {
        values_dir: setting("values_dir").ok_or("missing values_dir")?.into(),
        value_thousands_sep: cfg.values.get("value_thousands_sep").is_some_and(py_truthy),
        value_float_format: setting("value_float_format").ok_or("non-string value_float_format")?,
    };
    let loaded = val_loader::load_ordered_strict(&vcfg.values_dir).map_err(|()| "unreadable or invalid values JSON")?;
    let mut now = Texts::new();
    for (k, v) in &loaded.values {
        now.insert(k.clone(), rendered(v, &vcfg)?);
    }
    let (taken, before) = if at.is_empty() {
        snapshot(&vcfg.values_dir)?
    } else {
        match at_ref(&cfg, &vcfg, at, lang) {
            Ok(texts) => (format!("git {at}"), texts),
            Err(Stop::Python(why)) => return Err(why.into()),
            Err(Stop::Git(GitError(why))) => {
                eprintln!("{}", tr_pairs("cannot compare with git: {why}", lang, &[("why", &why)]));
                eprintln!("  {}", tr("to mark a version, tag it: git tag v1-submitted", lang));
                return Ok(ExitCode::from(1));
            }
        }
    };
    if taken.is_empty() {
        let why =
            "nothing to compare with. Run octavo analysis run once and the values from just before are kept as the reference";
        println!("{}", tr(why, lang));
        return Ok(ExitCode::SUCCESS);
    }
    println!("{}\n", tr_pairs("compared with {when}", lang, &[("when", &taken)]));
    let changed: Vec<_> =
        before.iter().filter_map(|(k, old)| now.get(k).filter(|new| *new != old).map(|new| (k, old, new))).collect();
    if !changed.is_empty() {
        let slots = slot_map(&[("n", Value::from(changed.len()))]);
        println!("{}", tr_slots("{n} {n|value|values} changed:", lang, &slots));
        for (name, old, new) in &changed {
            println!("  {name:<24} {old:>14}  ->  {new}");
        }
    }
    let only = |a: &Texts, b: &Texts| a.keys().filter(|k| !b.contains_key(*k)).cloned().collect::<Vec<_>>();
    let lists = [("added", only(&now, &before)), ("gone", only(&before, &now))];
    for (label, names) in &lists {
        if !names.is_empty() {
            let n = names.len().to_string();
            println!("\n{}", tr_pairs("{label} {n}:", lang, &[("label", tr(label, lang)), ("n", &n)]));
            for name in names {
                println!("  {name}");
            }
        }
    }
    if changed.is_empty() && lists.iter().all(|(_, names)| names.is_empty()) {
        println!("{}", tr("none of the numbers the text prints have changed", lang));
    } else {
        let why = "check that the words around them (\"slightly\", \"about\" and the like) still hold";
        println!("\n  {}", tr(why, lang));
    }
    Ok(ExitCode::SUCCESS)
}
