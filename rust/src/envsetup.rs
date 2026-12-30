//! `octavo env` (a project's `.venv` and renv) and `octavo setup --r-editor` (the R packages Quarto and
//! VS Code's R extension need, in the user's own library).
//!
//! Ported from `octavo/envsetup.py`. The R texts are copies of the ones there; the test `RustAnalysis`
//! compares what Rscript is given by both. uv and R write straight to our output, so the reader sees
//! them at work.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode};

use crate::argparse;
use crate::build::templates;
use crate::analysis::{R_FUNCTIONS_TAIL, R_REPOS, TempRScript, which};
use crate::cli_json::{analysis_engines, analysis_units, tr, tr_pairs};
use crate::config;
use crate::i18n;
use crate::prepare::preprocess::py_strip;

const R_SCRIPT_TAIL: &str = r#"
if (!requireNamespace("renv", quietly = TRUE)) {
  lib <- Sys.getenv("R_LIBS_USER")
  dir.create(lib, recursive = TRUE, showWarnings = FALSE)
  .libPaths(c(lib, .libPaths()))
  install.packages("renv", lib = lib)
}
changed <- FALSE
if (file.exists("renv.lock")) {
  renv::restore(prompt = FALSE)
} else if (!file.exists("renv/activate.R")) {
  renv::init(restart = FALSE)
  changed <- TRUE
}
need <- c(@@NEEDS@@)
miss <- need[!vapply(need, requireNamespace, logical(1), quietly = TRUE)]
# .qmd などが使っているのに入っていないもの（記録のあとで足した .qmd や、外から持ち込んだ .qmd）
miss <- unique(c(miss, octavo_missing(".")))
if (length(miss)) {
  if (length(octavo_install(miss))) changed <- TRUE
}
if (changed || !file.exists("renv.lock")) renv::snapshot(prompt = FALSE)
"#;

const R_EDITOR_SCRIPT_TAIL: &str = r#"
lib <- path.expand(Sys.getenv("R_LIBS_USER"))
dir.create(lib, recursive = TRUE, showWarnings = FALSE)
repos <- octavo_repos()
# Ubuntu などで Posit Package Manager を向いているなら、Linux 用のビルド済みを取る（renv が
# プロジェクトの中でしているのと同じ）。ソースからだと開発用のライブラリ（libuv など）が要る
os <- if (file.exists("/etc/os-release")) readLines("/etc/os-release", warn = FALSE) else ""
code <- sub("^VERSION_CODENAME=", "", grep("^VERSION_CODENAME=", os, value = TRUE))
if (length(code) == 1L && nzchar(code) && grepl("packagemanager.posit.co/cran/", repos[["CRAN"]], fixed = TRUE) &&
    !grepl("__linux__", repos[["CRAN"]], fixed = TRUE)) {
  repos[["CRAN"]] <- sub("/cran/", paste0("/cran/__linux__/", code, "/"), repos[["CRAN"]], fixed = TRUE)
  options(HTTPUserAgent = sprintf("R/%s R (%s)", getRversion(),
    paste(getRversion(), R.version$platform, R.version$arch, R.version$os)))
}
# renv の中では R 本体のライブラリ（.Library）と足したライブラリしか見えない。サイトライブラリに
# ある依存（callr など）も含めて、利用者のライブラリに全部そろえる
ap <- available.packages(repos = repos)
want <- c("knitr", "rmarkdown", "languageserver")
deps <- unique(c(want, unlist(tools::package_dependencies(
  want, db = ap, recursive = TRUE, which = c("Depends", "Imports", "LinkingTo")))))
base <- rownames(installed.packages(lib.loc = .Library))
need <- setdiff(deps, c(base, rownames(installed.packages(lib.loc = lib))))
if (length(need)) {
  install.packages(need, lib = lib, repos = repos)
} else {
  cat("   installed: knitr, rmarkdown, languageserver\n")
}
.libPaths(lib, include.site = FALSE)   # renv と同じ見え方（R 本体 + これだけ）で読めるか
ok <- all(vapply(want, requireNamespace, logical(1), quietly = TRUE))
cat("library: ", normalizePath(lib, winslash = "/", mustWork = FALSE), "\n", sep = "")
quit(save = "no", status = if (ok) 0 else 1)
"#;

