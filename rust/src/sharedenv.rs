//! The settings file Octavo, Priorwork and Refolio share (`~/.config/refolio/env`), ported from
//! `octavo/sharedenv.py`, and the Zotero key read from it. The values are
//! never printed.

use std::collections::HashMap;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use regex::Regex;

use crate::cli_json::tr_pairs;
use crate::prepare::preprocess::py_strip;
use crate::pytext::{decode, lstrip, shown};

static LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*?)\s*$").unwrap());

fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

pub fn path() -> PathBuf {
    let given = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    if let Some(p) = given("REFOLIO_CONFIG") {
        return crate::pytext::path(&p.to_string_lossy());
    }
    if cfg!(target_os = "linux")
        && let Some(xdg) = given("XDG_CONFIG_HOME")
    {
        return PathBuf::from(xdg).join("refolio").join("env");
    }
    home().join(".config").join("refolio").join("env")
}

/// The text of an env file, without a byte order mark.
fn read(p: &Path) -> io::Result<String> {
    let text = decode(std::fs::read(p)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text))
}

/// The file's text -> its keys and values; the later of two lines with one key wins.
fn parse(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in crate::lint::py_splitlines(text) {
        if lstrip(line).is_empty() || lstrip(line).starts_with('#') {
            continue;
        }
        let Some(m) = LINE.captures(line) else { continue };
        let v = &m[2];
        let bare = ['"', '\'']
            .iter()
            .find_map(|q| v.strip_prefix(*q).and_then(|x| x.strip_suffix(*q)))
            .unwrap_or(v);
        out.insert(m[1].to_string(), bare.to_string());
    }
    out
}

#[cfg(unix)]
fn loose(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o077 != 0)
}

#[cfg(not(unix))]
fn loose(_p: &Path) -> bool {
    false
}

/// The shared file's settings; empty without the file. Says once when others can read it.
fn load(lang: &str) -> HashMap<String, String> {
    static WARNED: AtomicBool = AtomicBool::new(false);
    let p = path();
    let Ok(text) = read(&p) else { return HashMap::new() };
    if loose(&p) && !WARNED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "{}",
            tr_pairs(
                "{path} can be read by other users; it should be mode 600 (chmod 600 {path})",
                lang,
                &[("path", &shown(&p))]
            )
        );
    }
    parse(&text)
}

/// Rewrite only the lines of these keys, adding the missing ones at the end; every other line and
/// comment stays. A new file is made with mode 600; an old one keeps its mode.
pub fn write(values: &[(&str, &str)]) -> io::Result<PathBuf> {
    let p = path();
    let (text, new) = match read(&p) {
        Ok(text) => (text, false),
        // a file that is there but is not text must not be replaced
        Err(e) if e.kind() == io::ErrorKind::InvalidData => return Err(e),
        Err(_) => (String::new(), true),
    };
    let mut left: Vec<(&str, &str)> = values.to_vec();
    let mut out: Vec<String> = Vec::new();
    let text = crate::pytext::fold_newlines(text);
    for line in crate::lint::py_splitlines(&text) {
        let key = LINE.captures(line).filter(|_| !lstrip(line).starts_with('#')).map(|m| m[1].to_string());
        match key.filter(|k| values.iter().any(|(name, _)| name == k)) {
            Some(k) => {
                // a second line with the key goes: it would win over the first
                if let Some(at) = left.iter().position(|(name, _)| *name == k) {
                    out.push(format!("{k}={}", left.remove(at).1));
                }
            }
            None => out.push(line.to_string()),
        }
    }
    out.extend(left.iter().map(|(k, v)| format!("{k}={v}")));
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut fh = opts.open(&p)?;
    fh.write_all((out.join("\n") + "\n").as_bytes())?;
    drop(fh);
    #[cfg(unix)]
    if new {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = new;
    Ok(p)
}

/// The Zotero web API key and the user ID, each from the environment, else the shared file, else
/// the file an older Octavo wrote. Empty when there is none.
pub fn zotero_credentials(lang: &str) -> (String, String) {
    let shared = load(lang);
    let old = read(&home().join(".config").join("octavo").join("zotero.env")).map(|t| parse(&t)).unwrap_or_default();
    let of = |k: &str| {
        [std::env::var(k).ok(), shared.get(k).cloned(), old.get(k).cloned()]
            .into_iter()
            .flatten()
            .map(|v| py_strip(&v).to_string())
            .find(|v| !v.is_empty())
            .unwrap_or_default()
    };
    (of("ZOTERO_API_KEY"), of("ZOTERO_USER_ID"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_format_and_bom() {
        let got = parse(
            "# a comment\nAI_URL=\"http://localhost:11434/v1\"\nAI_MODEL='gemma'\n\
             EMPTY=\n  SPACED = x y  \nnot a line\nexport X=1\nUNKNOWN_KEY=kept\nAI_MODEL=later\n",
        );
        let want: HashMap<String, String> = [
            ("AI_URL", "http://localhost:11434/v1"),
            ("AI_MODEL", "later"),
            ("EMPTY", ""),
            ("SPACED", "x y"),
            ("UNKNOWN_KEY", "kept"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        assert_eq!(got, want);

        let dir = std::env::temp_dir().join(format!("octavo-sharedenv-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("env");
        std::fs::write(&file, "\u{feff}AI_URL=http://x\n").unwrap();
        let text = read(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(parse(&text).get("AI_URL").map(String::as_str), Some("http://x"));
    }
}
