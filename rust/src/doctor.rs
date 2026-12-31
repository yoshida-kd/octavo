//! Native Rust implementation of `octavo doctor` and `octavo doctor --json`.
//!
//! Ported from `octavo/doctor.py`, `octavo/sharedenv.py`, and `octavo/zotero.py::credential_sources`.
//! Independent tool probes run in parallel threads with timeouts, then findings are assembled in
//! Python's exact key and line order. Secret values from the shared settings file are never stored
//! or printed.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode};
use std::sync::LazyLock;
use std::thread;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use crate::argparse;
#[cfg(any(all(not(target_os = "macos"), not(windows)), test))]
use crate::analysis::R_SYSLIBS;
use crate::analysis::{decode_text, run_with_timeout, which};
use crate::build::FONTS;
use crate::build::templates::cached_csl_stems;
use crate::cli_json::{py_json_dumps, tr, tr_pairs, tr_slots};
use crate::i18n;
use crate::prepare::preprocess::py_strip;
use crate::typeset;

// ---------------------------------------------------------------- CLI parsing

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub verbose: bool,
    pub json: bool,
}

/// Parse arguments after `doctor`. `None` for anything beyond `--verbose`/`-v` and `--json`.
pub fn parse_args(args: &[String]) -> Option<Args> {
    let a = argparse::of("doctor", args)?;
    Some(Args { verbose: a.has("--verbose"), json: a.has("--json") })
}

// ---------------------------------------------------------------- constants & tables

/// Typst version compiled into this binary (`rust/Cargo.toml`).
const TYPST_IN_RUST: &str = "0.15.1";
const SETUP_CMD: &str = "octavo setup";

const R_RENV_CHECK: &str = r#"cat(requireNamespace("renv", quietly = TRUE))"#;

const R_EDITOR_CHECK: &str = r#"k <- all(vapply(c("knitr", "rmarkdown"), requireNamespace, logical(1), quietly = TRUE)); lib <- path.expand(Sys.getenv("R_LIBS_USER")); .libPaths(lib, include.site = FALSE); cat(k, normalizePath(lib, winslash = "/", mustWork = FALSE), requireNamespace("languageserver", quietly = TRUE), sep = "\n")"#;

#[cfg(target_os = "linux")]
const R_REPOS_CHECK: &str = r#"r <- getOption("repos"); cat("OCTAVO-REPOS:", if (is.null(r) || is.na(r["CRAN"])) "@CRAN@" else unname(r["CRAN"]), "\n")"#;
#[cfg(target_os = "linux")]
const PPM_URL: &str = "https://packagemanager.posit.co/cran/latest";
#[cfg(any(target_os = "linux", test))]
const PPM_HOSTS: &[&str] = &["packagemanager.posit.co", "p3m.dev", "r-universe.dev"];

const R_STALE: &str = r#"
v <- paste(R.version$major, sub("[.].*", "", R.version$minor), sep = ".")
ip <- installed.packages(fields = "NeedsCompilation")
b <- sub("^R ([0-9]+[.][0-9]+).*", "\\1", ip[, "Built"])
hit <- b != v & ip[, "NeedsCompilation"] %in% "yes"
hit[hit] <- !vapply(ip[hit, "Package"], function(p) isTRUE(tryCatch(
  suppressMessages(suppressWarnings(!is.null(loadNamespace(p)))),
  error = function(e) FALSE)), logical(1))
old <- ip[hit, , drop = FALSE]
for (lib in unique(old[, "LibPath"])) {
  s <- old[, "LibPath"] == lib
  cat(lib, sum(s), paste(sort(unique(b[hit][s])), collapse = ","),
      file.access(lib, 2) == 0, sep = "\t")
  cat("\n")
}
"#;

const NEEDS: &[(&str, &[&str])] = &[
    ("typst", &["pandoc_typst", "pandoc_citeproc", "typst", "typst_0_14", "typst_cjk"]),
    ("typst-slides", &["pandoc_typst", "pandoc_citeproc", "typst", "typst_0_14", "typst_cjk"]),
    ("typst-slides-handout", &["pandoc_typst", "pandoc_citeproc", "typst", "typst_0_14", "typst_cjk"]),
    ("typst-notes", &["pandoc_typst", "pandoc_citeproc", "typst", "typst_0_14", "typst_cjk"]),
    ("typst-poster", &["pandoc_typst", "pandoc_citeproc", "typst", "typst_0_14", "typst_cjk"]),
    ("docx", &["pandoc", "pandoc_citeproc"]),
    ("latex", &["pandoc", "pandoc_citeproc", "lualatex", "tex:ltjsarticle.cls"]),
    ("beamer", &["pandoc", "pandoc_citeproc", "lualatex", "tex:beamer.cls"]),
];

const TEX_TARGETS: &[&str] = &["latex", "beamer"];
const PANDOC_TARGETS: &[&str] = &["docx"];
const TEX_TOOLS: &[&str] = &["lualatex", "latexmk", "biber", "cjkfonts"];
const ANALYSIS_TOOLS: &[&str] = &["quarto", "R", "renv", "r_syslibs", "uv"];
const CHECKED_ON_SOME: &[&str] = &["r_syslibs"];
const SOFT_TOOLS: &[&str] = &["typst_default_fonts", "languageserver", "r_quarto", "rust"];

const CJK_FONT_KEYWORDS: &[&str] = &[
    "CJK",
    "Noto Sans JP",
    "Noto Serif JP",
    "IPA",
    "Hiragino",
    "Yu ",
    "Harano",
];

const NEED_LABELS: &[(&str, &str)] = &[
    ("pandoc", "pandoc"),
    ("pandoc_citeproc", "pandoc 2.11+ (CSL citations)"),
    ("pandoc_typst", "pandoc 3.1+ (Typst output)"),
    ("lualatex", "LuaLaTeX"),
    ("typst", "typst"),
    ("typst_0_14", "Typst 0.14 or newer"),
    ("typst_cjk", "a CJK font for Typst"),
    ("cjkfonts", "CJK fonts"),
    ("tex:ltjsarticle.cls", "ltjsarticle (texlive-lang-japanese)"),
    ("tex:beamer.cls", "beamer"),
    ("tex:luatexja.sty", "luatexja"),
];

const LABELS: &[(&str, &str)] = &[
    ("python", "Python"),
    ("quarto", "Quarto"),
    ("R", "  └ R (Rscript)"),
    ("renv", "      └ renv"),
    ("languageserver", "      └ languageserver"),
    ("r_quarto", "      └ knitr, rmarkdown"),
    ("r_packages", "      └ packages"),
    ("r_repos", "      └ package source"),
    ("r_syslibs", "      └ system libraries"),
    ("uv", "  └ uv (Python)"),
    ("pandoc", "pandoc"),
    ("pandoc_citeproc", "  └ CSL citations"),
    ("pandoc_typst", "  └ Typst output"),
    ("lualatex", "LuaLaTeX"),
    ("latexmk", "latexmk"),
    ("typst", "Typst"),
    ("rust", "  └ Rust octavo"),
    ("biber", "biber"),
    ("fc-list", "fontconfig"),
    ("git", "git"),
    ("cjkfonts", "CJK fonts"),
    ("typst_cjk", "  └ visible to Typst"),
    ("typst_default_fonts", "  └ default typefaces"),
    ("lang", "display language"),
    ("csl", "CSL cache"),
    ("wsl", "how it runs"),
];

const HINTS: &[(&str, &str)] = &[
    ("pandoc", "sudo apt install pandoc (if it is old, take the .deb from GitHub)"),
    ("typst_default_fonts", "sudo apt install fonts-morisawa-bizud-gothic fonts-morisawa-bizud-mincho fonts-inter (then fc-cache -f)"),
    ("pandoc_citeproc", "upgrade to pandoc 2.11 or newer (CSL citations need it)"),
    ("pandoc_typst", "upgrade to pandoc 3.1 or newer"),
    ("lualatex", "sudo apt install texlive-luatex texlive-lang-japanese"),
    ("latexmk", "sudo apt install latexmk"),
    ("typst", "install it from https://github.com/typst/typst/releases (cargo works too)"),
    ("typst_0_14", "upgrade Typst (octavo setup installs the version this was tested on)"),
    ("biber", "not needed with CSL. Only if you go back to biblatex: sudo apt install biber"),
    ("tex:ltjsarticle.cls", "sudo apt install texlive-lang-japanese"),
    ("tex:luatexja.sty", "sudo apt install texlive-lang-japanese"),
    ("tex:beamer.cls", "sudo apt install texlive-latex-recommended"),
    ("tex:beamerthememetropolis.sty", "sudo apt install texlive-latex-extra (or set beamer_theme to default if you do not use it)"),
    ("tex:haranoaji.sty", "sudo apt install texlive-lang-japanese"),
    ("cjkfonts", "sudo apt install fonts-noto-cjk fonts-noto-cjk-extra"),
    ("typst_cjk", "sudo apt install fonts-noto-cjk (then fc-cache -f). For a font kept elsewhere, point TYPST_FONT_PATHS at its folder"),
    ("fc-list", "sudo apt install fontconfig"),
];