/// What Quarto needs to render a `.qmd` with R.
const R_NEEDS: [&str; 2] = ["knitr", "rmarkdown"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Env { config: Option<PathBuf> },
    REditor,
    Tools(Tools),
}

/// `octavo setup`: what is asked of the installer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    with_pandoc: bool,
    with_tex: bool,
    no_quarto: bool,
    no_r: bool,
    check: bool,
}

#[cfg(windows)]
const SCRIPT: (&str, &[u8]) = ("setup.ps1", include_bytes!("../../setup.ps1"));
#[cfg(not(windows))]
const SCRIPT: (&str, &[u8]) = ("setup.sh", include_bytes!("../../setup.sh"));

/// The installer, and whether it is a clone's (it then links the clone's octavo): the file of the
/// clone or the package this binary is in, else the one inside it.
fn installer() -> Option<(PathBuf, bool)> {
    let exe = std::env::current_exe().unwrap_or_default();
    for root in templates::repo_roots() {
        let script = root.join(SCRIPT.0);
        // (not the folder it was compiled in, once the binary has been moved elsewhere)
        if exe.starts_with(&root) && script.is_file() {
            return Some((script, root.join("rust").join("Cargo.toml").is_file()));
        }
    }
    templates::materialize_embedded(SCRIPT.0, SCRIPT.1).map(|p| (p, false))
}

/// `octavo setup` (`cli.cmd_setup`): the installer does the work.
fn tools(t: &Tools, lang: &str) -> ExitCode {
    let stop = |why: &str| {
        eprintln!("{}", tr(why, lang));
        ExitCode::from(1)
    };
    let mut cmd;
    let flags: [(bool, &str); 5];
    let version;
    if cfg!(windows) {
        if t.with_tex {
            return stop(
                "On Windows, octavo setup does not install TeX. Install MiKTeX or TeX Live yourself if you need LaTeX / Beamer.",
            );
        }
        cmd = ProcessCommand::new("powershell");
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
        flags = [
            (t.with_pandoc, "-WithPandoc"),
            (false, ""),
            (t.no_quarto, "-NoQuarto"),
            (t.no_r, "-NoR"),
            (t.check, "-Check"),
        ];
        version = "-OctavoVersion";
    } else {
        let Some(bash) = which("bash") else {
            return stop("setup.sh or bash is missing, so this cannot run here");
        };
        cmd = ProcessCommand::new(bash);
        flags = [
            (t.with_pandoc, "--with-pandoc"),
            (t.with_tex, "--with-tex"),
            (t.no_quarto, "--no-quarto"),
            (t.no_r, "--no-r"),
            (t.check, "--check"),
        ];
        version = "--octavo-version";
    }
    let Some((script, clone)) = installer() else {
        return stop(if cfg!(windows) {
            "setup.ps1 is missing, so this cannot run here"
        } else {
            "setup.sh or bash is missing, so this cannot run here"
        });
    };
    cmd.arg(script).args(flags.iter().filter(|(on, _)| *on).map(|(_, f)| f));
    if !clone {
        // the command line too, in the version that is running
        cmd.args([version, crate::VERSION]);
    }
    match cmd.status() {
        Ok(s) => s.code().and_then(|c| u8::try_from(c).ok()).map_or(ExitCode::FAILURE, ExitCode::from),
        Err(e) => stop(&e.to_string()),
    }
}

pub fn parse_args(args: &[String]) -> Option<Command> {
    let a = argparse::given(args).ok()?;
    match a.command.as_str() {
        "env" => Some(Command::Env { config: a.config().map(Path::to_path_buf) }),
        "setup" if a.has("--r-editor") => Some(Command::REditor),
        "setup" => Some(Command::Tools(Tools {
            with_pandoc: a.has("--with-pandoc"),
            with_tex: a.has("--with-tex"),
            no_quarto: a.has("--no-quarto"),
            no_r: a.has("--no-r"),
            check: a.has("--check"),
        })),
        _ => None,
    }
}

/// Flushed at once: the lines must not change places with what uv and R write.
fn say(msg: &str) {
    println!("{msg}");
    let _ = io::stdout().flush();
}

fn call(cmd: &mut ProcessCommand, shown: &str, lang: &str) -> bool {
    say(&format!("  $ {shown}"));
    match cmd.status() {
        Ok(status) => status.success(),
        Err(e) => {
            say(&format!("  {}", tr_pairs("cannot run it: {why}", lang, &[("why", &e.to_string())])));
            false
        }
    }
}

