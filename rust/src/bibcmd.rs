//! `octavo bib` in all its forms, ported from `cli.py::cmd_bib`: `login`, `collections`, `pull`, `clean`
//! here, `rekey` in `rekey.rs`, `tidy` in `zotero_tidy.rs`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use regex::Regex;
use serde_json::{Value, json};

use crate::cli_json::{self, load_config, py_json_dumps};
use crate::config::Config;
use crate::prepare::preprocess::{py_strip, py_truthy};
use crate::pytext::{self, Given, Opt, chosen, flag, shown, valued};
use crate::zotero::{self, t};
use crate::{i18n, priorwork, rekey, sharedenv, zotero_tidy};

const OPTS: &[Opt] = &[
    valued(&["--config", "-c"]),
    valued(&["--collection"]),
    chosen(&["--format"], &["biblatex", "bibtex"]),
    valued(&["--out"]),
    flag(&["--json"]),
    chosen(&["--source"], &["auto", "local", "web"]),
    valued(&["--user-id"]),
    valued(&["--api-key"]),
    flag(&["--apply"]),
    valued(&["--keys"]),
    flag(&["--library"]),
    flag(&["--dry-run"]),
    flag(&["--bib"]),
];

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let given = pytext::parse(&args[1..], OPTS, 2)?;
    let action = given.positionals.first().map_or("", String::as_str);
    let code = match action {
        "login" => login(&given),
        "collections" => collections(&given),
        "pull" | "tidy" | "rekey" | "clean" => {
            let cfg = load_config(given.config().as_deref(), None)?;
            match action {
                "pull" => pull(&cfg, &given)?,
                "tidy" => zotero_tidy::run(&cfg, &given)?,
                "rekey" => rekey::run(&cfg, &given)?,
                _ => clean(&cfg, &given)?,
            }
        }
        _ => return Err(format!("action {action}")),
    };
    Ok(ExitCode::from(code))
}