#[cfg(any(target_os = "macos", test))]
const HINTS_MACOS: &[(&str, &str)] = &[
    ("pandoc", "brew install pandoc"),
    ("typst_default_fonts", "brew install --cask font-biz-udgothic font-biz-udmincho font-inter"),
    ("pandoc_citeproc", "brew upgrade pandoc"),
    ("pandoc_typst", "brew upgrade pandoc"),
    ("lualatex", "brew install --cask mactex-no-gui (several GB; open a new terminal afterwards)"),
    ("latexmk", "comes with MacTeX: brew install --cask mactex-no-gui"),
    ("typst", "brew install typst"),
    ("typst_0_14", "brew upgrade typst"),
    ("biber", "not needed with CSL. Only if you go back to biblatex: it comes with MacTeX"),
    ("tex:ltjsarticle.cls", "comes with MacTeX: brew install --cask mactex-no-gui"),
    ("tex:luatexja.sty", "comes with MacTeX: brew install --cask mactex-no-gui"),
    ("tex:beamer.cls", "comes with MacTeX: brew install --cask mactex-no-gui"),
    ("tex:beamerthememetropolis.sty", "comes with MacTeX (or set beamer_theme to default if you do not use it)"),
    ("tex:haranoaji.sty", "comes with MacTeX: brew install --cask mactex-no-gui"),
    ("cjkfonts", "MacTeX brings the Harano Aji fonts LaTeX uses: brew install --cask mactex-no-gui"),
    ("fc-list", "not needed on macOS"),
    ("typst_cjk", "brew install --cask font-noto-sans-cjk-jp font-noto-serif-cjk-jp. For a font kept elsewhere, point TYPST_FONT_PATHS at its folder"),
];

#[cfg(any(windows, test))]
const HINTS_WINDOWS: &[(&str, &str)] = &[
    ("pandoc", "winget install JohnMacFarlane.Pandoc"),
    ("typst_default_fonts", "octavo setup installs BIZ UD and Inter for your user (Yu Mincho / Yu Gothic are used until then)"),
    ("pandoc_citeproc", "winget upgrade JohnMacFarlane.Pandoc"),
    ("pandoc_typst", "winget upgrade JohnMacFarlane.Pandoc"),
    ("lualatex", "install MiKTeX (winget install MiKTeX.MiKTeX) or TeX Live yourself"),
    ("latexmk", "comes with MiKTeX / TeX Live"),
    ("typst", "winget install Typst.Typst"),
    ("typst_0_14", "winget upgrade Typst.Typst"),
    ("biber", "not needed with CSL. Only if you go back to biblatex: it comes with MiKTeX / TeX Live"),
    ("tex:ltjsarticle.cls", "comes with TeX Live; in MiKTeX it is installed on first use"),
    ("tex:luatexja.sty", "comes with TeX Live; in MiKTeX it is installed on first use"),
    ("tex:beamer.cls", "comes with MiKTeX / TeX Live"),
    ("tex:beamerthememetropolis.sty", "comes with MiKTeX / TeX Live (or set beamer_theme to default if you do not use it)"),
    ("tex:haranoaji.sty", "comes with TeX Live; in MiKTeX it is installed on first use"),
    ("cjkfonts", "Windows already has Japanese fonts (Yu Mincho, Yu Gothic)"),
    ("fc-list", "not needed on Windows"),
    ("typst_cjk", "Windows already has Yu Mincho / Yu Gothic; octavo setup adds BIZ UD. For a font kept elsewhere, point TYPST_FONT_PATHS at its folder"),
];

const TEX_CHECKS: &[(&str, &str, &str)] = &[
    ("ltjsarticle.cls", "ltjsarticle.cls", "Japanese document class ltjsarticle"),
    ("luatexja.sty", "luatexja.sty", "luatexja"),
    ("beamer.cls", "beamer.cls", "Beamer"),
    ("beamerthememetropolis.sty", "beamerthememetropolis.sty", "Beamer theme metropolis"),
    // Harano Aji has no .sty in TeX Live; check a font file while keeping the legacy key.
    ("haranoaji.sty", "HaranoAjiMincho-Regular.otf", "Harano Aji fonts (for LaTeX)"),
];

static DIGITS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
static TYPST_VER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"typst (\d+)\.(\d+)").unwrap());
#[cfg(any(target_os = "linux", test))]
static REPOS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"OCTAVO-REPOS:\s*(\S+)").unwrap());
static ENV_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*?)\s*$").unwrap());

fn lookup<'a>(table: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    table.iter().find(|&&(k, _)| k == key).map(|&(_, v)| v)
}

fn label_of(key: &str) -> &str {
    lookup(LABELS, key).unwrap_or(key)
}

fn need_label(key: &str) -> &str {
    lookup(NEED_LABELS, key).unwrap_or(key)
}

fn hint(key: &str) -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    if let Some(h) = lookup(HINTS_MACOS, key) {
        return Some(h);
    }
    #[cfg(windows)]
    if let Some(h) = lookup(HINTS_WINDOWS, key) {
        return Some(h);
    }
    lookup(HINTS, key)
}

// ---------------------------------------------------------------- subprocess & text helpers

fn first_line(s: &str) -> String {
    py_strip(s)
        .split('\n')
        .next()
        .unwrap_or("")
        .chars()
        .take(70)
        .collect()
}

fn run_combined(exe: &Path, args: &[&str], timeout: Duration) -> (i32, String) {
    let mut cmd = ProcessCommand::new(exe);
    cmd.args(args);
    match run_with_timeout(cmd, timeout) {
        Ok(out) => {
            let mut combined = decode_text(&out.stdout);
            combined.push_str(&decode_text(&out.stderr));
            (out.code, combined)
        }
        Err(e) => (1, e),
    }
}

fn run_stdout(exe: &Path, args: &[&str], cwd: Option<&Path>, timeout: Duration) -> Option<String> {
    let mut cmd = ProcessCommand::new(exe);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = run_with_timeout(cmd, timeout).ok()?;
    Some(decode_text(&out.stdout))
}

fn parse_pandoc_version(stdout: &str) -> Vec<u32> {
    let first = stdout.split('\n').next().unwrap_or("");
    let Some(token) = first.split_whitespace().nth(1) else {
        return Vec::new();
    };
    DIGITS_RE
        .find_iter(token)
        .take(4)
        .filter_map(|m| m.as_str().parse::<u32>().ok())
        .collect()
}

