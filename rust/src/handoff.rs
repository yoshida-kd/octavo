//! Handing a command this binary does not have yet to the Python `octavo`.
//!
//! The Python CLI is looked for in this order:
//!
//! 1. `OCTAVO_PYTHON_CLI`: its command (a path, or a command line such as `python3 /x/bin/octavo`)
//! 2. a clone of Octavo holding this binary (`<clone>/bin/octavo`, as when built in `rust/target/`),
//!    so a development build runs the clone's Python, not an installed older one
//! 3. another `octavo` on PATH
//! 4. `python3 -m octavo` (on Windows `py -3` / `python`), if that Python has the package
//!
//! The arguments, standard input and output pass unchanged, and the exit code comes back. On Unix
//! the process is replaced (exec), so a long-running command such as `preview-server` talks to
//! its caller directly.
//!
//! Another `octavo` on PATH may be this binary again (or another copy of it, from the editor
//! extension and from pip). So every Rust octavo that hands a command on adds itself to
//! `OCTAVO_HANDOFF_SKIP`, and none hands to an executable listed there: the search ends.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::i18n::t;

thread_local! {
    static WHY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static HINT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub const SKIP_VAR: &str = "OCTAVO_HANDOFF_SKIP";
pub const CLI_VAR: &str = "OCTAVO_PYTHON_CLI";
/// Exit code when no Python `octavo` can be found or started; the VS Code extension reads it
/// to offer installing the Python part.
pub const NO_PYTHON_EXIT: u8 = 69;

/// One way to start the Python CLI: the command line before the user's arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub argv: Vec<OsString>,
    /// Ask the Python first whether it has the package (`python -m octavo`).
    pub probe: bool,
}

impl Candidate {
    fn of(argv: &[&OsStr]) -> Self {
        Candidate { argv: argv.iter().map(|s| s.to_os_string()).collect(), probe: false }
    }
}

/// What the search looks at, so the tests can give their own.
pub struct Look<'a> {
    pub env: &'a dyn Fn(&str) -> Option<OsString>,
    pub is_file: &'a dyn Fn(&Path) -> bool,
    /// The same file, whatever the path (symbolic links resolved). None if it is not there.
    pub canonical: &'a dyn Fn(&Path) -> Option<PathBuf>,
    /// This binary.
    pub exe: PathBuf,
    pub windows: bool,
}

/// Executables already tried (this binary and the Rust octavos before it).
pub fn skipped(look: &Look) -> HashSet<PathBuf> {
    let mut set: HashSet<PathBuf> = (look.env)(SKIP_VAR)
        .map(|v| std::env::split_paths(&v).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|p| (look.canonical)(&p).unwrap_or(p))
        .collect();
    set.insert((look.canonical)(&look.exe).unwrap_or_else(|| look.exe.clone()));
    set
}

/// The ways to start the Python CLI, best first.
pub fn candidates(look: &Look) -> Vec<Candidate> {
    let skip = skipped(look);
    let usable = |p: &Path| {
        (look.is_file)(p) && !skip.contains(&(look.canonical)(p).unwrap_or_else(|| p.to_path_buf()))
    };
    let mut out = Vec::new();

    // 1. Named by the user
    if let Some(v) = (look.env)(CLI_VAR).filter(|v| !v.is_empty()) {
        let whole = PathBuf::from(&v);
        if (look.is_file)(&whole) {
            if usable(&whole) {
                out.push(Candidate::of(&[whole.as_os_str()]));
            }
        } else {
            let words: Vec<OsString> =
                v.to_string_lossy().split_whitespace().map(OsString::from).collect();
            if !words.is_empty() {
                out.push(Candidate { argv: words, probe: false });
            }
        }
    }

    // 2. The clone this binary was built in
    for dir in look.exe.parent().into_iter().flat_map(Path::ancestors) {
        let script = dir.join("bin").join("octavo");
        if (look.is_file)(&script) && (look.is_file)(&dir.join("octavo").join("cli.py")) {
            if look.windows {
                out.push(Candidate::of(&[OsStr::new("python"), script.as_os_str()]));
            } else {
                out.push(Candidate::of(&[script.as_os_str()]));
            }
            break;
        }
    }

    // 3. Another octavo on PATH
    let names: &[&str] =
        if look.windows { &["octavo.exe", "octavo.cmd", "octavo.bat"] } else { &["octavo"] };
    if let Some(path) = (look.env)("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in names {
                let p = dir.join(name);
                if usable(&p) {
                    out.push(Candidate::of(&[p.as_os_str()]));
                }
            }
        }
    }

    // 4. The package in a Python on PATH
    let pythons: &[&[&str]] = if look.windows {
        &[&["py", "-3"], &["python"]]
    } else {
        &[&["python3"], &["python"]]
    };
    for py in pythons {
        let mut argv: Vec<OsString> = py.iter().map(OsString::from).collect();
        argv.extend([OsString::from("-m"), OsString::from("octavo")]);
        out.push(Candidate { argv, probe: true });
    }
    out
}