/// Keep the web API key in the shared settings file. It comes on standard input (on the command line
/// it would stay in the shell's history) and is never shown.
fn login(given: &Given) -> u8 {
    let mut line = String::new();
    let key = match given.get("--api-key").filter(|k| !k.is_empty()) {
        Some(k) => k,
        None => {
            let _ = std::io::stdin().read_line(&mut line);
            &line
        }
    };
    let (key, uid) = (py_strip(key), given.get("--user-id").unwrap_or(""));
    if key.is_empty() || uid.is_empty() {
        eprintln!("{}", t("usage: octavo bib login --user-id ID (and the API key on stdin)", &[]));
        return 2;
    }
    let path = match sharedenv::write(&[("ZOTERO_API_KEY", key), ("ZOTERO_USER_ID", py_strip(uid))]) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{}", pytext::os_error(&e, &sharedenv::path()));
            return 1;
        }
    };
    match zotero::collections("web") {
        Ok(cols) => {
            println!(
                "{}",
                t(
                    "saved the Zotero web API key to {path} ({n} {n|collection|collections} found)",
                    &[("path", &shown(&path)), ("n", &cols.len().to_string())]
                )
            );
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn collections(given: &Given) -> u8 {
    let as_json = given.has("--json");
    match zotero::collections(given.get("--source").unwrap_or("auto")) {
        Ok(cols) if as_json => {
            let rows: Vec<Value> = cols.iter().map(zotero::Collection::as_json).collect();
            println!("{}", py_json_dumps(&json!({"ok": true, "collections": rows})));
            0
        }
        Ok(cols) => {
            for c in &cols {
                println!("  {}{}", "  ".repeat(c.depth()), c.name);
            }
            0
        }
        Err(e) => {
            if as_json {
                println!("{}", py_json_dumps(&json!({"ok": false, "error": e.to_string()})));
            } else {
                eprintln!("{e}");
            }
            1
        }
    }
}

pub fn bib_file(cfg: &Config) -> PathBuf {
    PathBuf::from(cfg.values.get("bib_file").and_then(Value::as_str).unwrap_or(""))
}

fn pull(cfg: &Config, given: &Given) -> Result<u8, String> {
    // what the check afterwards would refuse is refused before anything is fetched or written
    let source = cfg.source.as_deref();
    cli_json::checkbib_top(source, None, i18n::language())?;
    let dest = given.get("--out").filter(|o| !o.is_empty()).map_or_else(|| bib_file(cfg), pytext::path);
    let named = given.get("--collection").filter(|c| !c.is_empty()).map(Value::from);
    let set = cfg.values.get("zotero_collection").filter(|c| py_truthy(c));
    let names = zotero::as_list(named.as_ref().or(set));
    let format = given.get("--format").unwrap_or("biblatex");
    let (n, src) = match zotero::pull(&dest, &names, format, given.get("--source").unwrap_or("auto")) {
        Ok(got) => got,
        Err(e) => {
            eprintln!("{e}");
            return Ok(1);
        }
    };
    println!(
        "{}",
        t(
            "wrote {n} {n|entry|entries} to {path} (from {source})",
            &[("n", &n.to_string()), ("path", &shown(&dest)), ("source", &src)]
        )
    );
    let k = priorwork::resolvable(cfg);
    if k > 0 {
        println!(
            "{}",
            t(
                "{n} Priorwork {n|mark|marks} can now take {n|its|their} .bib {n|key|keys}: octavo priorwork resolve",
                &[("n", &k.to_string())]
            )
        );
    }
    match cli_json::run_checkbib_text(source, None, i18n::language(), false, false) {
        Ok((out, code)) => {
            print!("{out}");
            Ok(code)
        }
        Err(why) => {
            eprintln!("{why}");
            Ok(1)
        }
    }
}

/// Fields Zotero writes that typesetting does not need (`bib.py::NOISY_FIELDS`).
const NOISY_FIELDS: [&str; 7] =
    ["file", "abstract", "keywords", "annotation", "copyright", "shorttitle", "langid_orig"];

/// A copy of the .bib without the needless fields; the original stays as it is.
fn clean(cfg: &Config, given: &Given) -> Result<u8, String> {
    let src = bib_file(cfg);
    let out = given.get("--out").filter(|o| !o.is_empty()).map_or_else(
        || src.with_file_name(format!("{}.clean.bib", cli_json::py_stem(&src))),
        pytext::path,
    );
    let bytes = std::fs::read(&src).map_err(|_| "the .bib cannot be read")?;
    let mut text = pytext::fold_newlines(String::from_utf8_lossy(&bytes).into_owned());
    let mut n = 0;
    for field in NOISY_FIELDS {
        let re = Regex::new(&format!(r"(?mi)^\s*{field}\s*=\s*\{{")).unwrap();
        let mut from = 0;
        while let Some(m) = re.find_at(&text, from) {
            let (start, mut end, mut depth) = (m.start(), text.len(), 1);
            for (i, c) in text[m.end()..].char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    end = m.end() + i + 1;
                    break;
                }
            }
            end += text[end..].len() - text[end..].trim_start_matches([',', ' ', '\t']).len();
            if text[end..].starts_with('\n') {
                end += 1;
            }
            text.replace_range(start..end, "");
            // the lines before hold no other match, but what now follows may continue the last of them
            from = text[..start].trim_end().rfind('\n').unwrap_or(0);
            n += 1;
        }
    }
    if let Err(e) = pytext::write_text(&out, &text) {
        eprintln!("{}", pytext::os_error(&e, Path::new(&out)));
        return Ok(1);
    }
    println!(
        "{}",
        t(
            "dropped {n} needless {n|field|fields} and wrote {path} (the original is untouched)",
            &[("n", &n.to_string()), ("path", &shown(&out))]
        )
    );
    Ok(0)
}