fn format_version(ver: &[u32]) -> String {
    ver.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

fn home_dir() -> Option<PathBuf> {
    env::home_dir()
}

fn how_it_runs() -> String {
    #[cfg(target_os = "linux")]
    {
        if fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|s| s.to_ascii_lowercase().contains("microsoft"))
        {
            "WSL".to_string()
        } else {
            "Linux".to_string()
        }
    }
    #[cfg(target_os = "macos")]
    {
        let ver = which("sw_vers")
            .and_then(|exe| run_stdout(&exe, &["-productVersion"], None, Duration::from_secs(10)))
            .map(|s| py_strip(&s).to_string())
            .unwrap_or_default();
        format!("macOS {ver}").trim_end().to_string()
    }
    #[cfg(windows)]
    {
        // Match Python's `Windows {platform.release()}` using `cmd /C ver` without extra crates.
        let release = which("cmd")
            .and_then(|exe| run_stdout(&exe, &["/C", "ver"], None, Duration::from_secs(5)))
            .and_then(|s| parse_windows_release(&s));
        match release {
            Some(r) => format!("Windows {r}"),
            None => "Windows".to_string(),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        env::consts::OS.to_string()
    }
}

#[cfg(any(windows, test))]
fn parse_windows_release(ver_out: &str) -> Option<String> {
    let nums: Vec<u32> = DIGITS_RE
        .find_iter(ver_out)
        .take(3)
        .filter_map(|m| m.as_str().parse::<u32>().ok())
        .collect();
    let &major = nums.first()?;
    if major == 10 && nums.get(2).copied().unwrap_or(0) >= 22000 {
        Some("11".to_string())
    } else {
        Some(major.to_string())
    }
}

// ---------------------------------------------------------------- R probes

struct REditorState {
    knitr: bool,
    library: String,
    languageserver: bool,
}

struct StaleRow {
    lib: String,
    count: usize,
    versions: String,
    writable: bool,
}

fn parse_r_editor(stdout: Option<&str>) -> Option<REditorState> {
    let text = stdout?;
    let lines: Vec<&str> = text
        .lines()
        .map(py_strip)
        .filter(|ln| !ln.is_empty())
        .collect();
    if lines.len() < 3 {
        return None;
    }
    let n = lines.len();
    Some(REditorState {
        knitr: lines[n - 3] == "TRUE",
        library: lines[n - 2].to_string(),
        languageserver: lines[n - 1] == "TRUE",
    })
}

#[cfg(any(target_os = "linux", test))]
fn eval_r_repos(stdout: Option<&str>, lang: &str) -> (bool, String, Option<String>) {
    let url = stdout
        .and_then(|s| REPOS_RE.captures(s))
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| "@CRAN@".to_string());
    if url == "@CRAN@" {
        return (
            true,
            tr("not set (Octavo takes ready-made packages from Posit Package Manager)", lang)
                .to_string(),
            None,
        );
    }
    if PPM_HOSTS.iter().any(|h| url.contains(h)) {
        return (
            true,
            tr("Posit Package Manager (ready-made Linux packages)", lang).to_string(),
            None,
        );
    }
    let msg = tr_pairs(
        "{url}: every package is compiled from source here (slow, needs build tools)",
        lang,
        &[("url", &url)],
    );
    (false, msg, Some(url))
}

#[cfg(any(all(not(target_os = "macos"), not(windows)), test))]
fn eval_r_syslibs(
    ldconfig_out: Option<(i32, String)>,
    lang: &str,
) -> (bool, String, Vec<(&'static str, &'static str, &'static str)>) {
    let Some((0, out)) = ldconfig_out else {
        return (
            true,
            tr("could not check (no ldconfig)", lang).to_string(),
            Vec::new(),
        );
    };
    let have: HashSet<&str> = out
        .lines()
        .map(|ln| {
            let s = py_strip(ln);
            s.split_once(' ').map_or(s, |(a, _)| a)
        })
        .collect();
    let mut missing = Vec::new();
    for &(head, apt, who) in R_SYSLIBS {
        if !have.iter().any(|h| h.starts_with(head)) {
            missing.push((head, apt, who));
        }
    }
    if missing.is_empty() {
        return (true, tr("present", lang).to_string(), missing);
    }
    let libs = missing
        .iter()
        .map(|(h, _, _)| h.strip_suffix(".so").unwrap_or(h))
        .collect::<Vec<_>>()
        .join(", ");
    let pkgs = missing
        .iter()
        .map(|(_, _, w)| *w)
        .collect::<Vec<_>>()
        .join(", ");
    let msg = tr_pairs(
        "{libs} not found: {pkgs} would install but not load",
        lang,
        &[("libs", &libs), ("pkgs", &pkgs)],
    );
    (false, msg, missing)
}

#[cfg(all(not(target_os = "macos"), not(windows)))]
fn probe_ldconfig() -> Option<(i32, String)> {
    let exe = which("ldconfig").or_else(|| {
        ["/sbin/ldconfig", "/usr/sbin/ldconfig"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.exists())
    })?;
    Some(run_combined(&exe, &["-p"], Duration::from_secs(20)))
}

fn parse_stale_r(out: &str) -> Vec<StaleRow> {
    let mut rows = Vec::new();
    for line in out.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() == 4
            && !parts[1].is_empty()
            && parts[1].chars().all(|c| c.is_ascii_digit())
            && let Ok(count) = parts[1].parse::<usize>()
        {
            rows.push(StaleRow {
                lib: parts[0].to_string(),
                count,
                versions: parts[2].to_string(),
                writable: parts[3] == "TRUE",
            });
        }
    }
    rows
}

fn rebuild_command(lib: &str, writable: bool) -> String {
    if lib.starts_with("/usr/lib/R/") && !cfg!(target_os = "macos") && !cfg!(windows) {
        return "sudo apt upgrade".to_string();
    }
    let cmd = format!(
        "Rscript -e \"update.packages(lib.loc='{lib}', checkBuilt=TRUE, ask=FALSE)\""
    );
    if writable || cfg!(windows) {
        cmd
    } else {
        format!("sudo {cmd}")
    }
}

// ---------------------------------------------------------------- sharedenv & zotero sources

pub(crate) fn shared_env_path() -> PathBuf {
    if let Some(given) = env::var_os("REFOLIO_CONFIG").filter(|v| !v.is_empty()) {
        return PathBuf::from(given);
    }
    #[cfg(target_os = "linux")]
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("refolio").join("env");
    }
    home_dir()
        .unwrap_or_default()
        .join(".config")
        .join("refolio")
        .join("env")
}

fn parse_env(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let normalized = if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_string()
    };
    for line in normalized.split('\n') {
        if py_strip(line).is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let Some(caps) = ENV_LINE_RE.captures(line) else {
            continue;
        };
        let k = caps[1].to_string();
        let mut v = caps[2].to_string();
        if v.len() >= 2 {
            let bytes = v.as_bytes();
            let first = bytes[0];
            let last = bytes[bytes.len() - 1];
            if first == last && (first == b'"' || first == b'\'') {
                v = v[1..v.len() - 1].to_string();
            }
        }
        out.insert(k, v);
    }
    out
}

#[cfg(unix)]
fn is_loose(p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(p).is_ok_and(|m| (m.mode() & 0o077) != 0)
}

#[cfg(not(unix))]
fn is_loose(_p: &Path) -> bool {
    false
}

/// Read a `.env` file with UTF-8 BOM stripping (matching Python `utf-8-sig`).
fn read_env_file(p: &Path) -> Option<HashMap<String, String>> {
    let bytes = fs::read(p).ok()?;
    let decoded = String::from_utf8_lossy(&bytes);
    let text = decoded.strip_prefix('\u{feff}').unwrap_or(&decoded);
    Some(parse_env(text))
}

struct SharedSettings {
    path: String,
    exists: bool,
    loose: bool,
    zotero: Vec<(&'static str, Option<&'static str>)>,
    ai: Vec<(&'static str, bool)>,
    refolio: Option<String>,
    /// What reads scanned PDFs: datspin-scan, else refolio.
    scans: Option<String>,
}

/// The settings shared with Priorwork and Refolio (`sharedenv.load`); others being able to read them is
/// said.
pub(crate) fn read_shared_env(lang: &str) -> HashMap<String, String> {
    let p = shared_env_path();
    let Some(got) = read_env_file(&p) else {
        return HashMap::new();
    };
    if is_loose(&p) {
        eprintln!(
            "{}",
            tr_pairs(
                "{path} can be read by other users; it should be mode 600 (chmod 600 {path})",
                lang,
                &[("path", &p.to_string_lossy())],
            )
        );
    }
    got
}

fn collect_shared_settings(lang: &str) -> SharedSettings {
    let p = shared_env_path();
    let exists = p.is_file();
    let loose = is_loose(&p);
    let path_str = p.to_string_lossy().into_owned();
    let got = if exists { read_shared_env(lang) } else { HashMap::new() };

    let old_path = home_dir()
        .unwrap_or_default()
        .join(".config")
        .join("octavo")
        .join("zotero.env");
    let old = read_env_file(&old_path).unwrap_or_default();

    let zotero = ["ZOTERO_API_KEY", "ZOTERO_USER_ID"]
        .into_iter()
        .map(|k| {
            let from_env = env::var(k).ok().is_some_and(|v| !py_strip(&v).is_empty());
            let src = if from_env {
                Some("env")
            } else if got.get(k).is_some_and(|v| !py_strip(v).is_empty()) {
                Some("file")
            } else if old.get(k).is_some_and(|v| !py_strip(v).is_empty()) {
                Some("old")
            } else {
                None
            };
            (k, src)
        })
        .collect();

    let ai = ["AI_URL", "AI_MODEL", "AI_TIMEOUT", "AI_ALLOW"]
        .into_iter()
        .map(|k| (k, got.get(k).is_some_and(|v| !v.is_empty())))
        .collect();

    let refolio = which("refolio").map(|exe| exe.to_string_lossy().into_owned());

    SharedSettings {
        path: path_str,
        exists,
        loose,
        zotero,
        ai,
        refolio,
        scans: crate::ai::Reader::find().map(|r| r.exe.to_string_lossy().into_owned()),
    }
}

pub(crate) fn source_label<'a>(where_: &'a str, lang: &str) -> &'a str {
    match where_ {
        "env" => tr("environment variable", lang),
        "config" => "octavo.toml",
        "file" => tr("the shared file", lang),
        "old" => tr("~/.config/octavo/zotero.env (older)", lang),
        "default" => tr("default", lang),
        other => other,
    }
}