/// Whether the file lists anything (the template has comments only).
fn has_requirements(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| {
        String::from_utf8_lossy(&bytes).lines().any(|line| {
            let s = py_strip(line);
            !s.is_empty() && !s.starts_with('#')
        })
    })
}

/// Make `.venv` and install requirements.txt; `None` without uv.
fn python_env(root: &Path, lang: &str) -> Option<bool> {
    say("\n== Python (.venv)");
    let Some(uv) = which("uv") else {
        say(&format!("  {}", tr("uv is not installed, so this was skipped. octavo setup installs it", lang)));
        return None;
    };
    let venv = root.join(".venv");
    let mut ok = true;
    if venv.exists() {
        say(&format!("  {}", tr(".venv is already there", lang)));
    } else {
        ok = call(ProcessCommand::new(&uv).arg("venv").arg(&venv).current_dir(root), "uv venv .venv", lang);
    }
    let req = root.join("requirements.txt");
    if ok && has_requirements(&req) {
        ok = call(
            ProcessCommand::new(&uv)
                .args(["pip", "install", "-r"])
                .arg(&req)
                .env("VIRTUAL_ENV", &venv)
                .current_dir(root),
            "uv pip install -r requirements.txt",
            lang,
        );
    } else if ok {
        say(&format!(
            "  {}",
            tr("requirements.txt lists nothing yet: add a package there, then run this again", lang)
        ));
    }
    Some(ok)
}

/// Run an R text from a file (`-e` with several lines loses its quotes on Windows).
fn call_r(rscript: &Path, prefix: &str, text: &str, cwd: &Path, shown: &str, lang: &str) -> bool {
    match TempRScript::create(prefix, text) {
        Ok(script) => call(ProcessCommand::new(rscript).arg(&script.path).current_dir(cwd), shown, lang),
        Err(e) => {
            say(&format!("  {}", tr_pairs("cannot run it: {why}", lang, &[("why", &e.to_string())])));
            false
        }
    }
}

/// Set up renv with knitr and rmarkdown; `None` without R.
fn r_env(root: &Path, lang: &str) -> Option<bool> {
    say("\n== R (renv)");
    let Some(rscript) = which("Rscript") else {
        say(&format!("  {}", tr("R is not installed, so this was skipped. octavo setup installs it", lang)));
        return None;
    };
    let needs = R_NEEDS.map(|p| format!("\"{p}\"")).join(", ");
    let text = format!("{R_REPOS}{R_FUNCTIONS_TAIL}{}", R_SCRIPT_TAIL.replace("@@NEEDS@@", &needs));
    let shown = format!("Rscript <renv::init() / restore(), then {}>", R_NEEDS.join(", "));
    let ok = call_r(&rscript, "octavo-env-", &text, root, &shown, lang);
    if ok {
        say(&format!(
            "  {}",
            tr(
                "If renv::status() says \"out-of-sync\" only for packages the code does not use (MASS or boot, which come with R, or ones you stopped using), that is harmless: nothing is missing.",
                lang,
            )
        ));
    }
    Some(ok)
}

fn env(config: Option<&Path>, lang: &str) -> Result<ExitCode, &'static str> {
    let cfg = config::load(config).map_err(|_| "config::load refused")?;
    if analysis_units(&cfg)?.is_empty() {
        say(&tr_pairs(
            "There is no analysis in this project, so there is nothing to set up. Add one with: {cmd}",
            lang,
            &[("cmd", "octavo new analysis <name>")],
        ));
        return Ok(ExitCode::SUCCESS);
    }
    // A project with Python analyses only does not need renv
    let with_r = analysis_engines(&cfg)?.contains("r");
    let mut results = vec![python_env(&cfg.root, lang)];
    if with_r {
        results.push(r_env(&cfg.root, lang));
    }
    if results.contains(&Some(false)) {
        say(&format!("\n{}", tr("Something failed (see above). Fix it and run octavo env again.", lang)));
        return Ok(ExitCode::from(1));
    }
    if results.iter().all(Option::is_none) {
        let msg = if with_r {
            "Neither uv nor R is installed. Run octavo setup first."
        } else {
            "uv is not installed. Run octavo setup first."
        };
        say(&format!("\n{}", tr(msg, lang)));
        return Ok(ExitCode::from(1));
    }
    let msg = if with_r {
        "The analysis environment is ready. Commit requirements.txt and renv.lock."
    } else {
        "The analysis environment is ready. Commit requirements.txt."
    };
    say(&format!("\n{}", tr(msg, lang)));
    Ok(ExitCode::SUCCESS)
}

