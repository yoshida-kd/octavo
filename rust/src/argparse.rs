//! The command line, read once for every command: which command, its options and arguments, `--help`,
//! and what is wrong with them. The commands are described in `args.json`, written from
//! `octavo/cli.py::argument_tables` (`tools/rust-compare/write_args.py`).
//!
//! The reading and the layout of the help follow Python's `argparse` and `textwrap` (3.12), so the two
//! octavos take the same command lines and say the same (`rust/THIRD-PARTY-PORTED.txt`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde::Deserialize;

use crate::VERSION;
use crate::cli_json;
use crate::config::Config;
use crate::prepare::preprocess::py_strip;
use crate::pytext;

type Text = [String; 2];

#[derive(Deserialize)]
struct Tables {
    description: Text,
    arguments: Vec<Argument>,
    commands: Vec<Command>,
}

#[derive(Deserialize)]
struct Command {
    name: String,
    help: Text,
    arguments: Vec<Argument>,
}

/// How many values an argument takes: nothing (one), a number, or `?` `*` `+` `A...`.
#[derive(Deserialize, Clone, PartialEq)]
#[serde(untagged)]
enum Nargs {
    Count(usize),
    Kind(String),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Metavar {
    One(String),
    Each(Vec<String>),
}

#[derive(Deserialize)]
struct Argument {
    /// `--to`, `-t`; none for a positional argument.
    options: Vec<String>,
    dest: String,
    nargs: Option<Nargs>,
    metavar: Option<Metavar>,
    choices: Option<Vec<String>>,
    help: Option<Text>,
    required: bool,
    int: bool,
    append: bool,
}

static TABLES: LazyLock<Tables> =
    LazyLock::new(|| serde_json::from_str(include_str!("args.json")).expect("args.json"));

impl Argument {
    fn count(&self) -> Option<usize> {
        if let Some(Nargs::Count(n)) = self.nargs { Some(n) } else { None }
    }

    fn kind(&self) -> &str {
        if let Some(Nargs::Kind(k)) = &self.nargs { k } else { "" }
    }

    /// The name used for it in messages.
    fn name(&self) -> String {
        if !self.options.is_empty() {
            return self.options.join("/");
        }
        match &self.metavar {
            Some(Metavar::One(m)) => m.clone(),
            _ => self.dest.clone(),
        }
    }

    /// Its long option.
    fn long(&self) -> &str {
        self.options.iter().find(|o| o.starts_with("--")).unwrap_or(&self.options[0])
    }

    /// Its values as help and usage show them.
    fn shown(&self) -> String {
        let one = match &self.metavar {
            Some(Metavar::Each(names)) => return names.join(" "),
            Some(Metavar::One(m)) => m.clone(),
            None => match &self.choices {
                Some(c) => format!("{{{}}}", c.join(",")),
                None if self.options.is_empty() => self.dest.clone(),
                None => self.dest.to_uppercase(),
            },
        };
        match self.kind() {
            "?" => format!("[{one}]"),
            "*" => format!("[{one} ...]"),
            "+" => format!("{one} [{one} ...]"),
            "A..." => format!("{one} ..."),
            _ => vec![one; self.count().unwrap_or(1)].join(" "),
        }
    }

    /// How it is written, at the left of its help.
    fn invocation(&self) -> String {
        if self.options.is_empty() {
            return match (&self.metavar, &self.choices) {
                (Some(Metavar::One(m)), _) => m.clone(),
                (_, Some(c)) => format!("{{{}}}", c.join(",")),
                _ => self.dest.clone(),
            };
        }
        if self.count() == Some(0) {
            return self.options.join(", ");
        }
        self.options.iter().map(|o| format!("{o} {}", self.shown())).collect::<Vec<_>>().join(", ")
    }

