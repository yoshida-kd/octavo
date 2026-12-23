//! What the commands moved whole from the Python CLI share: reading their arguments as `argparse` does,
//! and gathering what they print.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Output};

use serde_json::{Map, Value};

use crate::cli_json::{py_json_dumps, tr, tr_slots};
use crate::config::{Config, Document};

/// How many values an option takes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    Nothing,
    One,
    /// One each time it is given; all are kept.
    OneMore,
    /// Whatever follows, up to the next option (`nargs='*'` and `'+'`).
    Rest { least: usize },
    Exactly(usize),
}

#[derive(Default)]
pub(crate) struct Args {
    /// What stands outside the options.
    pub rest: Vec<String>,
    given: HashMap<&'static str, Vec<String>>,
}

impl Args {
    /// `args` after the command's name. `None`: not what this octavo reads, or wrong; Python answers.
    pub(crate) fn parse(args: &[String], options: &[(&'static str, Takes)]) -> Option<Args> {
        let mut out = Args::default();
        let mut last_was_rest = false;
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            i += 1;
            if !a.starts_with('-') {
                // argparse takes the positional arguments from one place only
                if !out.rest.is_empty() && !last_was_rest {
                    return None;
                }
                out.rest.push(a.clone());
                last_was_rest = true;
                continue;
            }
            last_was_rest = false;
            let (name, attached) = match a.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (a.as_str(), None),
            };
            let name = if name == "-c" { "--config" } else { name };
            let &(key, takes) = options.iter().chain(&[("--config", Takes::One)]).find(|(n, _)| *n == name)?;
            if attached.is_some() && !matches!(takes, Takes::One | Takes::OneMore) {
                return None;
            }
            let mut values: Vec<String> = attached.into_iter().collect();
            let (least, most) = match takes {
                Takes::Nothing => (0, 0),
                Takes::One | Takes::OneMore => (1, 1),
                Takes::Rest { least } => (least, usize::MAX),
                Takes::Exactly(n) => (n, n),
            };
            while values.len() < most && i < args.len() && !args[i].starts_with('-') {
                values.push(args[i].clone());
                i += 1;
            }
            if values.len() < least {
                return None;
            }
            let slot = out.given.entry(key).or_default();
            if takes != Takes::OneMore {
                slot.clear();
            }
            slot.extend(values);
        }
        Some(out)
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.given.contains_key(name)
    }

    /// The value of an option, as `if args.x:` sees it: an empty one is none.
    pub(crate) fn one(&self, name: &str) -> Option<&str> {
        self.given.get(name).and_then(|v| v.last()).map(String::as_str).filter(|v| !v.is_empty())
    }

    pub(crate) fn many(&self, name: &str) -> Option<&[String]> {
        self.given.get(name).map(Vec::as_slice)
    }

    /// `type=int`. Python's `int()` reads more than digits (`1_000`, `５`): left to it.
    pub(crate) fn number(&self, name: &str) -> Result<Option<usize>, String> {
        match self.given.get(name).and_then(|v| v.last()) {
            None => Ok(None),
            Some(v) if v.bytes().all(|b| b.is_ascii_digit()) => {
                v.parse().map(Some).map_err(|_| "a number this octavo does not read".to_string())
            }
            Some(_) => Err("a number this octavo does not read".to_string()),
        }
    }

    pub(crate) fn config(&self) -> Result<Config, String> {
        let at = match self.given.get("--config").and_then(|v| v.last()) {
            Some(v) if v.is_empty() => return Err("an empty --config".to_string()),
            v => v.map(PathBuf::from),
        };
        Ok(crate::cli_json::load_config(at.as_deref(), None)?)
    }
}

/// What a command prints. Kept until the command is done, so that it can still be left to Python.
#[derive(Default)]
pub(crate) struct Said {
    pub out: String,
    pub err: String,
}

impl Said {
    pub(crate) fn line(&mut self, s: impl AsRef<str>) {
        self.out.push_str(s.as_ref());
        self.out.push('\n');
    }

    pub(crate) fn warn(&mut self, s: impl AsRef<str>) {
        self.err.push_str(s.as_ref());
        self.err.push('\n');
    }

    pub(crate) fn json(&mut self, v: &Value) {
        self.line(py_json_dumps(v));
    }

    /// Print it all, and the exit code.
    pub(crate) fn done(self, code: u8) -> ExitCode {
        // a reader that went away (`| head`) is no error of ours
        let _ = std::io::stderr().write_all(self.err.as_bytes());
        let _ = std::io::stdout().write_all(self.out.as_bytes());
        let _ = std::io::stdout().flush();
        ExitCode::from(code)
    }
}

