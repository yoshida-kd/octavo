//! Command-line arguments read as Python's argparse reads them, for the commands in `ported.rs`.
//! What argparse would complain about is refused, and so are abbreviated options: Python then says it.

use std::collections::{HashMap, HashSet};

/// The options of a command, without their dashes: `flags` take no value, `values` take one.
/// The one-letter form follows the name (`("to", 't')`), or is a blank.
pub struct Spec {
    pub flags: &'static [(&'static str, char)],
    pub values: &'static [(&'static str, char)],
    /// Whether a positional argument takes any number of values (`nargs='*'`): argparse then takes the
    /// first run of them only, and complains about more after an option.
    pub many: bool,
}

#[derive(Debug, Default)]
pub struct Parsed {
    flags: HashSet<&'static str>,
    values: HashMap<&'static str, String>,
    pub positional: Vec<String>,
}

impl Parsed {
    pub fn has(&self, flag: &str) -> bool {
        self.flags.contains(flag)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub fn config(&self) -> Option<&std::path::Path> {
        self.value("config").map(std::path::Path::new)
    }
}

/// `-5`, `-.5`: argparse takes these as arguments, not as options.
fn negative_number(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('-') else { return false };
    let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    match rest.split_once('.') {
        None => !rest.is_empty() && digits(rest),
        Some((a, b)) => digits(a) && digits(b) && !b.is_empty(),
    }
}

/// `args` with the command's name first.
pub fn parse(args: &[String], spec: &Spec) -> Result<Parsed, String> {
    let mut out = Parsed::default();
    let mut i = 1;
    let mut closed = false; // an option came after the positional arguments
    while i < args.len() {
        let a = args[i].as_str();
        i += 1;
        if !a.starts_with('-') || a == "-" || negative_number(a) {
            if closed && spec.many {
                return Err("arguments on both sides of an option".into());
            }
            out.positional.push(a.to_string());
            continue;
        }
        closed = !out.positional.is_empty();
        let (name, attached) = if let Some(long) = a.strip_prefix("--") {
            match long.split_once('=') {
                Some((n, v)) => (Some(n), Some(v)),
                None => (Some(long), None),
            }
        } else {
            let mut chars = a[1..].chars();
            let short = chars.next().unwrap_or(' ');
            let rest = chars.as_str();
            let name = spec.values.iter().chain(spec.flags).find(|(_, s)| *s == short).map(|(n, _)| *n);
            if rest.starts_with('=') {
                return Err(format!("the option {a}"));
            }
            (name, (!rest.is_empty()).then_some(rest))
        };
        let name = name.unwrap_or_default();
        if let Some((n, _)) = spec.flags.iter().find(|(n, _)| *n == name) {
            if attached.is_some() {
                return Err(format!("the option {a}"));
            }
            out.flags.insert(n);
        } else if let Some((n, _)) = spec.values.iter().find(|(n, _)| *n == name) {
            let v = match attached {
                Some(v) => v.to_string(),
                None => {
                    let v = args.get(i).filter(|v| !v.starts_with('-')).ok_or(format!("{a} without a value"))?;
                    i += 1;
                    v.clone()
                }
            };
            if v.is_empty() {
                return Err(format!("an empty value of {a}"));
            }
            out.values.insert(n, v);
        } else {
            return Err(format!("the option {a}"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: Spec = Spec { flags: &[("json", ' '), ("verbose", 'v')], values: &[("config", 'c')], many: true };

    fn read(a: &[&str]) -> Result<Parsed, String> {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &SPEC)
    }

    #[test]
    fn as_argparse() {
        let p = read(&["x", "set", "k", "-5", "--json", "-cdir", "-v"]).unwrap();
        assert_eq!(p.positional, ["set", "k", "-5"]);
        assert!(p.has("json") && p.has("verbose"));
        assert_eq!(p.value("config"), Some("dir"));
        assert_eq!(read(&["x", "--config=a b", "k"]).unwrap().value("config"), Some("a b"));
        assert_eq!(read(&["x", "-c", "a", "k", ""]).unwrap().positional, ["k", ""]);
        let one = Spec { many: false, ..SPEC };
        let args: Vec<String> = ["x", "a", "--json", "b"].iter().map(|s| s.to_string()).collect();
        assert_eq!(parse(&args, &one).unwrap().positional, ["a", "b"]);
        for bad in [&["x", "a", "--json", "b"][..], &["x", "--jso"], &["x", "--json=1"], &["x", "-c"],
                    &["x", "--config", "--json"], &["x", "--config="], &["x", "-vc", "a"], &["x", "--"],
                    &["x", "-z"], &["x", "-c=a"]] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
    }
}