    /// How many of `pattern` (`A` an argument, `O` an option, `-` for `--`) it takes, from its start.
    /// None: not enough of them.
    fn takes(&self, pattern: &[u8]) -> Option<usize> {
        let positional = self.options.is_empty();
        let dashes = |i: usize| if positional { run(&pattern[i..], b"-") } else { 0 };
        let one = |i: usize| pattern.get(i) == Some(&b'A');
        let lead = dashes(0);
        match self.kind() {
            "?" => {
                let i = lead + usize::from(one(lead));
                Some(i + dashes(i))
            }
            "*" => Some(run(pattern, if positional { b"A-" } else { b"A" })),
            "+" => one(lead).then(|| lead + run(&pattern[lead..], if positional { b"A-" } else { b"A" })),
            "A..." => one(lead).then_some(pattern.len()),
            // argparse lets a number of values run over options
            _ if !positional && self.count().is_some_and(|n| n > 0) => {
                let n = self.count()?;
                (pattern.len() >= n && !pattern[..n].contains(&b'-')).then_some(n)
            }
            _ => {
                let mut i = 0;
                for _ in 0..self.count().unwrap_or(1) {
                    i += dashes(i);
                    if !one(i) {
                        return None;
                    }
                    i += 1;
                }
                Some(i + dashes(i))
            }
        }
    }
}

/// How many bytes at the start of `s` are one of `of`.
fn run(s: &[u8], of: &[u8]) -> usize {
    s.iter().take_while(|b| of.contains(b)).count()
}

// ---------------------------------------------------------------- reading

/// What the command line asks for.
#[derive(Debug, PartialEq)]
pub enum Asked {
    Run(Given),
    /// Something to print and nothing to do (`--help`, `--version`).
    Print(String),
    /// Wrong: what to say on standard error, with exit code 2.
    Wrong(String),
}

/// A command with its arguments, each checked against what the command takes.
#[derive(Debug, Default, PartialEq, Clone)]
pub struct Given {
    pub command: String,
    pub positional: Vec<String>,
    /// long option -> its values; of an option given twice, the last ones
    options: Vec<(&'static str, Vec<String>)>,
}

/// Why reading stops.
enum Stop {
    Print(String),
    Wrong(String),
}

struct Parser<'a> {
    prog: String,
    arguments: &'static [Argument],
    lang: &'a str,
}

/// An option as written: the argument it is (None: no such option), as spelled in full, its value
/// after `=` or stuck to a one-letter option.
type Match = (Option<&'static Argument>, String, Option<(bool, String)>);

static NEGATIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-\d+$|^-\d*\.\d+$").unwrap());

impl Parser<'_> {
    fn wrong(&self, message: &str) -> Stop {
        Stop::Wrong(format!("{}{}: error: {message}\n", self.usage(), self.prog))
    }

    fn wrong_at(&self, a: &Argument, message: &str) -> Stop {
        self.wrong(&format!("argument {}: {message}", a.name()))
    }

    fn named(&self, option: &str) -> Option<&'static Argument> {
        self.arguments.iter().find(|a| a.options.iter().any(|o| o == option))
    }

    /// None: it is no option but an argument.
    fn option(&self, s: &str) -> Option<Vec<Match>> {
        if !s.starts_with('-') || s.len() == 1 {
            return None;
        }
        if let Some(a) = self.named(s) {
            return Some(vec![(Some(a), s.to_string(), None)]);
        }
        let (head, value) = match s.split_once('=') {
            Some((h, v)) => (h, Some((true, v.to_string()))),
            None => (s, None),
        };
        if value.is_some()
            && let Some(a) = self.named(head)
        {
            return Some(vec![(Some(a), head.to_string(), value)]);
        }
        let mut found: Vec<Match> = Vec::new();
        let short: String = s.chars().take(2).collect();
        for a in self.arguments {
            for o in &a.options {
                if !s.starts_with("--") && *o == short {
                    found.push((Some(a), o.clone(), Some((false, s[short.len()..].to_string()))));
                } else if o.starts_with(head) {
                    found.push((Some(a), o.clone(), value.clone()));
                }
            }
        }
        if !found.is_empty() {
            return Some(found);
        }
        if NEGATIVE.is_match(s) || s.contains(' ') {
            return None;
        }
        Some(vec![(None, s.to_string(), None)])
    }