fn r_editor(lang: &str) -> Result<ExitCode, &'static str> {
    let Some(rscript) = which("Rscript") else {
        say(tr("R is not installed, so this was skipped. octavo setup installs it", lang));
        return Ok(ExitCode::from(1));
    };
    // In the home folder: outside any renv project
    let home = std::env::home_dir().ok_or("no home folder")?;
    let ok = call_r(
        &rscript,
        "octavo-r-editor-",
        &format!("{R_REPOS}{R_EDITOR_SCRIPT_TAIL}"),
        &home,
        "Rscript <install.packages(c(\"knitr\", \"rmarkdown\", \"languageserver\")) into R_LIBS_USER>",
        lang,
    );
    say(tr(
        if ok {
            "knitr, rmarkdown and languageserver are in your own R library. In VS Code, add that library to the R extension's r.libPaths so renv projects find languageserver too."
        } else {
            "Could not install them (see above)."
        },
        lang,
    ));
    Ok(if ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// `Err` only before anything ran.
pub fn run(cmd: &Command) -> Result<ExitCode, &'static str> {
    let lang = i18n::language();
    match cmd {
        Command::Env { config } => env(config.as_deref(), lang),
        Command::REditor => r_editor(lang),
        Command::Tools(t) => Ok(tools(t, lang)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_script_installs_project_dependencies() {
        assert!(R_SCRIPT_TAIL.contains("octavo_missing(\".\")"));
    }

    #[test]
    fn r_scripts_choose_cran_via_octavo_repos() {
        for code in [R_FUNCTIONS_TAIL, R_EDITOR_SCRIPT_TAIL] {
            assert!(code.contains("octavo_repos()"));
            assert!(!code.contains("repos <- c(CRAN = \"https://cloud.r-project.org\")"));
        }
        // Keep the non-Linux PPM URL in R_REPOS so renv.lock stays portable.
        assert!(R_REPOS.contains("packagemanager.posit.co/cran/latest"));
        assert!(!R_REPOS.contains("__linux__"));
    }

    #[test]
    fn setup_scripts_install_languageserver_the_same_way() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let full = format!("{R_REPOS}{R_EDITOR_SCRIPT_TAIL}");
        let code = full.trim();
        let sh = std::fs::read_to_string(repo.join("setup.sh")).unwrap().replace("\r\n", "\n"); // (Windows checks it out so)
        let sh_start = sh.find("R_EDITOR='").expect("R_EDITOR in setup.sh") + "R_EDITOR='".len();
        let sh_end = sh[sh_start..].find("'\n").expect("end of R_EDITOR") + sh_start;
        assert_eq!(sh[sh_start..sh_end].trim(), code);

        let ps_raw = std::fs::read_to_string(repo.join("setup.ps1")).unwrap();
        let ps = ps_raw.strip_prefix('\u{feff}').unwrap_or(&ps_raw).replace("\r\n", "\n");
        let ps_anchor = ps.find("octavo-r-editor.R'").expect("octavo-r-editor.R in setup.ps1");
        let ps_here = ps[ps_anchor..].find("@'\n").expect("here-string start") + ps_anchor + "@'\n".len();
        let ps_end = ps[ps_here..].find("\n'@").expect("here-string end") + ps_here;
        assert_eq!(ps[ps_here..ps_end].trim(), code);
        assert!(code.contains("include.site = FALSE"));
        assert!(code.contains("package_dependencies"));
    }

    #[test]
    fn requirements_with_only_comments_list_nothing() {
        let dir = std::env::temp_dir().join(format!("octavo-env-req-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let req = dir.join("requirements.txt");
        std::fs::write(&req, "# comment\n\n  # indented\n").unwrap();
        assert!(!has_requirements(&req));
        assert!(!has_requirements(&dir.join("nope.txt")));
        std::fs::write(&req, "# comment\npandas==2.3.1\n").unwrap();
        assert!(has_requirements(&req));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