// ---------------------------------------------------------------- findings collection

/// Ordered map of `tool -> (ok, detail)`, preserving Python dict insertion and update semantics.
struct Findings {
    entries: Vec<(String, (bool, String))>,
}

impl Findings {
    fn new() -> Self {
        Self { entries: Vec::new() }
    }

    /// Insert a new key at the end, or update an existing key in place (matching Python `dict`).
    fn set(&mut self, key: impl Into<String>, ok: bool, detail: impl Into<String>) {
        let key = key.into();
        let detail = detail.into();
        if let Some((_, val)) = self.entries.iter_mut().find(|(k, _)| *k == key) {
            *val = (ok, detail);
        } else {
            self.entries.push((key, (ok, detail)));
        }
    }

    fn get(&self, key: &str) -> Option<&(bool, String)> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn ok(&self, key: &str) -> bool {
        self.get(key)
            .map_or(CHECKED_ON_SOME.contains(&key), |&(ok, _)| ok)
    }

    fn lacks(&self, target: &str) -> Vec<&'static str> {
        let Some(needs) = NEEDS.iter().find(|&&(t, _)| t == target).map(|&(_, n)| n) else {
            return Vec::new();
        };
        let rust_cite = self.get("rust_cite").is_some_and(|&(ok, _)| ok);
        needs
            .iter()
            .copied()
            .filter(|&n| !self.get(n).is_some_and(|&(ok, _)| ok))
            .filter(|&n| !(target.starts_with("typst") && rust_cite && n == "pandoc_citeproc"))
            .collect()
    }

    fn optional_pandoc(&self) -> bool {
        self.lacks("typst").is_empty()
    }
}

