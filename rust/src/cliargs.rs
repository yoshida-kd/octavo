//! Command-line arguments as Python's argparse reads them, for the commands of `ported.rs`.
//!
//! Only what every version of argparse reads the same way is taken; an unknown or shortened option,
//! `--`, `--help`, a missing value and positional arguments split by options are refused, and the
//! Python CLI then reads the arguments itself (and prints its own usage).

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

pub struct Spec {
    /// Options without a value.
    pub flags: &'static [&'static str],
    /// Options with a value, by their long name, with the short one if there is any.
    pub values: &'static [(&'static str, Option<char>)],
    /// Options whose value may be left out (`nargs='?'`): it is then empty.
    pub optional: &'static [&'static str],
    /// How many positional arguments it takes.
    pub positional: (usize, usize),
}

/// `--config` / `-c`, which nearly every command takes.
pub const CONFIG: (&str, Option<char>) = ("--config", Some('c'));

pub struct Args {
    options: HashMap<&'static str, String>,
    pub positional: Vec<String>,
}

impl Args {
    pub fn flag(&self, name: &str) -> bool {
        self.options.contains_key(name)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.options.get(name).map(String::as_str)
    }

    pub fn config(&self) -> Option<&Path> {
        self.value("--config").map(Path::new)
    }
}

/// `args`: what comes after the command's name.
pub fn parse(args: &[String], spec: &Spec) -> Result<Args, String> {
    let mut options: HashMap<&'static str, String> = HashMap::new();
    let mut positional: Vec<String> = Vec::new();
    let mut last_positional = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if !a.starts_with('-') {
            if last_positional.is_some_and(|last| last + 1 != i) {
                return Err("positional arguments split by options".into());
            }
            last_positional = Some(i);
            positional.push(a.to_string());
            i += 1;
            continue;
        }
        let (head, attached) = match a.split_once('=') {
            Some((h, v)) if h.starts_with("--") => (h, Some(v)),
            _ => (a, None),
        };
        if let Some(name) = spec.flags.iter().find(|n| **n == head) {
            if attached.is_some() {
                return Err(format!("{head} takes no value"));
            }
            options.insert(name, String::new());
            i += 1;
            continue;
        }
        let optional = spec.optional.iter().find(|n| **n == head);
        let mut found = spec.values.iter().find(|(n, _)| *n == head).map(|(n, _)| (*n, attached)).or_else(|| optional.map(|n| (*n, attached)));
        if found.is_none() && !a.starts_with("--") && !a.contains('=') {
            let mut chars = a[1..].chars();
            let short = chars.next();
            found = spec.values.iter().find(|(_, s)| s.is_some() && *s == short).map(|(n, _)| {
                (*n, Some(chars.as_str()).filter(|rest| !rest.is_empty()))
            });
        }
        let Some((name, attached)) = found else {
            return Err(format!("argument {a}"));
        };
        i += 1;
        let value = match attached {
            Some(v) => v.to_string(),
            None => match args.get(i) {
                Some(v) if !v.starts_with('-') => {
                    i += 1;
                    v.clone()
                }
                _ if optional.is_some() => String::new(),
                _ => return Err(format!("{head} without a value")),
            },
        };
        options.insert(name, value);
    }
    if positional.len() < spec.positional.0 || positional.len() > spec.positional.1 {
        return Err("number of arguments".into());
    }
    Ok(Args { options, positional })
}

/// A path as `str(Path(s))` shows it: without `.` and doubled slashes.
pub fn py_path(s: &str) -> PathBuf {
    let p: PathBuf = Path::new(s).components().filter(|c| *c != Component::CurDir).collect();
    if p.as_os_str().is_empty() { PathBuf::from(".") } else { p }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: Spec =
        Spec { flags: &["--json"], values: &[CONFIG, ("--out", None)], optional: &["--diff"], positional: (0, 2) };

    fn read(a: &[&str]) -> Result<Args, String> {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &SPEC)
    }

    #[test]
    fn options_and_values() {
        let a = read(&["x", "y", "-c", "p", "--json", "--out=", "--diff"]).unwrap();
        assert_eq!((a.positional.len(), a.flag("--json"), a.value("--out"), a.value("--diff")), (2, true, Some(""), Some("")));
        assert_eq!(a.config(), Some(Path::new("p")));
        assert_eq!(read(&["-cp", "--diff", "v1"]).unwrap().value("--diff"), Some("v1"));
        assert_eq!(read(&["--diff=v1", "--out", "z"]).unwrap().value("--diff"), Some("v1"));
    }

    #[test]
    fn what_python_is_left_to_read() {
        for a in [
            &["--js"][..], &["-c"], &["-c=p"], &["--out", "-x"], &["--json=1"], &["x", "--json", "y"], &["--"],
            &["-h"], &["x", "y", "z"], &["-j"], &["-"],
        ] {
            assert!(read(a).is_err(), "{a:?}");
        }
    }
}
