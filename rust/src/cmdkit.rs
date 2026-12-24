//! What the commands moved whole from the Python CLI share: reading their arguments as `argparse` does,
//! and gathering what they print.

use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Output};

use serde_json::{Map, Value};

use crate::cli_json::{py_json_dumps, tr, tr_slots};
use crate::config::{Config, Document};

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

    #[test]
    fn paths_are_kept_as_pathlib_keeps_them() {
        assert_eq!(py_path("./a//b/../c/."), Path::new("a/b/../c"));
        assert!(!path_text(&py_path("./a/.")).contains('.'));
        assert_eq!(path_text(&py_path("")), ".");
        assert_eq!(stem("a.b.md"), "a.b");
        assert_eq!(stem(".md"), ".md");
    }
}