    /// Reads `args`; `take` gets each argument with its values. Returned is what no argument takes.
    fn read(&self, args: &[String], take: &mut dyn FnMut(&'static Argument, Vec<String>) -> Result<(), Stop>) -> Result<Vec<String>, Stop> {
        let mut pattern = Vec::new();
        let mut options: HashMap<usize, Vec<Match>> = HashMap::new();
        for (i, s) in args.iter().enumerate() {
            if pattern.contains(&b'-') {
                pattern.push(b'A');
            } else if s == "--" {
                pattern.push(b'-');
            } else if let Some(m) = self.option(s) {
                options.insert(i, m);
                pattern.push(b'O');
            } else {
                pattern.push(b'A');
            }
        }
        let mut seen: Vec<*const Argument> = Vec::new();
        let mut take = |a: &'static Argument, values: Vec<String>| {
            seen.push(a);
            let values = values.into_iter().map(|v| self.checked(a, v)).collect::<Result<_, _>>()?;
            if a.options.iter().any(|o| o == "--help") {
                return Err(Stop::Print(self.help()));
            }
            take(a, values)
        };
        let mut waiting: Vec<&'static Argument> = self.arguments.iter().filter(|a| a.options.is_empty()).collect();
        let mut positionals = |at: usize, take: &mut dyn FnMut(&'static Argument, Vec<String>) -> Result<(), Stop>| {
            let counts = shares(&waiting, &pattern[at..]);
            let mut at = at;
            for (a, n) in waiting.drain(..counts.len()).zip(counts) {
                let mut values = args[at..at + n].to_vec();
                let dashes = if a.kind() == "A..." { pattern[at] == b'-' } else { pattern[at..at + n].contains(&b'-') };
                if dashes && let Some(i) = values.iter().position(|v| v == "--") {
                    values.remove(i);
                }
                at += n;
                take(a, values)?;
            }
            Ok(at)
        };
        let mut extra = Vec::new();
        let mut at = 0;
        while let Some(next) = (at..args.len()).find(|i| options.contains_key(i)) {
            if at != next {
                let end = positionals(at, &mut take)?;
                if end > at {
                    at = end;
                    continue;
                }
                extra.extend_from_slice(&args[at..next]);
            }
            at = self.take_option(args, &pattern, next, &options[&next], &mut extra, &mut take)?;
        }
        at = positionals(at, &mut take)?;
        extra.extend_from_slice(&args[at..]);
        let missing: Vec<String> =
            self.arguments.iter().filter(|a| a.required && !seen.contains(&std::ptr::from_ref(*a))).map(Argument::name).collect();
        if !missing.is_empty() {
            return Err(self.wrong(&format!("the following arguments are required: {}", missing.join(", "))));
        }
        Ok(extra)
    }