/// The value of OCTAVO_HANDOFF_SKIP for the Python CLI (and any octavo it starts).
fn skip_value(look: &Look) -> OsString {
    let mut list: Vec<PathBuf> = skipped(look).into_iter().collect();
    list.sort();
    std::env::join_paths(list).unwrap_or_default()
}

/// Does this Python have the octavo package?
fn has_package(python: &[OsString]) -> bool {
    let (head, rest) = python.split_first().expect("a command");
    // argv without the trailing `-m octavo`
    let base = &rest[..rest.len().saturating_sub(2)];
    Command::new(head)
        .args(base)
        .args(["-c", "import octavo.cli"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The command word, for messages (the first argument that is not an option or its value).
fn command_word(args: &[String]) -> &str {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "-c" || a == "--config" {
            it.next();
        } else if !a.starts_with('-') {
            return a;
        }
    }
    ""
}

pub fn spawn_python_cli(
    args: &[String],
    extra_env: &[(&str, &str)],
) -> Result<std::process::Child, String> {
    let look = Look {
        env: &|k| std::env::var_os(k),
        is_file: &|p| p.is_file(),
        canonical: &|p| std::fs::canonicalize(p).ok(),
        exe: std::env::current_exe().unwrap_or_default(),
        windows: cfg!(windows),
    };
    let skip = skip_value(&look);
    let mut last_error = None;
    for c in candidates(&look) {
        if c.probe && !has_package(&c.argv) {
            continue;
        }
        let (head, rest) = c.argv.split_first().expect("a command");
        let mut cmd = Command::new(head);
        cmd.args(rest)
            .args(args)
            .env(SKIP_VAR, &skip)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        match cmd.spawn() {
            Ok(child) => return Ok(child),
            Err(e) => last_error = Some((head.to_string_lossy().into_owned(), e)),
        }
    }
    match last_error {
        Some((command, error)) => Err(format!("could not run {command}: {error}")),
        None => Err("Python octavo was not found".to_string()),
    }
}

/// What to tell the user in place of the reason, should there be no Python octavo.
pub fn hint(text: String) {
    HINT.with_borrow_mut(|h| *h = Some(text));
}

/// With `OCTAVO_RUST_WHY=1`: why the command goes to Python (not when it ends here, see `run`).
pub fn explain(why: &str) {
    WHY.with_borrow_mut(|w| *w = why.to_string());
    if std::env::var_os("OCTAVO_RUST_WHY").is_some() && !crate::config::has_said() {
        eprintln!("octavo (rust): handed to Python: {why}");
    }
}

pub fn run(args: &[String]) -> ExitCode {
    if let Some(why) = crate::config::take_said() {
        // the settings are wrong, and Python would say the same
        eprintln!("{why}");
        return ExitCode::from(1);
    }
    let look = Look {
        env: &|k| std::env::var_os(k),
        is_file: &|p| p.is_file(),
        canonical: &|p| std::fs::canonicalize(p).ok(),
        exe: std::env::current_exe().unwrap_or_default(),
        windows: cfg!(windows),
    };
    let skip = skip_value(&look);
    let mut last_error = None;
    for c in candidates(&look) {
        if c.probe && !has_package(&c.argv) {
            continue;
        }
        let (head, rest) = c.argv.split_first().expect("a command");
        let mut cmd = Command::new(head);
        cmd.args(rest).args(args).env(SKIP_VAR, &skip);
        match start(cmd) {
            Ok(code) => return code,
            Err(e) => last_error = Some((head.to_string_lossy().into_owned(), e)),
        }
    }
    if let Some(hint) = HINT.take() {
        eprintln!("{hint}");
        return ExitCode::from(NO_PYTHON_EXIT);
    }
    let why = WHY.take();
    if !why.is_empty() {
        // a command of this octavo stopped at something odd (a file that cannot be written, a setting of
        // the wrong kind): the Python octavo might still do it, but there is none
        eprintln!("{}", t("`octavo {command}` could not be done: {why}",
                          &[("command", command_word(args)), ("why", &why)]));
        return ExitCode::from(NO_PYTHON_EXIT);
    }
    if let Some((command, error)) = last_error {
        eprintln!("{}", t("could not run {command}: {error}",
                          &[("command", &command), ("error", &error.to_string())]));
    }
    eprintln!("{}", t(
        "`octavo {command}` is not in this octavo yet, and the Python octavo that has it was not found.",
        &[("command", command_word(args))]));
    eprintln!("{}", t("Install it with: {install}   (or set OCTAVO_PYTHON_CLI to its command)",
                      &[("install", "uv tool install octavo-kit")]));
    ExitCode::from(NO_PYTHON_EXIT)
}

/// Run it in place of this process (Unix); returns only if it could not be started.
#[cfg(unix)]
fn start(mut cmd: Command) -> std::io::Result<ExitCode> {
    use std::os::unix::process::CommandExt;
    Err(cmd.exec())
}

/// Run it and pass its exit code on (Windows has no exec).
#[cfg(not(unix))]
fn start(mut cmd: Command) -> std::io::Result<ExitCode> {
    let status = cmd.status()?;
    Ok(ExitCode::from(status.code().unwrap_or(1).clamp(0, 255) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct World {
        env: HashMap<String, OsString>,
        files: HashSet<PathBuf>,
        links: HashMap<PathBuf, PathBuf>,
    }

    impl World {
        fn new(files: &[&str]) -> Self {
            World {
                env: HashMap::new(),
                files: files.iter().map(PathBuf::from).collect(),
                links: HashMap::new(),
            }
        }
        fn set(mut self, k: &str, v: &str) -> Self {
            self.env.insert(k.into(), v.into());
            self
        }
        fn link(mut self, from: &str, to: &str) -> Self {
            self.links.insert(from.into(), to.into());
            self
        }
        fn found(&self, exe: &str) -> Vec<Vec<String>> {
            let env = |k: &str| self.env.get(k).cloned();
            let is_file = |p: &Path| self.files.contains(p);
            let canonical = |p: &Path| {
                let p = self.links.get(p).cloned().unwrap_or_else(|| p.to_path_buf());
                self.files.contains(&p).then_some(p)
            };
            let look = Look { env: &env, is_file: &is_file, canonical: &canonical,
                              exe: exe.into(), windows: false };
            candidates(&look)
                .into_iter()
                .filter(|c| !c.probe)
                // Windows joins a found folder and the name with `\`; compared as written here
                .map(|c| c.argv.iter().map(|a| a.to_string_lossy().replace('\\', "/")).collect())
                .collect()
        }
    }

    fn joined(paths: &[&str]) -> String {
        std::env::join_paths(paths).unwrap().to_string_lossy().into_owned()
    }

    #[test]
    fn another_octavo_on_path_but_never_this_one() {
        let w = World::new(&["/rust/octavo", "/py/bin/octavo"])
            .set("PATH", &joined(&["/rust", "/py/bin"]));
        assert_eq!(w.found("/rust/octavo"), vec![vec!["/py/bin/octavo"]]);
    }

    #[test]
    fn a_link_to_this_binary_is_this_binary() {
        let w = World::new(&["/opt/octavo/octavo", "/home/u/.local/bin/octavo"])
            .link("/home/u/.local/bin/octavo", "/opt/octavo/octavo")
            .set("PATH", "/home/u/.local/bin");
        assert!(w.found("/opt/octavo/octavo").is_empty());
    }

    #[test]
    fn rust_octavos_already_tried_are_not_tried_again() {
        // the extension's copy handed on to pip's copy, which must not hand back
        let w = World::new(&["/ext/octavo", "/pip/octavo", "/py/octavo"])
            .set("PATH", &joined(&["/ext", "/pip", "/py"]))
            .set(SKIP_VAR, "/ext/octavo");
        assert_eq!(w.found("/pip/octavo"), vec![vec!["/py/octavo"]]);
    }

    #[test]
    fn the_named_cli_comes_first_and_may_be_a_command_line() {
        let w = World::new(&["/py/octavo", "/x/octavo"])
            .set("PATH", "/py")
            .set(CLI_VAR, "/x/octavo");
        assert_eq!(w.found("/rust/octavo")[0], vec!["/x/octavo"]);
        let w = World::new(&[]).set(CLI_VAR, "python3 /repo/bin/octavo");
        assert_eq!(w.found("/rust/octavo")[0], vec!["python3", "/repo/bin/octavo"]);
        // naming this binary itself does not loop
        let w = World::new(&["/rust/octavo"]).set(CLI_VAR, "/rust/octavo");
        assert!(w.found("/rust/octavo").is_empty());
    }

    #[test]
    fn a_build_inside_a_clone_uses_the_clone() {
        let w = World::new(&["/repo/bin/octavo", "/repo/octavo/cli.py", "/old/octavo"])
            .set("PATH", "/old");
        assert_eq!(w.found("/repo/rust/target/release/octavo"),
                   vec![vec!["/repo/bin/octavo"], vec!["/old/octavo"]]);
    }

    #[test]
    fn python_with_the_package_is_the_last_resort() {
        let env = |_: &str| None;
        let is_file = |_: &Path| false;
        let canonical = |_: &Path| None;
        let look = Look { env: &env, is_file: &is_file, canonical: &canonical,
                          exe: "/rust/octavo".into(), windows: false };
        let c = candidates(&look);
        assert!(c.iter().all(|c| c.probe));
        assert_eq!(c[0].argv, vec![OsString::from("python3"), "-m".into(), "octavo".into()]);
    }

    #[test]
    fn the_command_word_skips_options() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(command_word(&v(&["-c", "x", "build"])), "build");
        assert_eq!(command_word(&v(&["--json"])), "");
        assert_eq!(command_word(&v(&["build", "paper"])), "build");
    }

    #[test]
    fn missing_python_uses_dedicated_exit_code() {
        assert_eq!(NO_PYTHON_EXIT, 69);
    }
}