struct Collected {
    findings: Findings,
    r_editor: Option<REditorState>,
    last_r_stale: Vec<StaleRow>,
    #[cfg(target_os = "linux")]
    last_r_repos: Option<String>,
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    last_r_syslibs: Vec<(&'static str, &'static str, &'static str)>,
}

struct ProbeResults {
    pandoc_ver: Option<Vec<u32>>,
    lualatex_out: Option<String>,
    typst_ver_out: Option<String>,
    typst_font_lines: Vec<String>,
    quarto_out: Option<String>,
    uv_out: Option<String>,
    fc_list_out: Option<String>,
    tex_found: Vec<bool>,
    r_ver_out: Option<String>,
    r_renv_out: Option<String>,
    r_editor_out: Option<String>,
    r_stale_out: Option<String>,
    #[cfg(target_os = "linux")]
    r_repos_out: Option<String>,
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    ldconfig_out: Option<(i32, String)>,
    os_label: String,
}

fn collect(lang: &str) -> Collected {
    let pandoc_exe = which("pandoc");
    let lualatex_exe = which("lualatex");
    let latexmk_exe = which("latexmk");
    let typst_exe = which("typst");
    let biber_exe = which("biber");
    let fc_list_exe = which("fc-list");
    let git_exe = which("git");
    let quarto_exe = which("quarto");
    let rscript_exe = which("Rscript");
    let uv_exe = which("uv");
    let kpsewhich_exe = which("kpsewhich");
    let home = home_dir();

    // Run independent subprocess probes and font enumeration concurrently.
    let probes = thread::scope(|s| {
        let h_pandoc = pandoc_exe.as_ref().map(|exe| {
            s.spawn(move || {
                run_stdout(exe, &["-v"], None, Duration::from_secs(20))
                    .map(|out| parse_pandoc_version(&out))
                    .unwrap_or_default()
            })
        });
        let h_lualatex = lualatex_exe.as_ref().map(|exe| {
            s.spawn(move || run_combined(exe, &["--version"], Duration::from_secs(20)).1)
        });
        let h_typst_ver = typst_exe.as_ref().map(|exe| {
            s.spawn(move || run_combined(exe, &["--version"], Duration::from_secs(20)).1)
        });
        // Ask the external `typst` CLI when on PATH; otherwise query this process's built-in Typst.
        let h_typst_fonts = s.spawn(|| match typst_exe.as_ref() {
            Some(exe) => {
                let (_, out) = run_combined(exe, &["fonts"], Duration::from_secs(20));
                out.split('\n').map(str::to_string).collect::<Vec<_>>()
            }
            None => typeset::font_families(),
        });
        let h_quarto = quarto_exe.as_ref().map(|exe| {
            s.spawn(move || run_combined(exe, &["--version"], Duration::from_secs(20)).1)
        });
        let h_uv = uv_exe.as_ref().map(|exe| {
            s.spawn(move || run_combined(exe, &["--version"], Duration::from_secs(20)).1)
        });
        let h_fc_list = fc_list_exe.as_ref().map(|exe| {
            s.spawn(move || run_combined(exe, &[":lang=ja", "family"], Duration::from_secs(20)).1)
        });

        let h_tex: Vec<_> = TEX_CHECKS
            .iter()
            .map(|&(_, look, _)| {
                kpsewhich_exe.as_ref().map(|exe| {
                    s.spawn(move || {
                        let (code, out) = run_combined(exe, &[look], Duration::from_secs(20));
                        code == 0 && !py_strip(&out).is_empty()
                    })
                })
            })
            .collect();

        let h_r_ver = rscript_exe.as_ref().map(|exe| {
            s.spawn(move || run_combined(exe, &["--version"], Duration::from_secs(20)).1)
        });
        let h_r_renv = rscript_exe.as_ref().map(|exe| {
            s.spawn(move || run_combined(exe, &["-e", R_RENV_CHECK], Duration::from_secs(20)).1)
        });
        let h_r_editor = rscript_exe.as_ref().map(|exe| {
            let cwd = home.as_deref();
            s.spawn(move || run_stdout(exe, &["-e", R_EDITOR_CHECK], cwd, Duration::from_secs(30)))
        });
        let h_r_stale = rscript_exe.as_ref().map(|exe| {
            s.spawn(move || {
                run_combined(exe, &["--vanilla", "-e", R_STALE], Duration::from_secs(60)).1
            })
        });
        #[cfg(target_os = "linux")]
        let h_r_repos = rscript_exe.as_ref().map(|exe| {
            let cwd = home.as_deref();
            s.spawn(move || run_stdout(exe, &["-e", R_REPOS_CHECK], cwd, Duration::from_secs(30)))
        });
        #[cfg(all(not(target_os = "macos"), not(windows)))]
        let h_ldconfig = rscript_exe.as_ref().map(|_| s.spawn(probe_ldconfig));

        let os_label = how_it_runs();

        ProbeResults {
            pandoc_ver: h_pandoc.map(|h| h.join().unwrap_or_default()),
            lualatex_out: h_lualatex.map(|h| h.join().unwrap_or_default()),
            typst_ver_out: h_typst_ver.map(|h| h.join().unwrap_or_default()),
            typst_font_lines: h_typst_fonts.join().unwrap_or_default(),
            quarto_out: h_quarto.map(|h| h.join().unwrap_or_default()),
            uv_out: h_uv.map(|h| h.join().unwrap_or_default()),
            fc_list_out: h_fc_list.map(|h| h.join().unwrap_or_default()),
            tex_found: h_tex
                .into_iter()
                .map(|opt| opt.is_some_and(|h| h.join().unwrap_or(false)))
                .collect(),
            r_ver_out: h_r_ver.map(|h| h.join().unwrap_or_default()),
            r_renv_out: h_r_renv.map(|h| h.join().unwrap_or_default()),
            r_editor_out: h_r_editor.and_then(|h| h.join().ok().flatten()),
            r_stale_out: h_r_stale.map(|h| h.join().unwrap_or_default()),
            #[cfg(target_os = "linux")]
            r_repos_out: h_r_repos.and_then(|h| h.join().ok().flatten()),
            #[cfg(all(not(target_os = "macos"), not(windows)))]
            ldconfig_out: h_ldconfig.and_then(|h| h.join().ok().flatten()),
            os_label,
        }
    });

    // Assemble findings in Python's exact key order.
    let mut f = Findings::new();

    if let Some(exe) = pandoc_exe {
        let ver = probes.pandoc_ver.unwrap_or_default();
        let v = format_version(&ver);
        f.set(
            "pandoc",
            ver.as_slice() >= &[2, 8][..],
            format!("{v}  ({})", exe.display()),
        );
        f.set(
            "pandoc_citeproc",
            ver.as_slice() >= &[2, 11][..],
            tr("CSL citations (--citeproc built in)", lang),
        );
        f.set(
            "pandoc_typst",
            ver.as_slice() >= &[3, 1][..],
            tr("Typst output (-t typst)", lang),
        );
    } else {
        f.set("pandoc", false, tr("not found", lang));
        f.set("pandoc_citeproc", false, "—");
        f.set("pandoc_typst", false, "—");
    }

    // lualatex, latexmk, (typst_0_14 when typst is on PATH), typst, biber, fc-list, git
    if let Some(p) = lualatex_exe {
        let out = probes.lualatex_out.unwrap_or_default();
        f.set("lualatex", true, format!("{}  ({})", first_line(&out), p.display()));
    } else {
        f.set("lualatex", false, tr("not found", lang));
    }

    if let Some(p) = latexmk_exe {
        f.set("latexmk", true, p.to_string_lossy().into_owned());
    } else {
        f.set("latexmk", false, tr("not found", lang));
    }

    if let Some(p) = typst_exe {
        let out = probes.typst_ver_out.unwrap_or_default();
        let tv = TYPST_VER_RE
            .captures(&out)
            .and_then(|c| Some((c[1].parse::<u32>().ok()?, c[2].parse::<u32>().ok()?)))
            .unwrap_or((0, 0));
        let fl = first_line(&out);
        f.set("typst_0_14", tv >= (0, 14), fl.clone());
        f.set("typst", true, format!("{fl}  ({})", p.display()));
    } else {
        f.set("typst", false, tr("not found", lang));
    }

    if let Some(p) = biber_exe {
        f.set("biber", true, p.to_string_lossy().into_owned());
    } else {
        f.set("biber", false, tr("not found", lang));
    }

    if let Some(ref p) = fc_list_exe {
        f.set("fc-list", true, p.to_string_lossy().into_owned());
    } else {
        f.set("fc-list", false, tr("not found", lang));
    }

    if let Some(p) = git_exe {
        f.set("git", true, p.to_string_lossy().into_owned());
    } else {
        f.set("git", false, tr("not found", lang));
    }

    // This executable itself provides Typst, Markdown->Typst, and CSL citations.
    let self_exe = env::current_exe()
        .ok()
        .or_else(|| env::args_os().next().map(PathBuf::from))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    f.set(
        "rust",
        true,
        format!("octavo {}  ({self_exe})", crate::VERSION),
    );
    if !f.get("typst").is_some_and(|&(ok, _)| ok) {
        f.set(
            "typst",
            true,
            tr_pairs(
                "Typst {version}, built into the Rust octavo",
                lang,
                &[("version", TYPST_IN_RUST)],
            ),
        );
        f.set("typst_0_14", true, TYPST_IN_RUST);
    }
    if !f.get("pandoc_typst").is_some_and(|&(ok, _)| ok) {
        f.set("pandoc_typst", true, tr("built into the Rust octavo", lang));
    }
    f.set("rust_cite", true, tr("built into the Rust octavo", lang));

    // Analysis tools: quarto, R (+ subchecks), uv
    if let Some(exe) = quarto_exe {
        let out = probes.quarto_out.unwrap_or_default();
        f.set("quarto", true, format!("{}  ({})", first_line(&out), exe.display()));
    } else {
        f.set("quarto", false, tr("not found (only needed to run a .qmd)", lang));
    }

    let mut r_editor = None;
    let mut last_r_stale = Vec::new();
    #[cfg(target_os = "linux")]
    let mut last_r_repos = None;
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    let mut last_r_syslibs = Vec::new();

    if let Some(exe) = rscript_exe {
        let ver_out = probes.r_ver_out.unwrap_or_default();
        f.set("R", true, format!("{}  ({})", first_line(&ver_out), exe.display()));

        let renv_out = probes.r_renv_out.unwrap_or_default();
        let has_renv = py_strip(&renv_out).ends_with("TRUE");
        f.set(
            "renv",
            has_renv,
            tr(if has_renv { "installed" } else { "not installed" }, lang),
        );

        r_editor = parse_r_editor(probes.r_editor_out.as_deref());
        let has_ls = r_editor.as_ref().is_some_and(|e| e.languageserver);
        f.set(
            "languageserver",
            has_ls,
            if has_ls {
                tr("installed (for VS Code's R extension)", lang).to_string()
            } else {
                tr_pairs(
                    "not installed (VS Code's R extension asks for it): {cmd}",
                    lang,
                    &[("cmd", "octavo setup --r-editor")],
                )
            },
        );

        let has_knitr = r_editor.as_ref().is_some_and(|e| e.knitr);
        f.set(
            "r_quarto",
            has_knitr,
            if has_knitr {
                tr("installed", lang).to_string()
            } else {
                tr_pairs(
                    "not installed (Quarto needs them to run an R .qmd outside a project): {cmd}",
                    lang,
                    &[("cmd", "octavo setup --r-editor")],
                )
            },
        );

        #[cfg(target_os = "linux")]
        {
            let (ok, msg, bad_url) = eval_r_repos(probes.r_repos_out.as_deref(), lang);
            last_r_repos = bad_url;
            f.set("r_repos", ok, msg);
        }

        #[cfg(all(not(target_os = "macos"), not(windows)))]
        {
            let (ok, msg, missing) = eval_r_syslibs(probes.ldconfig_out, lang);
            last_r_syslibs = missing;
            f.set("r_syslibs", ok, msg);
        }

        let stale = parse_stale_r(&probes.r_stale_out.unwrap_or_default());
        let n: usize = stale.iter().map(|r| r.count).sum();
        if stale.is_empty() {
            f.set("r_packages", true, tr("all load", lang));
        } else {
            let versions: BTreeSet<&str> = stale
                .iter()
                .flat_map(|r| r.versions.split(','))
                .collect();
            let ver_str = versions.into_iter().collect::<Vec<_>>().join(", ");
            let mut slots = Map::new();
            slots.insert("n".into(), Value::from(n));
            slots.insert("versions".into(), Value::String(ver_str));
            f.set(
                "r_packages",
                false,
                tr_slots(
                    "{n} {n|package|packages} built for an older R ({versions}) {n|does|do} not load",
                    lang,
                    &slots,
                ),
            );
        }
        last_r_stale = stale;
    } else {
        f.set("R", false, tr("not found (only needed if the .qmd is R)", lang));
        f.set("renv", false, tr("not installed", lang));
    }

    if let Some(exe) = uv_exe {
        let out = probes.uv_out.unwrap_or_default();
        f.set("uv", true, format!("{}  ({})", first_line(&out), exe.display()));
    } else {
        f.set("uv", false, tr("not found (sets up .venv for a Python .qmd)", lang));
    }

    // TeX classes / packages
    for (&(cls, _, label), &found) in TEX_CHECKS.iter().zip(&probes.tex_found) {
        f.set(format!("tex:{cls}"), found, tr(label, lang));
    }

    // CJK fonts for LaTeX
    if cfg!(target_os = "macos") && fc_list_exe.is_none() {
        f.set(
            "cjkfonts",
            true,
            tr("macOS: LuaLaTeX finds the system fonts itself", lang),
        );
    } else if cfg!(windows) && fc_list_exe.is_none() {
        f.set(
            "cjkfonts",
            true,
            tr("Windows: LuaLaTeX finds the system fonts itself", lang),
        );
    } else if fc_list_exe.is_some() {
        let out = probes.fc_list_out.unwrap_or_default();
        let fams: Vec<String> = py_strip(&out)
            .split('\n')
            .filter(|l| !py_strip(l).is_empty())
            .map(|l| py_strip(l.split(',').next().unwrap_or("")).to_string())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut slots = Map::new();
        slots.insert("n".into(), Value::from(fams.len()));
        let mut detail = tr_slots("{n} {n|family|families}", lang, &slots);
        if !fams.is_empty() {
            let sample = fams[..fams.len().min(4)].join(", ");
            detail.push_str(&format!("  {} {sample}", tr("e.g.", lang)));
        }
        f.set("cjkfonts", !fams.is_empty(), detail);
    } else {
        f.set("cjkfonts", false, tr("no fc-list, so this cannot be checked", lang));
    }

    // Fonts visible to Typst
    let cjk: Vec<&str> = probes
        .typst_font_lines
        .iter()
        .map(String::as_str)
        .filter(|l| CJK_FONT_KEYWORDS.iter().any(|k| l.contains(k)))
        .collect();
    if !cjk.is_empty() {
        let mut slots = Map::new();
        slots.insert("n".into(), Value::from(cjk.len()));
        let detail = format!(
            "{}  {} {}",
            tr_slots("{n} found", lang, &slots),
            tr("e.g.", lang),
            py_strip(cjk[0]),
        );
        f.set("typst_cjk", true, detail);
    } else {
        f.set("typst_cjk", false, tr("Typst can see no CJK font", lang));
    }

    let families: HashSet<&str> = probes.typst_font_lines.iter().map(|l| py_strip(l)).collect();
    let mut wanted_set: BTreeSet<&str> = BTreeSet::new();
    for &(latin, cjk_fonts) in FONTS {
        wanted_set.insert(latin);
        if let Some(&first_cjk) = cjk_fonts.first() {
            wanted_set.insert(first_cjk);
        }
    }
    let wanted: Vec<&str> = wanted_set.into_iter().collect();
    let lack: Vec<&str> = wanted
        .iter()
        .copied()
        .filter(|w| !families.contains(w))
        .collect();
    if lack.is_empty() {
        f.set(
            "typst_default_fonts",
            true,
            tr_pairs("all there: {names}", lang, &[("names", &wanted.join(", "))]),
        );
    } else {
        f.set(
            "typst_default_fonts",
            false,
            tr_pairs(
                "missing: {names} (a fallback font is used instead)",
                lang,
                &[("names", &lack.join(", "))],
            ),
        );
    }

    // Display language
    let lang_src = ["OCTAVO_LANG", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find(|var| env::var_os(var).is_some_and(|v| !v.is_empty()));
    let mut lang_detail = format!(
        "{lang}  ({})",
        lang_src.unwrap_or_else(|| tr("no locale set", lang))
    );
    if lang != "ja" {
        lang_detail.push_str(&format!("  {}", tr("— set OCTAVO_LANG=ja for Japanese", lang)));
    }
    f.set("lang", true, lang_detail);

    // CSL cache
    let cached = cached_csl_stems();
    let mut csl_slots = Map::new();
    csl_slots.insert("n".into(), Value::from(cached.len()));
    let mut csl_detail = tr_slots("{n} cached", lang, &csl_slots);
    if !cached.is_empty() {
        let sample = cached[..cached.len().min(5)].join(", ");
        csl_detail.push_str(&format!("  ({sample})"));
    } else {
        csl_detail.push_str(&format!(
            "  {}",
            tr("— fetch one with e.g. octavo csl get apa", lang)
        ));
    }
    f.set("csl", true, csl_detail);

    // OS / execution environment
    f.set("wsl", true, probes.os_label);

    Collected {
        findings: f,
        r_editor,
        last_r_stale,
        #[cfg(target_os = "linux")]
        last_r_repos,
        #[cfg(all(not(target_os = "macos"), not(windows)))]
        last_r_syslibs,
    }
}

// ---------------------------------------------------------------- text & JSON reports

fn section_head(leading_nl: bool, title: &str, lang: &str) -> String {
    let prefix = if leading_nl { "\n== " } else { "== " };
    let target = if leading_nl { 59usize } else { 58usize };
    let head = format!("{prefix}{} ", tr(title, lang));
    let pad = target.saturating_sub(head.chars().count()).max(4);
    format!("{head}{}", "=".repeat(pad))
}

fn shared_settings_report(s: &SharedSettings, lang: &str) {
    println!("{}", section_head(true, "Settings shared with Priorwork and Refolio", lang));
    let state = if s.exists {
        if s.loose {
            tr("can be read by other users (chmod 600)", lang)
        } else {
            tr("mode 600", lang)
        }
    } else {
        tr("not there", lang)
    };
    println!(
        "  {}",
        tr_pairs("file: {path} ({state})", lang, &[("path", &s.path), ("state", state)])
    );
    for &(k, where_) in &s.zotero {
        let label = match where_ {
            Some(w) => source_label(w, lang),
            None => tr("not set", lang),
        };
        println!("  {}", tr_pairs("{key}: {where}", lang, &[("key", k), ("where", label)]));
    }
    let ai_keys: Vec<&str> = s
        .ai
        .iter()
        .filter_map(|&(k, present)| present.then_some(k))
        .collect();
    let keys_str = if ai_keys.is_empty() {
        tr("none", lang).to_string()
    } else {
        ai_keys.join(", ")
    };
    println!(
        "  {}",
        tr_pairs(
            "AI in the file: {keys} (octavo.toml and OCTAVO_AI_* come first)",
            lang,
            &[("keys", &keys_str)],
        )
    );
    let scans_where = s.scans.as_deref().unwrap_or_else(|| tr("not found", lang));
    println!(
        "  {}",
        tr_pairs(
            "text from scanned PDFs (datspin-scan, else refolio): {where}",
            lang,
            &[("where", scans_where)],
        )
    );
}

fn report(_verbose: bool, lang: &str) -> ExitCode {
    let ok_tag = tr("  ok  ", lang);
    let warn_tag = tr(" note ", lang);
    let ng_tag = tr(" none ", lang);

    let c = collect(lang);
    let f = &c.findings;

    println!("{}", section_head(false, "Tools", lang));
    for k in [
        "wsl",
        "pandoc",
        "pandoc_citeproc",
        "pandoc_typst",
        "typst",
        "rust",
        "typst_cjk",
        "typst_default_fonts",
        "csl",
        "lang",
    ] {
        let Some(&(ok, ref detail)) = f.get(k) else {
            continue;
        };
        let mut bad = if SOFT_TOOLS.contains(&k) { warn_tag } else { ng_tag };
        let mut shown = detail.as_str();
        if !ok && k == "pandoc" && f.optional_pandoc() {
            bad = warn_tag;
            shown = tr(
                "not found (only needed for Word and LaTeX: octavo tool-get pandoc)",
                lang,
            );
        } else if !ok && k == "pandoc_citeproc" && f.optional_pandoc() {
            bad = warn_tag;
        }
        let tag = if ok { ok_tag } else { bad };
        let label = tr(label_of(k), lang);
        println!("[{tag}] {label:<22} {shown}");
    }

    println!("{}", section_head(true, "Analysis (only when you use a .qmd)", lang));
    for k in [
        "quarto",
        "R",
        "renv",
        "r_quarto",
        "languageserver",
        "r_packages",
        "r_repos",
        "r_syslibs",
        "uv",
    ] {
        let Some(&(ok, ref detail)) = f.get(k) else {
            continue;
        };
        let tag = if ok { ok_tag } else { warn_tag };
        let label = tr(label_of(k), lang);
        println!("[{tag}] {label:<22} {detail}");
    }

    println!("{}", section_head(true, "TeX (only when you use LaTeX / Beamer)", lang));
    for &k in TEX_TOOLS {
        if let Some(&(ok, ref detail)) = f.get(k) {
            let tag = if ok { ok_tag } else { warn_tag };
            let label = tr(label_of(k), lang);
            println!("[{tag}] {label:<22} {detail}");
        }
    }
    let mut tex_rows: Vec<(&str, bool, &str)> = f
        .entries
        .iter()
        .filter(|(k, _)| k.starts_with("tex:"))
        .map(|(k, (ok, label))| (k.as_str(), *ok, label.as_str()))
        .collect();
    tex_rows.sort_by_key(|&(k, _, _)| k);
    for (_, ok, label) in tex_rows {
        let tag = if ok { ok_tag } else { warn_tag };
        println!("[{tag}] {label}");
    }

    println!("{}", section_head(true, "Formats you can produce", lang));
    let mut missing_all: Vec<&'static str> = Vec::new();
    let mut tex_missing = false;
    for &(target, _) in NEEDS {
        let lack = f.lacks(target);
        if lack.is_empty() {
            println!("[{ok_tag}] {target}");
            continue;
        }
        if TEX_TARGETS.contains(&target) {
            let tex_lack: Vec<&'static str> = lack
                .iter()
                .copied()
                .filter(|n| !n.starts_with("pandoc"))
                .collect();
            if !tex_lack.is_empty() {
                tex_missing = true;
                let what = tex_lack
                    .iter()
                    .map(|n| tr(need_label(n), lang))
                    .collect::<Vec<_>>()
                    .join(", ");
                println!(
                    "[{warn_tag}] {target:<13} {}",
                    tr_pairs("install TeX to use this (missing: {what})", lang, &[("what", &what)])
                );
            } else if f.optional_pandoc() {
                let what = lack
                    .iter()
                    .map(|n| tr(need_label(n), lang))
                    .collect::<Vec<_>>()
                    .join(", ");
                println!(
                    "[{warn_tag}] {target:<13} {}",
                    tr_pairs(
                        "install pandoc to use this (missing: {what})",
                        lang,
                        &[("what", &what)],
                    )
                );
            } else {
                let what = lack
                    .iter()
                    .map(|n| tr(need_label(n), lang))
                    .collect::<Vec<_>>()
                    .join(", ");
                missing_all.extend(lack);
                println!(
                    "[{ng_tag}] {target:<13} {}",
                    tr_pairs("missing: {what}", lang, &[("what", &what)])
                );
            }
        } else if PANDOC_TARGETS.contains(&target) && f.optional_pandoc() {
            let what = lack
                .iter()
                .map(|n| tr(need_label(n), lang))
                .collect::<Vec<_>>()
                .join(", ");
            println!(
                "[{warn_tag}] {target:<13} {}",
                tr_pairs(
                    "install pandoc to use this (missing: {what})",
                    lang,
                    &[("what", &what)],
                )
            );
        } else {
            let what = lack
                .iter()
                .map(|n| tr(need_label(n), lang))
                .collect::<Vec<_>>()
                .join(", ");
            missing_all.extend(lack);
            println!(
                "[{ng_tag}] {target:<13} {}",
                tr_pairs("missing: {what}", lang, &[("what", &what)])
            );
        }
    }

    let shared = collect_shared_settings(lang);
    shared_settings_report(&shared, lang);

    let analysis_lack: Vec<&str> = ANALYSIS_TOOLS
        .iter()
        .copied()
        .filter(|k| !f.ok(k))
        .collect();
    if !analysis_lack.is_empty() {
        let what = analysis_lack
            .iter()
            .map(|k| tr(label_of(k), lang).trim_matches([' ', '└']))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "\n  {}",
            tr_pairs("For the analysis ({what}): {cmd}", lang, &[("what", &what), ("cmd", SETUP_CMD)])
        );
    }

    if !c.last_r_stale.is_empty() {
        println!(
            "\n  {}",
            tr(
                "To rebuild the R packages built for an older R (projects with renv are not affected):",
                lang,
            )
        );
        let mut seen = HashSet::new();
        for row in &c.last_r_stale {
            let cmd = rebuild_command(&row.lib, row.writable);
            if seen.insert(cmd.clone()) {
                println!("    {cmd}");
            }
        }
    }

    #[cfg(all(not(target_os = "macos"), not(windows)))]
    if !c.last_r_syslibs.is_empty() {
        let mut seen = HashSet::new();
        let mut pkgs = Vec::new();
        for &(_, apt, _) in &c.last_r_syslibs {
            if seen.insert(apt) {
                pkgs.push(apt);
            }
        }
        println!(
            "\n  {} sudo apt install {}",
            tr("For the system libraries R packages load:", lang),
            pkgs.join(" ")
        );
    }

    #[cfg(target_os = "linux")]
    if c.last_r_repos.is_some() {
        println!(
            "\n  {}",
            tr(
                "To take ready-made packages on Linux, put this in ~/.Rprofile (renv turns it into the binaries for your Ubuntu):",
                lang,
            )
        );
        println!("    options(repos = c(CRAN = \"{PPM_URL}\"))");
    }

    if let Some(&(ok, _)) = f.get("typst_default_fonts")
        && !ok
        && let Some(h) = hint("typst_default_fonts")
    {
        println!("\n  {} {}", tr("For the default typefaces:", lang), tr(h, lang));
    }

    if tex_missing && !cfg!(windows) {
        println!(
            "\n  {}",
            tr_pairs("For LaTeX / Beamer too: {cmd} --with-tex", lang, &[("cmd", SETUP_CMD)])
        );
    }

    if !missing_all.is_empty() {
        println!("{}", section_head(true, "What to add", lang));
        let mut seen = HashSet::new();
        for n in &missing_all {
            if let Some(h) = hint(n)
                && seen.insert(h)
            {
                println!("  {}", tr(h, lang));
            }
        }
        println!("\n  {}", tr_pairs("To install them all: {cmd}", lang, &[("cmd", SETUP_CMD)]));
        ExitCode::from(1)
    } else {
        println!("\n  {}", tr("Every common format (typst / docx) works.", lang));
        ExitCode::SUCCESS
    }
}

fn shared_to_json(s: &SharedSettings) -> Value {
    let mut zotero = Map::new();
    for &(k, src) in &s.zotero {
        zotero.insert(
            k.to_string(),
            match src {
                Some(w) => Value::String(w.to_string()),
                None => Value::Null,
            },
        );
    }
    let mut ai = Map::new();
    for &(k, present) in &s.ai {
        ai.insert(k.to_string(), Value::Bool(present));
    }
    let mut obj = Map::new();
    obj.insert("path".into(), Value::String(s.path.clone()));
    obj.insert("exists".into(), Value::Bool(s.exists));
    obj.insert("loose".into(), Value::Bool(s.loose));
    obj.insert("zotero".into(), Value::Object(zotero));
    obj.insert("ai".into(), Value::Object(ai));
    obj.insert(
        "refolio".into(),
        match &s.refolio {
            Some(p) => Value::String(p.clone()),
            None => Value::Null,
        },
    );
    obj.insert("scans".into(), s.scans.clone().map_or(Value::Null, Value::String));
    Value::Object(obj)
}

fn as_json(lang: &str) -> Value {
    let c = collect(lang);
    let f = &c.findings;

    let mut formats = Map::new();
    let mut missing: Vec<&'static str> = Vec::new();
    for &(target, _) in NEEDS {
        let lack = f.lacks(target);
        formats.insert(target.to_string(), Value::Bool(lack.is_empty()));
        if !TEX_TARGETS.contains(&target)
            && !(PANDOC_TARGETS.contains(&target) && f.optional_pandoc())
        {
            for n in lack {
                if !missing.contains(&n) {
                    missing.push(n);
                }
            }
        }
    }

    let missing_vals: Vec<Value> = missing
        .iter()
        .map(|n| Value::String(tr(need_label(n), lang).to_string()))
        .collect();

    let mut analysis = Map::new();
    for &k in ANALYSIS_TOOLS {
        analysis.insert(k.to_string(), Value::Bool(f.ok(k)));
    }

    let r_editor_val = match c.r_editor {
        Some(ed) => {
            let mut m = Map::new();
            m.insert("languageserver".into(), Value::Bool(ed.languageserver));
            m.insert("library".into(), Value::String(ed.library));
            Value::Object(m)
        }
        None => Value::Null,
    };

    let mut tools = Map::new();
    for (k, (ok, detail)) in &f.entries {
        let mut entry = Map::new();
        entry.insert("ok".into(), Value::Bool(*ok));
        entry.insert("detail".into(), Value::String(detail.clone()));
        tools.insert(k.clone(), Value::Object(entry));
    }

    let shared = collect_shared_settings(lang);

    let mut root = Map::new();
    root.insert("version".into(), Value::String(crate::VERSION.to_string()));
    root.insert("clone".into(), Value::Null);
    root.insert("ready".into(), Value::Bool(missing.is_empty()));
    root.insert("missing".into(), Value::Array(missing_vals));
    root.insert("analysis".into(), Value::Object(analysis));
    root.insert("r_editor".into(), r_editor_val);
    root.insert("formats".into(), Value::Object(formats));
    root.insert("tools".into(), Value::Object(tools));
    root.insert("shared".into(), shared_to_json(&shared));
    Value::Object(root)
}

pub fn run(args: &Args) -> ExitCode {
    let lang = i18n::language();
    if args.json {
        println!("{}", py_json_dumps(&as_json(lang)));
        ExitCode::SUCCESS
    } else {
        report(args.verbose, lang)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_flags_only() {
        assert_eq!(parse_args(&[]), Some(Args { verbose: false, json: false }));
        assert_eq!(
            parse_args(&["-v".into()]),
            Some(Args { verbose: true, json: false })
        );
        assert_eq!(
            parse_args(&["--verbose".into(), "--json".into()]),
            Some(Args { verbose: true, json: true })
        );
        assert_eq!(parse_args(&["--help".into()]), None);
        assert_eq!(parse_args(&["extra".into()]), None);
    }

    #[test]
    fn parses_pandoc_and_windows_versions() {
        assert_eq!(parse_pandoc_version("pandoc 3.11\nFeatures: ...\n"), vec![3, 11]);
        assert_eq!(parse_pandoc_version("pandoc 2.9.2.1\n"), vec![2, 9, 2, 1]);
        assert_eq!(parse_pandoc_version("pandoc\n"), Vec::<u32>::new());
        assert_eq!(parse_pandoc_version(""), Vec::<u32>::new());
        assert!(parse_pandoc_version("pandoc 3.1").as_slice() >= &[3, 1][..]);
        assert!(parse_pandoc_version("pandoc 2.17").as_slice() < &[3, 1][..]);
        assert_eq!(
            parse_windows_release("Microsoft Windows [Version 10.0.22631.4317]"),
            Some("11".to_string())
        );
        assert_eq!(
            parse_windows_release("Microsoft Windows [Version 10.0.19045.4046]"),
            Some("10".to_string())
        );
    }

    #[test]
    fn parses_shared_env_without_expanding() {
        let map = parse_env(
            "# comment\n\
             ZOTERO_API_KEY=\"secret-val\"\n\
             ZOTERO_USER_ID = '42'\n\
             AI_URL=http://localhost:11434/v1\n\
             AI_MODEL=\n\
             ZOTERO_USER_ID=99\n\
             not a line\n",
        );
        assert_eq!(map.get("ZOTERO_API_KEY").map(String::as_str), Some("secret-val"));
        assert_eq!(map.get("ZOTERO_USER_ID").map(String::as_str), Some("99"));
        assert_eq!(map.get("AI_MODEL").map(String::as_str), Some(""));
    }

    #[test]
    fn r_parsers_and_hints_tables_are_consistent() {
        assert!(eval_r_repos(None, "en").0);
        assert!(eval_r_repos(Some("OCTAVO-REPOS: https://p3m.dev/cran/latest\n"), "en").0);
        let (ok, _, url) = eval_r_repos(Some("OCTAVO-REPOS: https://packagemanager.posit.co/cran/latest\n"), "en");
        assert!(ok);
        assert!(url.is_none());
        let (ok, _, url) = eval_r_repos(Some("OCTAVO-REPOS: @CRAN@\n"), "en");
        assert!(ok);
        assert!(url.is_none());
        let (ok, detail, url) = eval_r_repos(Some("OCTAVO-REPOS: https://cloud.r-project.org\n"), "en");
        assert!(!ok);
        assert_eq!(url.as_deref(), Some("https://cloud.r-project.org"));
        assert!(detail.contains("cloud.r-project.org"));

        let (ok, _, miss) = eval_r_syslibs(Some((0, "\tlibc.so.6 => /lib\n".into())), "en");
        assert!(!ok);
        assert_eq!(miss.len(), R_SYSLIBS.len());
        let (ok, _, miss) = eval_r_syslibs(Some((0, "\tlibglpk.so.40 => /lib\n".into())), "en");
        assert!(ok);
        assert!(miss.is_empty());

        let rows = parse_stale_r("/usr/lib/R/library\t2\t4.4,4.5\tFALSE\nnoise\n/home/u/R\t1\t4.3\tTRUE\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].count, 2);
        assert!(!rows[0].writable);
        assert!(rows[1].writable);

        assert!(lookup(HINTS_MACOS, "pandoc").is_some());
        assert!(lookup(HINTS_WINDOWS, "pandoc").is_some());
    }

    #[test]
    fn doctor_knows_what_every_backend_needs() {
        let all: HashSet<&str> = crate::config::backend_names().into_iter().collect();
        let needs: HashSet<&str> = NEEDS.iter().map(|&(k, _)| k).collect();
        assert_eq!(needs, all);
        let tex: HashSet<&str> = TEX_TARGETS.iter().copied().collect();
        assert_eq!(tex, HashSet::from(["latex", "beamer"]));
    }

    #[test]
    fn doctor_finds_a_missing_library_and_not_checked_counts_as_fine() {
        let out = "123 libs found in cache\n\
                   \tlibxml2.so.2 (libc6,x86-64) => /lib/x86_64-linux-gnu/libxml2.so.2\n";
        let (ok, detail, missing) = eval_r_syslibs(Some((0, out.into())), "en");
        assert!(!ok);
        assert!(detail.contains("libglpk"), "{detail}");
        assert!(detail.contains("igraph"), "{detail}");
        let apts: Vec<&str> = missing.iter().map(|&(_, a, _)| a).collect();
        assert_eq!(apts, vec!["libglpk-dev"]);

        let with_glpk = format!(
            "{out}\tlibglpk.so.40 (libc6,x86-64) => /lib/x86_64-linux-gnu/libglpk.so.40\n"
        );
        let (ok, _, missing) = eval_r_syslibs(Some((0, with_glpk)), "en");
        assert!(ok);
        assert!(missing.is_empty());

        let mut f = Findings::new();
        assert!(f.ok("r_syslibs"));
        assert!(!f.ok("renv"));
        f.set("r_syslibs", false, "");
        assert!(!f.ok("r_syslibs"));
    }

    #[test]
    fn stale_r_output_and_rebuild_command() {
        let out = "/usr/local/lib/R/site-library\t51\t4.3\tFALSE\n\
                   Warning: something R said\n\
                   /usr/lib/R/library\t13\t4.2,4.3\tFALSE\n";
        let rows = parse_stale_r(out);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (&rows[0].lib[..], rows[0].count, &rows[0].versions[..], rows[0].writable),
            ("/usr/local/lib/R/site-library", 51, "4.3", false)
        );
        assert_eq!(
            (&rows[1].lib[..], rows[1].count, &rows[1].versions[..], rows[1].writable),
            ("/usr/lib/R/library", 13, "4.2,4.3", false)
        );

        let site = rebuild_command("/usr/local/lib/R/site-library", false);
        assert!(site.contains("lib.loc='/usr/local/lib/R/site-library', checkBuilt=TRUE"), "{site}");
        let user = rebuild_command("/home/u/R/lib", true);
        assert!(!user.starts_with("sudo"), "{user}");
        #[cfg(target_os = "linux")]
        {
            assert_eq!(rebuild_command("/usr/lib/R/library", false), "sudo apt upgrade");
            assert!(site.starts_with("sudo Rscript -e \"update.packages("), "{site}");
        }
        #[cfg(windows)]
        {
            assert!(!rebuild_command("C:/R/library", false).starts_with("sudo"));
        }
    }

    #[test]
    fn macos_hints_are_homebrew_and_valid() {
        assert_eq!(lookup(HINTS_MACOS, "pandoc"), Some("brew install pandoc"));
        assert!(lookup(HINTS_MACOS, "typst_default_fonts").unwrap().contains("brew"));
        assert!(lookup(HINTS, "pandoc").unwrap().contains("apt"));
        let hint_keys: HashSet<&str> = HINTS.iter().map(|&(k, _)| k).collect();
        let mac_keys: HashSet<&str> = HINTS_MACOS.iter().map(|&(k, _)| k).collect();
        assert!(mac_keys.is_subset(&hint_keys), "unknown macOS hint keys");
        for &(key, fallback) in HINTS {
            let eff = lookup(HINTS_MACOS, key).unwrap_or(fallback);
            assert!(!eff.contains("apt "), "apt leaked on macOS for {key}: {eff}");
        }
    }

    #[test]
    fn setup_sh_checks_r_packages_the_same_way_as_doctor() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let text = fs::read_to_string(repo.join("setup.sh")).unwrap().replace("\r\n", "\n"); // (Windows checks it out so)
        let start = text.find("R_STALE='").expect("R_STALE in setup.sh") + "R_STALE='".len();
        let end = text[start..].find("'\n").expect("closing quote") + start;
        assert_eq!(text[start..end].trim(), R_STALE.trim());
    }

    #[cfg(unix)]
    #[test]
    fn timeout_and_non_utf8_do_not_hang_or_panic() {
        let mut hang = ProcessCommand::new("/bin/sh");
        hang.args(["-c", "sleep 30"]);
        let start = std::time::Instant::now();
        let res = run_with_timeout(hang, Duration::from_millis(120));
        assert!(res.is_err());
        assert!(start.elapsed() < Duration::from_secs(3));

        let mut bad_utf8 = ProcessCommand::new("/bin/sh");
        bad_utf8.args(["-c", "printf 'ok \\377\\376 line\\n'"]);
        let out = run_with_timeout(bad_utf8, Duration::from_secs(5)).expect("valid exit");
        let text = decode_text(&out.stdout);
        assert!(text.starts_with("ok "));
        assert!(text.contains('\u{fffd}'));
    }
}