    /// The option at `at`, with its values: where the next argument starts.
    fn take_option(
        &self,
        args: &[String],
        pattern: &[u8],
        at: usize,
        found: &[Match],
        extra: &mut Vec<String>,
        take: &mut dyn FnMut(&'static Argument, Vec<String>) -> Result<(), Stop>,
    ) -> Result<usize, Stop> {
        if found.len() > 1 {
            let names: Vec<&str> = found.iter().map(|m| m.1.as_str()).collect();
            return Err(self.wrong(&format!("ambiguous option: {} could match {}", args[at], names.join(", "))));
        }
        let (mut arg, mut spelled, mut value) = found[0].clone();
        let mut flags = Vec::new(); // `-vx`: -v and -x
        let mut end = at + 1;
        loop {
            let Some(a) = arg else {
                extra.push(args[at].clone());
                return Ok(at + 1);
            };
            let Some((equals, v)) = value else {
                let n = a.takes(&pattern[at + 1..]).ok_or_else(|| self.too_few(a))?;
                end += n;
                flags.push((a, args[at + 1..end].to_vec()));
                break;
            };
            match a.takes(b"A").ok_or_else(|| self.too_few(a))? {
                1 => {
                    flags.push((a, vec![v]));
                    break;
                }
                0 if !spelled.starts_with("--") && !v.is_empty() && !equals && !v.starts_with('-') => {
                    flags.push((a, Vec::new()));
                    spelled = format!("-{}", v.chars().next().unwrap_or_default());
                    arg = self.named(&spelled);
                    if arg.is_none() {
                        extra.push(format!("-{v}"));
                        break;
                    }
                    let rest = &v[spelled.len() - 1..];
                    value = match rest.strip_prefix('=') {
                        _ if rest.is_empty() => None,
                        Some(v) => Some((true, v.to_string())),
                        None => Some((false, rest.to_string())),
                    };
                }
                _ => return Err(self.wrong_at(a, &format!("ignored explicit argument {}", pytext::repr(&v)))),
            }
        }
        for (a, values) in flags {
            take(a, values)?;
        }
        Ok(end)
    }

    fn too_few(&self, a: &Argument) -> Stop {
        let message = match (a.count(), a.kind()) {
            (Some(1), _) => "expected 1 argument".into(),
            (Some(n), _) => format!("expected {n} arguments"),
            (_, "+") => "expected at least one argument".into(),
            _ => "expected one argument".to_string(),
        };
        self.wrong_at(a, &message)
    }

    /// A value as the command gets it.
    fn checked(&self, a: &Argument, v: String) -> Result<String, Stop> {
        if a.int {
            return whole_number(&v).ok_or_else(|| self.wrong_at(a, &format!("invalid int value: {}", pytext::repr(&v))));
        }
        match &a.choices {
            // of a command with its arguments, only the command
            Some(c) if a.kind() != "A..." && !c.contains(&v) => Err(self.no_choice(a, c, &v)),
            _ => Ok(v),
        }
    }

    fn no_choice(&self, a: &Argument, choices: &[String], v: &str) -> Stop {
        self.wrong_at(a, &format!("invalid choice: {} (choose from {})", pytext::repr(v), choices.join(", ")))
    }
}

/// How many arguments each of the first positional ones takes: as many of them as can be served.
fn shares(waiting: &[&Argument], pattern: &[u8]) -> Vec<usize> {
    'fewer: for n in (1..=waiting.len()).rev() {
        let mut counts = Vec::new();
        let mut at = 0;
        for a in &waiting[..n] {
            let Some(k) = a.takes(&pattern[at..]) else { continue 'fewer };
            counts.push(k);
            at += k;
        }
        if pattern.get(at) == Some(&b'O') {
            while counts.last() == Some(&0) {
                counts.pop();
            }
        }
        return counts;
    }
    Vec::new()
}

/// `int(v)`, written plainly.
fn whole_number(v: &str) -> Option<String> {
    let s = py_strip(v);
    let (sign, digits) = match s.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", s.strip_prefix('+').unwrap_or(s)),
    };
    let parts: Vec<&str> = digits.split('_').collect();
    if parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let all = parts.concat();
    let plain = all.trim_start_matches('0');
    Some(if plain.is_empty() { "0".into() } else { format!("{sign}{plain}") })
}

/// Reads the arguments after `octavo`.
pub fn read(args: &[String], lang: &str) -> Asked {
    let top = Parser { prog: "octavo".into(), arguments: &TABLES.arguments, lang };
    let mut given = Given::default();
    let mut unknown = Vec::new();
    let got = top.read(args, &mut |a, values| {
        if a.options.iter().any(|o| o == "--version") {
            return Err(Stop::Print(format!("octavo {VERSION}\n")));
        }
        let Some((name, rest)) = values.split_first() else { return Ok(()) };
        let Some(command) = TABLES.commands.iter().find(|c| c.name == *name) else {
            return Err(top.no_choice(a, a.choices.as_deref().unwrap_or_default(), name));
        };
        let p = Parser { prog: format!("octavo {name}"), arguments: &command.arguments, lang };
        given.command = name.clone();
        unknown = p.read(rest, &mut |a, values| {
            if a.options.is_empty() {
                given.positional.extend(values);
                return Ok(());
            }
            let long = a.long();
            match given.options.iter_mut().find(|(n, _)| *n == long) {
                Some((_, v)) if a.append => v.extend(values),
                Some((_, v)) => *v = values,
                None => given.options.push((long, values)),
            }
            Ok(())
        })?;
        Ok(())
    });
    let extra = match got {
        Err(Stop::Print(s)) => return Asked::Print(s),
        Err(Stop::Wrong(s)) => return Asked::Wrong(s),
        Ok(extra) => [extra, unknown].concat(),
    };
    if !extra.is_empty()
        && let Stop::Wrong(s) = top.wrong(&format!("unrecognized arguments: {}", extra.join(" ")))
    {
        return Asked::Wrong(s);
    }
    Asked::Run(given)
}

// ---------------------------------------------------------------- the help

static WIDTH: LazyLock<usize> = LazyLock::new(|| {
    let set = std::env::var("COLUMNS").ok().and_then(|c| c.trim().parse::<usize>().ok()).filter(|n| *n > 0);
    let screen = || terminal_size::terminal_size_of(std::io::stdout()).map(|(w, _)| usize::from(w.0)).filter(|n| *n > 0);
    set.or_else(screen).unwrap_or(80).saturating_sub(2)
});