/// An answer that is one message on standard error (`raise SystemExit(message)` has code 1).
pub(crate) fn refuse(message: impl AsRef<str>, code: u8) -> ExitCode {
    let mut said = Said::default();
    said.warn(message);
    said.done(code)
}

/// `t()` with slots given as text or numbers.
pub(crate) fn say<const N: usize>(en: &str, lang: &str, slots: [(&str, Value); N]) -> String {
    let map: Map<String, Value> = slots.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    tr_slots(en, lang, &map)
}

/// `Config.document(name)`, or what it says when there is none.
pub(crate) fn document(cfg: &Config, name: &str, lang: &str) -> Result<Document, String> {
    cfg.document(name).map_err(|_| {
        let names: Vec<&str> = cfg.documents.iter().map(|d| d.name.as_str()).collect();
        let all = if names.is_empty() { tr("(none)", lang).to_string() } else { names.join(", ") };
        let mut out = say("no document called {name}", lang, [("name", name.into())]);
        out.push_str("\n  ");
        out.push_str(&say("documents: {names}", lang, [("names", all.into())]));
        if names.is_empty() {
            out.push_str("\n  ");
            out.push_str(tr("to add a manuscript: octavo new paper|slides|lecture <name>", lang));
        }
        out
    })
}

/// A path as Python's `Path(text)` keeps it: without `.` and doubled slashes, `..` left alone.
pub(crate) fn py_path(text: &str) -> PathBuf {
    let out: PathBuf =
        Path::new(text).components().filter(|c| !matches!(c, Component::CurDir)).collect();
    if out.as_os_str().is_empty() { PathBuf::from(".") } else { out }
}

/// `Path(text)` from the working folder when it is relative.
pub(crate) fn from_here(text: &str) -> Result<PathBuf, String> {
    let p = py_path(text);
    if p.is_absolute() {
        return Ok(p);
    }
    let here = std::env::current_dir().map_err(|_| "no working folder")?;
    Ok(if p == Path::new(".") { here } else { here.join(p) })
}

pub(crate) fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `Path.stem`.
pub(crate) fn stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => &name[..i],
        _ => name,
    }
}

pub(crate) fn chars(s: &str) -> usize {
    s.chars().count()
}

/// `s.ljust(width)` in characters, not columns, as Python counts.
pub(crate) fn pad(s: &str, width: usize) -> String {
    format!("{s}{}", " ".repeat(width.saturating_sub(chars(s))))
}

/// `git -C folder …`. `Err` when git cannot be run.
pub(crate) fn git(folder: &Path, args: &[&str]) -> Result<Output, String> {
    let exe = crate::analysis::which("git").ok_or("git is not installed")?;
    Command::new(exe).arg("-C").arg(folder).args(args).output().map_err(|e| format!("git: {e}"))
}

/// What a program wrote, read as Python's text mode does.
pub(crate) fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn arguments_are_read_as_argparse_reads_them() {
        let options = [("--apply", Takes::Nothing), ("--mark", Takes::Rest { least: 0 }), ("--kind", Takes::OneMore)];
        let read = |s: &str| Args::parse(&args(s), &options);
        let a = read("one two --apply --kind a --kind=b -c x --mark k1 k2").unwrap();
        assert_eq!(a.rest, ["one", "two"]);
        assert!(a.has("--apply"));
        assert_eq!(a.many("--kind").unwrap(), ["a", "b"]);
        assert_eq!(a.many("--mark").unwrap(), ["k1", "k2"]);
        assert_eq!(a.one("--config"), Some("x"));
        assert_eq!(read("--apply one").unwrap().rest, ["one"]);
        assert!(read("one --apply two").is_none());
        assert!(read("--app").is_none());
        assert!(read("--kind").is_none());
        assert!(read("--kind -c x").is_none());
        assert!(read("--apply=1").is_none());
    }

    #[test]
    fn paths_are_kept_as_pathlib_keeps_them() {
        assert_eq!(py_path("./a//b/../c/."), Path::new("a/b/../c"));
        assert!(!path_text(&py_path("./a/.")).contains('.'));
        assert_eq!(path_text(&py_path("")), ".");
        assert_eq!(stem("a.b.md"), "a.b");
        assert_eq!(stem(".md"), ".md");
    }
}