fn len(s: &str) -> usize {
    s.chars().count()
}

fn say<'a>(t: &'a Text, lang: &str) -> &'a str {
    &t[usize::from(lang == "ja")]
}

/// The arguments of a command as `main` hands them on, its name first.
pub fn given(args: &[String]) -> Result<Given, String> {
    let (name, rest) = args.split_first().ok_or("no command")?;
    of(name, rest).ok_or_else(|| "arguments the command does not take".into())
}

/// The arguments of `command`; None when they are wrong.
pub fn of(command: &str, args: &[String]) -> Option<Given> {
    let all: Vec<String> = std::iter::once(command.to_string()).chain(args.iter().cloned()).collect();
    match read(&all, "en") {
        Asked::Run(given) if given.value("--config") != Some("") => Some(given),
        _ => None,
    }
}

impl Given {
    pub fn has(&self, option: &str) -> bool {
        self.many(option).is_some()
    }

    /// Whether no option but these (and `--config`) is given.
    pub fn only(&self, options: &[&str]) -> bool {
        self.options.iter().all(|(n, _)| *n == "--config" || options.contains(n))
    }

    /// All the values of an option.
    pub fn many(&self, option: &str) -> Option<&[String]> {
        self.options.iter().find(|(n, _)| *n == option).map(|(_, v)| v.as_slice())
    }

    /// The value of an option; empty where it may be left out and was.
    pub fn value(&self, option: &str) -> Option<&str> {
        self.many(option).map(|v| v.last().map_or("", String::as_str))
    }

    /// The value of an option, an empty one being none (Python's `if args.x:`).
    pub fn one(&self, option: &str) -> Option<&str> {
        self.value(option).filter(|v| !v.is_empty())
    }

    /// A whole number (`type=int`).
    pub fn number(&self, option: &str) -> Result<Option<usize>, String> {
        let read = |v: &str| v.parse().map_err(|_| "a number this octavo does not read".to_string());
        self.value(option).map(read).transpose()
    }

    pub fn config(&self) -> Option<&Path> {
        self.value("--config").map(Path::new)
    }

    pub fn load_config(&self) -> Result<Config, String> {
        Ok(cli_json::load_config(self.config(), None)?)
    }

    /// Refuses an option with an empty value.
    pub fn filled(self) -> Result<Given, String> {
        match self.options.iter().find(|(_, v)| v.last().is_some_and(String::is_empty)) {
            Some((name, _)) => Err(format!("an empty value of {name}")),
            None => Ok(self),
        }
    }

    /// The arguments again, each option in full (`--to=pdf`) and after the positional arguments (before
    /// them, with a `--`, where one of those could be taken for an option).
    pub fn plain(&self) -> Vec<String> {
        let mut out = vec![self.command.clone()];
        let dashes = self.positional.iter().any(|p| p.len() > 1 && p.starts_with('-') && !NEGATIVE.is_match(p));
        if !dashes {
            out.extend(self.positional.iter().cloned());
        }
        let arguments = TABLES.commands.iter().find(|c| c.name == self.command).map_or(&[][..], |c| &c.arguments);
        for (name, values) in &self.options {
            let many = arguments.iter().any(|a| {
                a.options.iter().any(|o| o == name) && (matches!(a.kind(), "*" | "+") || a.count().is_some_and(|n| n > 0))
            });
            let dash = values.len() == 1 && values[0].starts_with('-');
            if (many && !dash) || values.is_empty() {
                out.push(name.to_string());
                out.extend(values.iter().cloned());
            } else {
                out.extend(values.iter().map(|v| format!("{name}={v}")));
            }
        }
        if dashes {
            out.push("--".into());
            out.extend(self.positional.iter().cloned());
        }
        out
    }
}

/// `octavo args-dump …`: how the arguments after it are read, as JSON (internal, for the tests).
pub fn dump(args: &[String], lang: &str) {
    let out = match read(args, lang) {
        Asked::Run(given) => serde_json::json!({"run": given.plain()}),
        Asked::Print(s) => serde_json::json!({"print": s}),
        Asked::Wrong(s) => serde_json::json!({"wrong": s}),
    };
    println!("{out}");
}

impl Parser<'_> {
    fn is_top(&self) -> bool {
        std::ptr::eq(self.arguments, &TABLES.arguments[..])
    }

    fn usage(&self) -> String {
        const PREFIX: usize = "usage: ".len();
        let (options, positionals): (Vec<_>, Vec<_>) = self.arguments.iter().partition(|a| !a.options.is_empty());
        let options: Vec<String> = options
            .iter()
            .map(|a| if a.count() == Some(0) { format!("[{}]", a.options[0]) } else { format!("[{} {}]", a.options[0], a.shown()) })
            .collect();
        let positionals: Vec<String> = positionals
            .iter()
            .flat_map(|a| {
                let s = a.shown();
                if s.starts_with('[') { vec![s] } else { s.split(' ').map(str::to_string).collect() }
            })
            .collect();
        let all = [std::slice::from_ref(&self.prog), &options[..], &positionals[..]].concat().join(" ");
        if PREFIX + len(&all) <= *WIDTH {
            return format!("usage: {all}\n");
        }
        let lines = |parts: &[String], indent: usize, first: Option<usize>| -> Vec<String> {
            let mut out: Vec<String> = Vec::new();
            let mut line: Vec<&str> = Vec::new();
            let mut at = first.unwrap_or(indent) - 1;
            for p in parts {
                if at + 1 + len(p) > *WIDTH && !line.is_empty() {
                    out.push(line.join(" "));
                    line.clear();
                    at = indent - 1;
                }
                line.push(p);
                at += len(p) + 1;
            }
            if !line.is_empty() {
                out.push(line.join(" "));
            }
            let lead = " ".repeat(indent);
            let bare = usize::from(first.is_some());
            out.iter().enumerate().map(|(i, l)| if i < bare { l.clone() } else { format!("{lead}{l}") }).collect()
        };
        let prog = std::slice::from_ref(&self.prog);
        let out = if (PREFIX + len(&self.prog)) as f64 <= 0.75 * *WIDTH as f64 {
            let indent = PREFIX + len(&self.prog) + 1;
            // there is always --help
            let mut out = lines(&[prog, &options].concat(), indent, Some(PREFIX));
            out.extend(lines(&positionals, indent, None));
            out
        } else {
            let mut out = lines(&[&options[..], &positionals].concat(), PREFIX, None);
            if out.len() > 1 {
                out = lines(&options, PREFIX, None);
                out.extend(lines(&positionals, PREFIX, None));
            }
            out.insert(0, self.prog.clone());
            out
        };
        format!("usage: {}\n", out.join("\n"))
    }

    fn help(&self) -> String {
        // (how it is written, indent, help)
        let mut sections: [Vec<(String, usize, &str)>; 2] = [Vec::new(), Vec::new()];
        for a in self.arguments {
            let rows = &mut sections[usize::from(!a.options.is_empty())];
            rows.push((a.invocation(), 2, a.help.as_ref().map_or("", |h| say(h, self.lang))));
            if a.kind() == "A..." {
                rows.extend(TABLES.commands.iter().map(|c| (c.name.clone(), 4, say(&c.help, self.lang))));
            }
        }
        let longest = sections.iter().flatten().map(|(s, indent, _)| len(s) + indent).max().unwrap_or(0);
        let column = (longest + 2).min(24.min(WIDTH.saturating_sub(20).max(4)));
        let mut out = self.usage();
        if self.is_top() {
            out.push_str(&format!("\n{}\n", say(&TABLES.description, self.lang)));
        }
        for (title, rows) in ["positional arguments", "options"].iter().zip(&sections) {
            if rows.is_empty() {
                continue;
            }
            out.push_str(&format!("\n{title}:\n"));
            for (head, indent, text) in rows {
                let width = column.saturating_sub(indent + 2);
                out.push_str(&format!("{}{head}", " ".repeat(*indent)));
                let lines = wrap(text, WIDTH.saturating_sub(column).max(11));
                if lines.is_empty() {
                    out.push('\n');
                    continue;
                }
                let mut lead = if len(head) <= width {
                    " ".repeat(width - len(head) + 2)
                } else {
                    out.push('\n');
                    " ".repeat(column)
                };
                for l in lines {
                    out.push_str(&format!("{lead}{l}\n"));
                    lead = " ".repeat(column);
                }
            }
        }
        out
    }
}

/// Where a line may be broken: at spaces, after a hyphen inside a word, around a dash.
static PIECES: LazyLock<FancyRegex> = LazyLock::new(|| {
    const PUNCT: &str = r#"[\w!"'&.,?]"#;
    const LETTER: &str = r"[^\d\W]";
    FancyRegex::new(&format!(
        r"[ ]+|(?<={PUNCT})-{{2,}}(?=\w)|[^ ]+?(?:-(?:(?<={LETTER}{LETTER}-)|(?<={LETTER}-{LETTER}-))(?={LETTER}-?{LETTER})|(?=[ ]|\z)|(?<={PUNCT})(?=-{{2,}}\w))"
    ))
    .unwrap()
});

/// `textwrap.wrap`.
fn wrap(text: &str, width: usize) -> Vec<String> {
    wrap_hanging(text, width, width)
}

/// `textwrap.wrap` with room for `first` characters on the first line and `rest` on the others.
pub(crate) fn wrap_hanging(text: &str, first: usize, rest: usize) -> Vec<String> {
    let text = text.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    let mut pieces: Vec<Vec<char>> = Vec::new();
    let mut last = 0;
    for m in PIECES.find_iter(&text).flatten() {
        if m.start() > last {
            pieces.push(text[last..m.start()].chars().collect());
        }
        pieces.push(m.as_str().chars().collect());
        last = m.end();
    }
    if last < text.len() {
        pieces.push(text[last..].chars().collect());
    }
    pieces.reverse();
    let space = |p: &Vec<char>| p.iter().all(|c| *c == ' ');
    let mut lines: Vec<String> = Vec::new();
    while !pieces.is_empty() {
        if !lines.is_empty() && pieces.last().is_some_and(space) {
            pieces.pop();
        }
        let width = if lines.is_empty() { first } else { rest };
        let mut line: Vec<Vec<char>> = Vec::new();
        let mut used = 0;
        while let Some(p) = pieces.pop_if(|p| used + p.len() <= width) {
            used += p.len();
            line.push(p);
        }
        if let Some(p) = pieces.last_mut().filter(|p| p.len() > width) {
            // a word longer than a line (a Japanese sentence)
            let room = width - used;
            let hyphen = p[..room].iter().rposition(|c| *c == '-').filter(|h| p[..*h].iter().any(|c| *c != '-'));
            let end = hyphen.map_or(room, |h| h + 1);
            line.push(p.drain(..end).collect());
        }
        if line.last().is_some_and(space) {
            line.pop();
        }
        if !line.is_empty() {
            lines.push(line.into_iter().flatten().collect());
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(line: &str) -> Option<String> {
        let args: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        match read(&args, "en") {
            Asked::Run(given) => Some(given.plain().join(" ")),
            _ => None,
        }
    }

    // compared with Python itself on many more command lines: `RustArguments` in the Python suite
    #[test]
    fn every_way_to_write_an_option_reads_the_same() {
        for line in ["build a -tpdf --comp", "build a -t pdf --compile", "build --to=pdf a --compile", "build --to pdf --compile a"] {
            assert_eq!(plain(line).as_deref(), Some("build a --to=pdf --compile"), "{line}");
        }
        assert_eq!(plain("revise x --fine a b --line 3").as_deref(), Some("revise x --fine a b --lines=3"));
        assert_eq!(plain("writing --kind a --line 0_7 --kind b").as_deref(), Some("writing --kind=a --kind=b --line=7"));
        assert_eq!(plain("docs -- -x").as_deref(), Some("docs -- -x"));
        for wrong in ["", "nothing", "build --to", "build --no", "build --json=1", "new paper", "csl get a b", "writing --line x"] {
            assert_eq!(plain(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn lines_break_as_textwrap_breaks_them() {
        assert_eq!(wrap("a well-known  thing -- here", 12), ["a well-known", "thing --", "here"]);
        assert_eq!(wrap("a well-known thing", 8), ["a well-", "known", "thing"]);
        assert_eq!(wrap("日本語の長い文は字数で折る", 5), ["日本語の長", "い文は字数", "で折る"]);
        assert!(wrap("  ", 5).is_empty());
    }
}
