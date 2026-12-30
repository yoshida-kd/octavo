//! Fetching optional tools (`pandoc`, `uv`, `quarto`) and the Python part (`octavo-kit`) without
//! sudo or a terminal.
//!
//! Internal command:
//! - `octavo tool-get pandoc`     put pandoc in `<home>/.local/bin` (unless >= pinned version runs)
//! - `octavo tool-get uv`         put uv and uvx there (unless a uv runs already)
//! - `octavo tool-get quarto`     unpack quarto into `<home>/.local/share/octavo/quarto/<ver>/` and link/shim it in `<home>/.local/bin` (unless >= 1.4 runs)
//! - `octavo tool-get octavo-kit` ensure uv is there, then `uv tool install --force <spec>`
//! - `octavo tool-get --probe`    print `octavo tool-get 1`
//!
//! Progress and diagnostics go to stderr; one JSON line goes to stdout at the end:
//! `{"ok": true|false, "tool": "<name>", "path": "<path or null>", "already": bool, "error": "<msg or null>"}`.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use serde_json::json;
use sha2::{Digest, Sha256};

use crate::fontget;
use crate::i18n::t;

/// Printed by `octavo tool-get --probe`.
pub const PROBE: &str = "octavo tool-get 1";

// Keep in sync with `PANDOC_VER`, `UV_VER`, and `QUARTO_VER` in `../setup.sh` (checked by unit test).
pub const PANDOC_VER: &str = "3.11";
pub const UV_VER: &str = "0.12.18";
pub const QUARTO_VER: &str = "1.10.18";

/// Minimum already-installed Quarto version accepted without downloading.
const QUARTO_MIN_VER: &[u64] = &[1, 4];

/// Download limit for a pinned single-binary archive (pandoc archives are ~40 MB).
const ARCHIVE_LIMIT: u64 = 200 << 20;

/// Download limit for a full-tree archive (quarto archives are 146-248 MB).
const QUARTO_ARCHIVE_LIMIT: u64 = 512 << 20;

/// Maximum size for a GNU long-name or PAX extended header payload in a tar archive.
const TAR_META_LIMIT: u64 = 64 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveKind {
    TarGz,
    Zip,
}

#[derive(Debug, Clone, Copy)]
struct Member {
    archive_path: &'static str,
    dest_name: &'static str,
}

#[derive(Debug, Clone, Copy)]
struct PinnedBuild {
    os: &'static str,
    arch: &'static str,
    url: &'static str,
    sha256: &'static str,
    kind: ArchiveKind,
    members: &'static [Member],
}

const PANDOC_BUILDS: &[PinnedBuild] = &[
    PinnedBuild {
        os: "linux",
        arch: "x86_64",
        url: "https://github.com/jgm/pandoc/releases/download/3.11/pandoc-3.11-linux-amd64.tar.gz",
        sha256: "37edb3bbcf722f921a009941bf5874e2e0c09263226c9b4a2d980788cb062ab6",
        kind: ArchiveKind::TarGz,
        members: &[Member { archive_path: "pandoc-3.11/bin/pandoc", dest_name: "pandoc" }],
    },
    PinnedBuild {
        os: "linux",
        arch: "aarch64",
        url: "https://github.com/jgm/pandoc/releases/download/3.11/pandoc-3.11-linux-arm64.tar.gz",
        sha256: "56ed5566ec41d22ec9ee0704e6ac0b98ba102e92384efd5306173a22d314c79a",
        kind: ArchiveKind::TarGz,
        members: &[Member { archive_path: "pandoc-3.11/bin/pandoc", dest_name: "pandoc" }],
    },
    PinnedBuild {
        os: "macos",
        arch: "aarch64",
        url: "https://github.com/jgm/pandoc/releases/download/3.11/pandoc-3.11-arm64-macOS.zip",
        sha256: "15806bedf9517bfead72e88fe6a6696635c3691efbb6e152173440e9c5bb50b4",
        kind: ArchiveKind::Zip,
        members: &[Member { archive_path: "pandoc-3.11-arm64/bin/pandoc", dest_name: "pandoc" }],
    },
    PinnedBuild {
        os: "macos",
        arch: "x86_64",
        url: "https://github.com/jgm/pandoc/releases/download/3.11/pandoc-3.11-x86_64-macOS.zip",
        sha256: "3b1c1b57f160112c821d02f23d946ede8b7f57a6ccf4632a25a512d334a9291f",
        kind: ArchiveKind::Zip,
        members: &[Member { archive_path: "pandoc-3.11-x86_64/bin/pandoc", dest_name: "pandoc" }],
    },
    PinnedBuild {
        os: "windows",
        arch: "x86_64",
        url: "https://github.com/jgm/pandoc/releases/download/3.11/pandoc-3.11-windows-x86_64.zip",
        sha256: "2ab72baf2399450e148ddf7a2a8689806c42e1bba71862b57e220fd9b8456d3d",
        kind: ArchiveKind::Zip,
        members: &[Member { archive_path: "pandoc-3.11/pandoc.exe", dest_name: "pandoc.exe" }],
    },
];

const UV_BUILDS: &[PinnedBuild] = &[
    PinnedBuild {
        os: "linux",
        arch: "x86_64",
        url: "https://github.com/astral-sh/uv/releases/download/0.12.18/uv-x86_64-unknown-linux-musl.tar.gz",
        sha256: "e38d97460b98ebfd31b197de0fe9fa578add4bc8ba0179b203dd3f87b99f98e6",
        kind: ArchiveKind::TarGz,
        members: &[
            Member { archive_path: "uv-x86_64-unknown-linux-musl/uv", dest_name: "uv" },
            Member { archive_path: "uv-x86_64-unknown-linux-musl/uvx", dest_name: "uvx" },
        ],
    },
    PinnedBuild {
        os: "linux",
        arch: "aarch64",
        url: "https://github.com/astral-sh/uv/releases/download/0.12.18/uv-aarch64-unknown-linux-musl.tar.gz",
        sha256: "0796973fb3eea8095078c3d0659bd17a5f6789a71b8dd85caff2483178f78ac3",
        kind: ArchiveKind::TarGz,
        members: &[
            Member { archive_path: "uv-aarch64-unknown-linux-musl/uv", dest_name: "uv" },
            Member { archive_path: "uv-aarch64-unknown-linux-musl/uvx", dest_name: "uvx" },
        ],
    },
    PinnedBuild {
        os: "macos",
        arch: "aarch64",
        url: "https://github.com/astral-sh/uv/releases/download/0.12.18/uv-aarch64-apple-darwin.tar.gz",
        sha256: "cf40e0c6a202190ccd9e0406dcfdd5b2d6668a9a5c779b17948963df32aafe5b",
        kind: ArchiveKind::TarGz,
        members: &[
            Member { archive_path: "uv-aarch64-apple-darwin/uv", dest_name: "uv" },
            Member { archive_path: "uv-aarch64-apple-darwin/uvx", dest_name: "uvx" },
        ],
    },
    PinnedBuild {
        os: "macos",
        arch: "x86_64",
        url: "https://github.com/astral-sh/uv/releases/download/0.12.18/uv-x86_64-apple-darwin.tar.gz",
        sha256: "2e4108f5395397c8bc5d43bf83d3bdbb2d0e92b90d0efa607756be704905fa33",
        kind: ArchiveKind::TarGz,
        members: &[
            Member { archive_path: "uv-x86_64-apple-darwin/uv", dest_name: "uv" },
            Member { archive_path: "uv-x86_64-apple-darwin/uvx", dest_name: "uvx" },
        ],
    },
    PinnedBuild {
        os: "windows",
        arch: "x86_64",
        url: "https://github.com/astral-sh/uv/releases/download/0.12.18/uv-x86_64-pc-windows-msvc.zip",
        sha256: "cae6a3bc25239f83dffb467a4b180508d9da23986c04639ebfa44e43e6a84bff",
        kind: ArchiveKind::Zip,
        members: &[
            Member { archive_path: "uv.exe", dest_name: "uv.exe" },
            Member { archive_path: "uvx.exe", dest_name: "uvx.exe" },
        ],
    },
    PinnedBuild {
        os: "windows",
        arch: "aarch64",
        url: "https://github.com/astral-sh/uv/releases/download/0.12.18/uv-aarch64-pc-windows-msvc.zip",
        sha256: "17f27b1c64eacc757ae603579f116a014881e486c5e79ae81877980d4699e943",
        kind: ArchiveKind::Zip,
        members: &[
            Member { archive_path: "uv.exe", dest_name: "uv.exe" },
            Member { archive_path: "uvx.exe", dest_name: "uvx.exe" },
        ],
    },
];

#[derive(Debug, Clone, Copy)]
struct TreeBuild {
    os: &'static str,
    arch: &'static str,
    url: &'static str,
    sha256: &'static str,
    kind: ArchiveKind,
    strip_prefix: Option<&'static str>,
}

const QUARTO_BUILDS: &[TreeBuild] = &[
    TreeBuild {
        os: "linux",
        arch: "x86_64",
        url: "https://github.com/quarto-dev/quarto-cli/releases/download/v1.10.18/quarto-1.10.18-linux-amd64.tar.gz",
        sha256: "afad071b5bd22c02f2d300695743189d3650e0537a53073e654b630cff2b0c73",
        kind: ArchiveKind::TarGz,
        strip_prefix: Some("quarto-1.10.18/"),
    },
    TreeBuild {
        os: "linux",
        arch: "aarch64",
        url: "https://github.com/quarto-dev/quarto-cli/releases/download/v1.10.18/quarto-1.10.18-linux-arm64.tar.gz",
        sha256: "f6a07df68e25330b5df34f65d3df66bca605acce3b830c593a58e91884d4cf6c",
        kind: ArchiveKind::TarGz,
        strip_prefix: Some("quarto-1.10.18/"),
    },
    TreeBuild {
        os: "macos",
        arch: "aarch64",
        url: "https://github.com/quarto-dev/quarto-cli/releases/download/v1.10.18/quarto-1.10.18-macos.tar.gz",
        sha256: "ddd6a71a9e0448ab15fb655bc589e11cb6589a248ec35ccd7f7f44137531688e",
        kind: ArchiveKind::TarGz,
        strip_prefix: None,
    },
    TreeBuild {
        os: "macos",
        arch: "x86_64",
        url: "https://github.com/quarto-dev/quarto-cli/releases/download/v1.10.18/quarto-1.10.18-macos.tar.gz",
        sha256: "ddd6a71a9e0448ab15fb655bc589e11cb6589a248ec35ccd7f7f44137531688e",
        kind: ArchiveKind::TarGz,
        strip_prefix: None,
    },
    TreeBuild {
        os: "windows",
        arch: "x86_64",
        url: "https://github.com/quarto-dev/quarto-cli/releases/download/v1.10.18/quarto-1.10.18-win.zip",
        sha256: "4e824652ff0da3f646868277582ed59c0872d1456e35350b7d7cdc4243ee18c2",
        kind: ArchiveKind::Zip,
        strip_prefix: None,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinaryTool {
    Pandoc,
    Uv,
}

impl BinaryTool {
    fn name(self) -> &'static str {
        match self {
            BinaryTool::Pandoc => "pandoc",
            BinaryTool::Uv => "uv",
        }
    }

    fn version(self) -> &'static str {
        match self {
            BinaryTool::Pandoc => PANDOC_VER,
            BinaryTool::Uv => UV_VER,
        }
    }

    fn builds(self) -> &'static [PinnedBuild] {
        match self {
            BinaryTool::Pandoc => PANDOC_BUILDS,
            BinaryTool::Uv => UV_BUILDS,
        }
    }

    fn candidate_names(self) -> &'static [&'static str] {
        match (self, cfg!(windows)) {
            (BinaryTool::Pandoc, true) => &["pandoc.exe", "pandoc.cmd", "pandoc.bat"],
            (BinaryTool::Pandoc, false) => &["pandoc"],
            (BinaryTool::Uv, true) => &["uv.exe", "uv.cmd", "uv.bat"],
            (BinaryTool::Uv, false) => &["uv"],
        }
    }
}

fn current_platform() -> (&'static str, &'static str) {
    let os = if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        std::env::consts::OS
    };
    let arch = if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        std::env::consts::ARCH
    };
    (os, arch)
}

/// Windows on ARM runs x64 programs too: that build serves where a tool has none of its own (pandoc, Quarto).
fn pick<T>(builds: &'static [T], os: &str, arch: &str, of: impl Fn(&T) -> (&str, &str)) -> Option<&'static T> {
    let find = |arch: &str| builds.iter().find(|b| of(b) == (os, arch));
    find(arch).or_else(|| if (os, arch) == ("windows", "aarch64") { find("x86_64") } else { None })
}

fn pinned_for(builds: &'static [PinnedBuild], os: &str, arch: &str) -> Result<&'static PinnedBuild, String> {
    pick(builds, os, arch, |b| (b.os, b.arch))
        .ok_or_else(|| "no pinned build for this platform".to_string())
}

fn pinned_tree_for(builds: &'static [TreeBuild], os: &str, arch: &str) -> Result<&'static TreeBuild, String> {
    pick(builds, os, arch, |b| (b.os, b.arch))
        .ok_or_else(|| "no pinned build for this platform".to_string())
}

/// Home directory on every OS (`HOME`, on Windows `USERPROFILE` first).
fn user_home_dir() -> Result<PathBuf, String> {
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
    } else {
        std::env::var_os("HOME")
    };
    let home = home
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "could not determine the home directory".to_string())?;
    Ok(PathBuf::from(home))
}

fn parse_version(s: &str) -> Option<Vec<u64>> {
    let mut out = Vec::new();
    for part in s.split('.') {
        let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return None;
        }
        out.push(digits.parse::<u64>().ok()?);
    }
    if out.is_empty() { None } else { Some(out) }
}

fn version_ge(have: &[u64], want: &[u64]) -> bool {
    let len = have.len().max(want.len());
    for i in 0..len {
        let h = *have.get(i).unwrap_or(&0);
        let w = *want.get(i).unwrap_or(&0);
        if h != w {
            return h > w;
        }
    }
    true
}

fn parse_pandoc_version(first_line: &str) -> Option<Vec<u64>> {
    let mut parts = first_line.split_whitespace();
    let prog = parts.next()?;
    if !prog.eq_ignore_ascii_case("pandoc") && !prog.eq_ignore_ascii_case("pandoc.exe") {
        return None;
    }
    parse_version(parts.next()?)
}

fn parse_uv_version(first_line: &str) -> Option<Vec<u64>> {
    let mut parts = first_line.split_whitespace();
    let prog = parts.next()?;
    if !prog.eq_ignore_ascii_case("uv") && !prog.eq_ignore_ascii_case("uv.exe") {
        return None;
    }
    parse_version(parts.next()?)
}

fn parse_quarto_version(first_line: &str) -> Option<Vec<u64>> {
    let tok = first_line.trim();
    if tok.is_empty() || tok.contains(char::is_whitespace) {
        return None;
    }
    let v = parse_version(tok)?;
    if v.len() < 2 {
        return None;
    }
    Some(v)
}

fn quarto_version_ok(first_line: &str) -> bool {
    parse_quarto_version(first_line).is_some_and(|have| version_ge(&have, QUARTO_MIN_VER))
}

fn quarto_runs_ok(path: &Path) -> bool {
    let Ok(out) = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first_line = text.lines().next().unwrap_or("");
    quarto_version_ok(first_line)
}

fn find_existing_quarto(bin_dir: &Path, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["quarto.exe", "quarto.cmd", "quarto.bat"]
    } else {
        &["quarto"]
    };
    let mut dirs: Vec<PathBuf> = path_env
        .filter(|v| !v.is_empty())
        .map(|v| std::env::split_paths(v).collect())
        .unwrap_or_default();
    if !dirs.iter().any(|d| d == bin_dir) {
        dirs.push(bin_dir.to_path_buf());
    }
    let mut seen = HashSet::new();
    for dir in dirs {
        for name in names {
            let candidate = dir.join(name);
            if !candidate.is_file() {
                continue;
            }
            let key = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
            if !seen.insert(key) {
                continue;
            }
            if quarto_runs_ok(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn version_line_ok(tool: BinaryTool, first_line: &str) -> bool {
    match tool {
        BinaryTool::Pandoc => {
            let Some(have) = parse_pandoc_version(first_line) else { return false };
            let Some(want) = parse_version(PANDOC_VER) else { return false };
            version_ge(&have, &want)
        }
        BinaryTool::Uv => parse_uv_version(first_line).is_some(),
    }
}

fn runs_ok(tool: BinaryTool, path: &Path) -> bool {
    let Ok(out) = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first_line = text.lines().next().unwrap_or("");
    version_line_ok(tool, first_line)
}

/// Look for an existing usable binary on `PATH` or in `bin_dir`.
fn find_existing(tool: BinaryTool, bin_dir: &Path, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = path_env
        .filter(|v| !v.is_empty())
        .map(|v| std::env::split_paths(v).collect())
        .unwrap_or_default();
    if !dirs.iter().any(|d| d == bin_dir) {
        dirs.push(bin_dir.to_path_buf());
    }
    let mut seen = HashSet::new();
    for dir in dirs {
        for name in tool.candidate_names() {
            let candidate = dir.join(name);
            if !candidate.is_file() {
                continue;
            }
            let key = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
            if !seen.insert(key) {
                continue;
            }
            if runs_ok(tool, &candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Refuse to overwrite a non-regular file (directory, symlink, FIFO, ...).
fn check_replaceable(dest: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dest) {
        Ok(meta) => {
            if !meta.file_type().is_file() {
                return Err(format!("{}: exists and is not a regular file", dest.display()));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", dest.display())),
    }
}

/// Write `data` to `dir/name` via a temporary file in `dir`, chmod 755 on Unix, and rename.
fn put_executable(dir: &Path, name: &str, data: &[u8]) -> Result<PathBuf, String> {
    let dest = dir.join(name);
    check_replaceable(&dest)?;
    let tmp = dir.join(format!(".{name}.{}.part", std::process::id()));
    let res = (|| -> Result<(), String> {
        fs::write(&tmp, data).map_err(|e| format!("{}: {e}", tmp.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("{}: {e}", tmp.display()))?;
        }
        fs::rename(&tmp, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res?;
    Ok(dest)
}

// ---------------------------------------------------------------------
// Minimal .tar.gz reader (ustar 512-byte headers + GNU 'L' + PAX 'x'/'g', regular files only)

fn cstr_slice(field: &[u8]) -> &[u8] {
    match field.iter().position(|&b| b == 0) {
        Some(i) => &field[..i],
        None => field,
    }
}

fn parse_octal(field: &[u8]) -> Result<u64, String> {
    let s = std::str::from_utf8(cstr_slice(field)).map_err(|_| "invalid tar header".to_string())?;
    let trimmed = s.trim_matches(|c: char| c == ' ' || c == '\t');
    if trimmed.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(trimmed, 8).map_err(|_| "invalid tar octal field".to_string())
}

fn tar_checksum_ok(hdr: &[u8; 512]) -> bool {
    let Ok(want) = parse_octal(&hdr[148..156]) else { return false };
    let unsigned: u64 = hdr
        .iter()
        .enumerate()
        .map(|(i, &b)| if (148..156).contains(&i) { b' ' as u64 } else { b as u64 })
        .sum();
    if unsigned == want {
        return true;
    }
    let signed: i64 = hdr
        .iter()
        .enumerate()
        .map(|(i, &b)| if (148..156).contains(&i) { b' ' as i64 } else { (b as i8) as i64 })
        .sum();
    signed >= 0 && signed as u64 == want
}

fn read_tar_header(r: &mut impl Read) -> Result<Option<[u8; 512]>, String> {
    let mut hdr = [0u8; 512];
    let mut got = 0;
    while got < 512 {
        match r.read(&mut hdr[got..]) {
            Ok(0) => {
                if got == 0 {
                    return Ok(None);
                }
                return Err("truncated tar archive".to_string());
            }
            Ok(n) => got += n,
            Err(e) => return Err(format!("could not read tar archive: {e}")),
        }
    }
    if hdr.iter().all(|&b| b == 0) {
        return Ok(None);
    }
    Ok(Some(hdr))
}

fn skip_exact(r: &mut impl Read, n: u64) -> Result<(), String> {
    if n == 0 {
        return Ok(());
    }
    let copied = std::io::copy(&mut r.take(n), &mut std::io::sink())
        .map_err(|e| format!("could not read tar archive: {e}"))?;
    if copied != n {
        return Err("truncated tar archive".to_string());
    }
    Ok(())
}

fn read_exact_vec(r: &mut impl Read, size: u64) -> Result<Vec<u8>, String> {
    let len = usize::try_from(size).map_err(|_| "tar member is too large".to_string())?;
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).map_err(|e| format!("could not read tar archive: {e}"))?;
    Ok(buf)
}

fn parse_pax_path(data: &[u8]) -> Option<String> {
    let mut rest = data;
    while !rest.is_empty() {
        let sp = rest.iter().position(|&b| b == b' ')?;
        let len: usize = std::str::from_utf8(&rest[..sp]).ok()?.parse().ok()?;
        if len <= sp + 1 || len > rest.len() {
            return None;
        }
        let record = &rest[sp + 1..len];
        let record = record.strip_suffix(b"\n").unwrap_or(record);
        if let Some(val) = record.strip_prefix(b"path=") {
            return Some(String::from_utf8_lossy(val).into_owned());
        }
        rest = &rest[len..];
    }
    None
}

/// Extract the named regular-file members from a `.tar.gz` archive.
pub(crate) fn untar_gz(data: &[u8], want: &[&str]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if !data.starts_with(&[0x1f, 0x8b]) {
        return Err("not a gzip archive".to_string());
    }
    let mut gz = flate2::read::GzDecoder::new(data);
    let mut out = Vec::new();
    let mut gnu_long_name: Option<String> = None;
    let mut pax_path: Option<String> = None;

    while let Some(hdr) = read_tar_header(&mut gz)? {
        if !tar_checksum_ok(&hdr) {
            return Err("invalid tar header checksum".to_string());
        }
        let size = parse_octal(&hdr[124..136])?;
        if size > ARCHIVE_LIMIT {
            return Err("tar member exceeds size limit".to_string());
        }
        let pad = (512 - (size % 512)) % 512;
        match hdr[156] {
            b'L' => {
                if size > TAR_META_LIMIT {
                    return Err("tar long name exceeds size limit".to_string());
                }
                let buf = read_exact_vec(&mut gz, size)?;
                skip_exact(&mut gz, pad)?;
                let name = String::from_utf8_lossy(cstr_slice(&buf)).into_owned();
                gnu_long_name = Some(name);
            }
            b'x' => {
                if size > TAR_META_LIMIT {
                    return Err("tar PAX header exceeds size limit".to_string());
                }
                let buf = read_exact_vec(&mut gz, size)?;
                skip_exact(&mut gz, pad)?;
                pax_path = parse_pax_path(&buf);
            }
            b'g' => {
                skip_exact(&mut gz, size + pad)?;
            }
            b'0' | b'\0' => {
                let raw_name = if let Some(p) = pax_path.take() {
                    gnu_long_name = None;
                    p
                } else if let Some(p) = gnu_long_name.take() {
                    p
                } else {
                    let name = String::from_utf8_lossy(cstr_slice(&hdr[0..100])).into_owned();
                    let prefix = if &hdr[257..263] == b"ustar\0" {
                        String::from_utf8_lossy(cstr_slice(&hdr[345..500])).into_owned()
                    } else {
                        String::new()
                    };
                    if prefix.is_empty() { name } else { format!("{prefix}/{name}") }
                };
                let norm = raw_name.strip_prefix("./").unwrap_or(&raw_name);
                if want.contains(&norm) {
                    let bytes = read_exact_vec(&mut gz, size)?;
                    skip_exact(&mut gz, pad)?;
                    out.push((norm.to_string(), bytes));
                } else {
                    skip_exact(&mut gz, size + pad)?;
                }
            }
            _ => {
                // Non-regular entry (directory, symlink, hardlink, ...): never extract.
                gnu_long_name = None;
                pax_path = None;
                skip_exact(&mut gz, size + pad)?;
            }
        }
    }
    Ok(out)
}

fn extract_archive(kind: ArchiveKind, data: &[u8], want: &[&str]) -> Result<Vec<(String, Vec<u8>)>, String> {
    match kind {
        ArchiveKind::TarGz => untar_gz(data, want),
        ArchiveKind::Zip => fontget::unzip(data, want),
    }
}

/// Ensure `tool` is runnable, downloading the pinned build into `bin_dir` if needed.
/// Returns `(path, already)`.
fn ensure_binary_in(
    tool: BinaryTool,
    bin_dir: &Path,
    path_env: Option<&OsStr>,
) -> Result<(PathBuf, bool), String> {
    if let Some(existing) = find_existing(tool, bin_dir, path_env) {
        let path_str = existing.to_string_lossy().into_owned();
        eprintln!(
            "{}",
            t("{tool} is already installed: {path}", &[("tool", tool.name()), ("path", &path_str)])
        );
        return Ok((existing, true));
    }

    let (os, arch) = current_platform();
    let build = pinned_for(tool.builds(), os, arch)?;

    // Fail fast before downloading if any target path is a non-regular file.
    for m in build.members {
        check_replaceable(&bin_dir.join(m.dest_name))?;
    }

    eprintln!(
        "{}",
        t("Fetching {tool} {version}...", &[("tool", tool.name()), ("version", tool.version())])
    );
    let archive = fontget::checked(
        fontget::fetch(build.url, ARCHIVE_LIMIT)?,
        build.sha256,
        build.url,
    )?;

    let want: Vec<&str> = build.members.iter().map(|m| m.archive_path).collect();
    let got = extract_archive(build.kind, &archive, &want)?;
    for m in build.members {
        if !got.iter().any(|(n, _)| n == m.archive_path) {
            return Err(format!("{}: missing {}", build.url, m.archive_path));
        }
    }

    fs::create_dir_all(bin_dir).map_err(|e| format!("{}: {e}", bin_dir.display()))?;
    let mut primary: Option<PathBuf> = None;
    for m in build.members {
        let (_, bytes) = got
            .iter()
            .find(|(n, _)| n == m.archive_path)
            .ok_or_else(|| format!("{}: missing {}", build.url, m.archive_path))?;
        let written = put_executable(bin_dir, m.dest_name, bytes)?;
        if primary.is_none() {
            primary = Some(written);
        }
    }

    let path = primary.ok_or_else(|| "no binary extracted from archive".to_string())?;
    let path_str = path.to_string_lossy().into_owned();
    eprintln!(
        "{}",
        t("Installed {tool} to {path}", &[("tool", tool.name()), ("path", &path_str)])
    );
    Ok((path, false))
}

fn installed_octavo_path(uv_path: &Path, bin_dir: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "octavo.exe" } else { "octavo" };
    if let Some(dir) = std::env::var_os("UV_TOOL_BIN_DIR").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(dir).join(exe);
        if p.is_file() {
            return Some(p);
        }
    }
    let p = bin_dir.join(exe);
    if p.is_file() {
        return Some(p);
    }
    if let Ok(out) = Command::new(uv_path)
        .args(["tool", "dir", "--bin"])
        .stdin(Stdio::null())
        .output()
        && out.status.success()
    {
        let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !dir.is_empty() {
            let p = PathBuf::from(dir).join(exe);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn ensure_octavo_kit(bin_dir: &Path, path_env: Option<&OsStr>) -> Result<Option<PathBuf>, String> {
    let (uv_path, _) = ensure_binary_in(BinaryTool::Uv, bin_dir, path_env)?;
    let spec = std::env::var("OCTAVO_KIT_SPEC")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("octavo-kit=={}", crate::VERSION));

    eprintln!("{}", t("Installing {spec}...", &[("spec", &spec)]));
    let mut child = Command::new(&uv_path)
        .args(["tool", "install", "--force", &spec])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| {
            t(
                "could not run {command}: {error}",
                &[("command", &uv_path.to_string_lossy()), ("error", &e.to_string())],
            )
        })?;
    if let Some(mut out) = child.stdout.take() {
        let _ = std::io::copy(&mut out, &mut std::io::stderr());
    }
    let status = child.wait().map_err(|e| format!("could not wait for uv: {e}"))?;
    if !status.success() {
        return Err(format!("uv tool install --force {spec} exited with status {status}"));
    }
    Ok(installed_octavo_path(&uv_path, bin_dir))
}

// ---------------------------------------------------------------------
// Whole-tree installation (quarto): streaming download + hash, tar.gz / zip tree extraction,
// atomic rename into place, and symlink / Windows .cmd shim placement.

/// Guard that removes a temporary file or directory on drop unless disarmed.
struct TempPath {
    path: Option<PathBuf>,
    is_dir: bool,
}

impl TempPath {
    fn file(path: PathBuf) -> Self {
        Self { path: Some(path), is_dir: false }
    }

    fn dir(path: PathBuf) -> Self {
        Self { path: Some(path), is_dir: true }
    }

    fn path(&self) -> &Path {
        self.path.as_deref().expect("temp path already disarmed")
    }

    fn disarm(&mut self) -> PathBuf {
        self.path.take().expect("temp path already disarmed")
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            if self.is_dir {
                let _ = fs::remove_dir_all(&p);
            } else {
                let _ = fs::remove_file(&p);
            }
        }
    }
}

fn unique_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{}-{nanos}", std::process::id())
}

/// Stream `url` to a temporary file inside `dest_parent` while computing SHA-256, enforcing
/// `limit` bytes and checking `expected_sha256` before returning the file guard.
fn download_to_file_checked(
    url: &str,
    expected_sha256: &str,
    limit: u64,
    dest_parent: &Path,
) -> Result<TempPath, String> {
    fs::create_dir_all(dest_parent).map_err(|e| format!("{}: {e}", dest_parent.display()))?;
    let tmp_path = dest_parent.join(format!(".download-{}.part", unique_suffix()));
    let guard = TempPath::file(tmp_path.clone());

    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .header("User-Agent", &format!("octavo/{}", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("{url}: {e}"))?;

    let file = File::create(&tmp_path).map_err(|e| format!("{}: {e}", tmp_path.display()))?;
    let mut writer = BufWriter::new(file);
    let mut reader = resp.body_mut().as_reader();
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;

    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("{url}: {e}"))?;
        if n == 0 {
            break;
        }
        total = total
            .checked_add(n as u64)
            .ok_or_else(|| format!("{url}: archive exceeds size limit"))?;
        if total > limit {
            return Err(format!("{url}: archive exceeds size limit"));
        }
        hasher.update(&buf[..n]);
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("{}: {e}", tmp_path.display()))?;
    }
    writer.flush().map_err(|e| format!("{}: {e}", tmp_path.display()))?;
    drop(writer);

    let got_sha = format!("{:x}", hasher.finalize());
    if got_sha != expected_sha256 {
        return Err(format!("{url}: SHA-256 differs from the pinned one"));
    }
    Ok(guard)
}

#[derive(Default)]
struct PaxHeaders {
    path: Option<String>,
    linkpath: Option<String>,
    size: Option<u64>,
}

/// Parse PAX extended header records (`<len> <key>=<value>\n`), ignoring xattrs and unknown keys.
fn parse_pax(data: &[u8]) -> PaxHeaders {
    let mut out = PaxHeaders::default();
    let mut rest = data;
    while !rest.is_empty() {
        let Some(sp) = rest.iter().position(|&b| b == b' ') else { break };
        let Ok(len_s) = std::str::from_utf8(&rest[..sp]) else { break };
        let Ok(len) = len_s.parse::<usize>() else { break };
        if len <= sp + 1 || len > rest.len() {
            break;
        }
        let record = &rest[sp + 1..len];
        let record = record.strip_suffix(b"\n").unwrap_or(record);
        if let Some(val) = record.strip_prefix(b"path=") {
            out.path = Some(String::from_utf8_lossy(val).into_owned());
        } else if let Some(val) = record.strip_prefix(b"linkpath=") {
            out.linkpath = Some(String::from_utf8_lossy(val).into_owned());
        } else if let Some(val) = record.strip_prefix(b"size=")
            && let Ok(s) = std::str::from_utf8(val)
            && let Ok(n) = s.parse::<u64>()
        {
            out.size = Some(n);
        }
        rest = &rest[len..];
    }
    out
}

/// Normalize an archive member path relative to the destination root.
/// Returns `None` for the stripped top directory itself, AppleDouble (`._*`) entries, absolute
/// paths, or any path containing `..` / drive prefixes.
fn safe_rel_path(raw: &str, strip_prefix: Option<&str>) -> Option<PathBuf> {
    let owned;
    let mut s = if raw.contains('\\') {
        owned = raw.replace('\\', "/");
        owned.as_str()
    } else {
        raw
    };
    while let Some(r) = s.strip_prefix("./") {
        s = r;
    }
    if s.starts_with('/') {
        return None;
    }
    if let Some(prefix) = strip_prefix {
        let bare = prefix.trim_end_matches('/');
        if s == bare || s == prefix {
            return None;
        }
        s = s.strip_prefix(prefix)?;
    }
    let trimmed = s.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let mut rel = PathBuf::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return None;
        }
        rel.push(seg);
    }
    let fname = rel.file_name()?.to_str()?;
    if fname.starts_with("._") {
        return None;
    }
    Some(rel)
}

/// True when a symlink at `link_rel` (relative to the tree root) pointing to `target` resolves
/// wholly inside the tree root. Only Unix makes symlinks from an archive.
#[cfg(unix)]
fn symlink_stays_inside(link_rel: &Path, target: &str) -> bool {
    if target.is_empty() || target.starts_with('/') || target.starts_with('\\') {
        return false;
    }
    let mut stack: Vec<String> = link_rel
        .parent()
        .map(|p| {
            p.components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    for seg in target.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg.contains(':') || seg.contains('\\') {
            return false;
        }
        if seg == ".." {
            if stack.pop().is_none() {
                return false;
            }
        } else {
            stack.push(seg.to_string());
        }
    }
    !stack.is_empty()
}

/// Stream-extract a `.tar.gz` file on disk into `dest`, keeping Unix mode bits, skipping `._*`
/// AppleDouble members, ignoring PAX xattr headers, and creating only symlinks whose target stays
/// inside `dest`.
fn extract_tar_gz_tree(archive_path: &Path, dest: &Path, strip_prefix: Option<&str>) -> Result<(), String> {
    let mut file = File::open(archive_path).map_err(|e| format!("{}: {e}", archive_path.display()))?;
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic)
        .map_err(|_| "not a gzip archive".to_string())?;
    if magic != [0x1f, 0x8b] {
        return Err("not a gzip archive".to_string());
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("{}: {e}", archive_path.display()))?;

    fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut gz = flate2::read::GzDecoder::new(BufReader::new(file));
    let mut gnu_long_name: Option<String> = None;
    let mut gnu_long_link: Option<String> = None;
    let mut pax = PaxHeaders::default();

    while let Some(hdr) = read_tar_header(&mut gz)? {
        if !tar_checksum_ok(&hdr) {
            return Err("invalid tar header checksum".to_string());
        }
        let hdr_size = parse_octal(&hdr[124..136])?;
        let typeflag = hdr[156];
        if typeflag == b'L' {
            if hdr_size > TAR_META_LIMIT {
                return Err("tar long name exceeds size limit".to_string());
            }
            let buf = read_exact_vec(&mut gz, hdr_size)?;
            let pad = (512 - (hdr_size % 512)) % 512;
            skip_exact(&mut gz, pad)?;
            gnu_long_name = Some(String::from_utf8_lossy(cstr_slice(&buf)).into_owned());
            continue;
        }
        if typeflag == b'K' {
            if hdr_size > TAR_META_LIMIT {
                return Err("tar long link exceeds size limit".to_string());
            }
            let buf = read_exact_vec(&mut gz, hdr_size)?;
            let pad = (512 - (hdr_size % 512)) % 512;
            skip_exact(&mut gz, pad)?;
            gnu_long_link = Some(String::from_utf8_lossy(cstr_slice(&buf)).into_owned());
            continue;
        }
        if typeflag == b'x' {
            if hdr_size > TAR_META_LIMIT {
                return Err("tar PAX header exceeds size limit".to_string());
            }
            let buf = read_exact_vec(&mut gz, hdr_size)?;
            let pad = (512 - (hdr_size % 512)) % 512;
            skip_exact(&mut gz, pad)?;
            let parsed = parse_pax(&buf);
            if parsed.path.is_some() {
                pax.path = parsed.path;
            }
            if parsed.linkpath.is_some() {
                pax.linkpath = parsed.linkpath;
            }
            if parsed.size.is_some() {
                pax.size = parsed.size;
            }
            continue;
        }
        if typeflag == b'g' {
            let pad = (512 - (hdr_size % 512)) % 512;
            skip_exact(&mut gz, hdr_size + pad)?;
            continue;
        }

        let size = pax.size.take().unwrap_or(hdr_size);
        if size > QUARTO_ARCHIVE_LIMIT {
            return Err("tar member exceeds size limit".to_string());
        }
        let pad = (512 - (size % 512)) % 512;
        let raw_name = if let Some(p) = pax.path.take() {
            gnu_long_name = None;
            p
        } else if let Some(p) = gnu_long_name.take() {
            p
        } else {
            let name = String::from_utf8_lossy(cstr_slice(&hdr[0..100])).into_owned();
            let prefix = if &hdr[257..263] == b"ustar\0" {
                String::from_utf8_lossy(cstr_slice(&hdr[345..500])).into_owned()
            } else {
                String::new()
            };
            if prefix.is_empty() { name } else { format!("{prefix}/{name}") }
        };
        let raw_link = pax
            .linkpath
            .take()
            .or_else(|| gnu_long_link.take())
            .unwrap_or_else(|| String::from_utf8_lossy(cstr_slice(&hdr[157..257])).into_owned());
        let mode = parse_octal(&hdr[100..108]).unwrap_or(0) as u32;

        match typeflag {
            b'0' | b'\0' => {
                if let Some(rel) = safe_rel_path(&raw_name, strip_prefix) {
                    let full = dest.join(&rel);
                    if let Some(parent) = full.parent() {
                        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                    }
                    let out = File::create(&full).map_err(|e| format!("{}: {e}", full.display()))?;
                    let mut writer = BufWriter::new(out);
                    let copied = io::copy(&mut gz.by_ref().take(size), &mut writer)
                        .map_err(|e| format!("{}: {e}", full.display()))?;
                    if copied != size {
                        return Err("truncated tar archive".to_string());
                    }
                    writer.flush().map_err(|e| format!("{}: {e}", full.display()))?;
                    drop(writer);
                    skip_exact(&mut gz, pad)?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let perms = mode & 0o777;
                        if perms != 0 {
                            fs::set_permissions(&full, fs::Permissions::from_mode(perms))
                                .map_err(|e| format!("{}: {e}", full.display()))?;
                        }
                    }
                    #[cfg(not(unix))]
                    let _ = mode;
                } else {
                    skip_exact(&mut gz, size + pad)?;
                }
            }
            b'5' => {
                if let Some(rel) = safe_rel_path(&raw_name, strip_prefix) {
                    let full = dest.join(&rel);
                    fs::create_dir_all(&full).map_err(|e| format!("{}: {e}", full.display()))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let perms = (mode & 0o777) | 0o700;
                        let _ = fs::set_permissions(&full, fs::Permissions::from_mode(perms));
                    }
                }
                skip_exact(&mut gz, size + pad)?;
            }
            b'2' => {
                skip_exact(&mut gz, size + pad)?;
                #[cfg(unix)]
                if let Some(rel) = safe_rel_path(&raw_name, strip_prefix)
                    && symlink_stays_inside(&rel, &raw_link)
                {
                    let full = dest.join(&rel);
                    if let Some(parent) = full.parent() {
                        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                    }
                    let _ = fs::remove_file(&full);
                    std::os::unix::fs::symlink(&raw_link, &full)
                        .map_err(|e| format!("{}: {e}", full.display()))?;
                }
                #[cfg(not(unix))]
                let _ = raw_link;
            }
            _ => {
                skip_exact(&mut gz, size + pad)?;
            }
        }
    }
    Ok(())
}

/// Stream-extract a `.zip` file on disk into `dest` without loading the archive into memory.
fn extract_zip_tree(archive_path: &Path, dest: &Path, strip_prefix: Option<&str>) -> Result<(), String> {
    let bad = || "not a zip archive Octavo can read".to_string();
    let mut file = File::open(archive_path).map_err(|e| format!("{}: {e}", archive_path.display()))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("{}: {e}", archive_path.display()))?
        .len();
    if file_len < 22 {
        return Err(bad());
    }
    let tail_len = file_len.min(65557) as usize;
    let tail_start = file_len - tail_len as u64;
    file.seek(SeekFrom::Start(tail_start)).map_err(|_| bad())?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail).map_err(|_| bad())?;

    let u16_at = |b: &[u8], p: usize| -> Option<u16> {
        b.get(p..p + 2).map(|x| u16::from_le_bytes([x[0], x[1]]))
    };
    let u32_at = |b: &[u8], p: usize| -> Option<u32> {
        b.get(p..p + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
    };
    let u64_at = |b: &[u8], p: usize| -> Option<u64> {
        b.get(p..p + 8)
            .map(|x| u64::from_le_bytes([x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7]]))
    };

    let eocd = (0..=tail.len().saturating_sub(22))
        .rev()
        .find(|&p| tail[p..p + 4] == [0x50, 0x4b, 0x05, 0x06])
        .ok_or_else(bad)?;
    let mut count = u16_at(&tail, eocd + 10).ok_or_else(bad)? as u64;
    let mut cd_size = u32_at(&tail, eocd + 12).ok_or_else(bad)? as u64;
    let mut cd_offset = u32_at(&tail, eocd + 16).ok_or_else(bad)? as u64;

    if count == 0xffff || cd_size == 0xffff_ffff || cd_offset == 0xffff_ffff {
        if eocd < 20 || tail[eocd - 20..eocd - 16] != [0x50, 0x4b, 0x06, 0x07] {
            return Err(bad());
        }
        let z64_off = u64_at(&tail, eocd - 12).ok_or_else(bad)?;
        file.seek(SeekFrom::Start(z64_off)).map_err(|_| bad())?;
        let mut z64 = [0u8; 56];
        file.read_exact(&mut z64).map_err(|_| bad())?;
        if z64[0..4] != [0x50, 0x4b, 0x06, 0x06] {
            return Err(bad());
        }
        count = u64_at(&z64, 32).ok_or_else(bad)?;
        cd_size = u64_at(&z64, 40).ok_or_else(bad)?;
        cd_offset = u64_at(&z64, 48).ok_or_else(bad)?;
    }

    if cd_size > 64 << 20 {
        return Err(bad());
    }
    file.seek(SeekFrom::Start(cd_offset)).map_err(|_| bad())?;
    let mut cd = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd).map_err(|_| bad())?;

    fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut p = 0usize;
    for _ in 0..count {
        if cd.get(p..p + 4) != Some(&[0x50, 0x4b, 0x01, 0x02][..]) {
            return Err(bad());
        }
        let made_by = u16_at(&cd, p + 4).ok_or_else(bad)?;
        let method = u16_at(&cd, p + 10).ok_or_else(bad)?;
        let mut csize = u32_at(&cd, p + 20).ok_or_else(bad)? as u64;
        let mut usize_ = u32_at(&cd, p + 24).ok_or_else(bad)? as u64;
        let nlen = u16_at(&cd, p + 28).ok_or_else(bad)? as usize;
        let elen = u16_at(&cd, p + 30).ok_or_else(bad)? as usize;
        let clen = u16_at(&cd, p + 32).ok_or_else(bad)? as usize;
        let ext_attr = u32_at(&cd, p + 38).ok_or_else(bad)?;
        let mut local_off = u32_at(&cd, p + 42).ok_or_else(bad)? as u64;
        let name = String::from_utf8_lossy(cd.get(p + 46..p + 46 + nlen).ok_or_else(bad)?).into_owned();
        let extra = cd.get(p + 46 + nlen..p + 46 + nlen + elen).ok_or_else(bad)?;
        p += 46 + nlen + elen + clen;

        // Parse Zip64 extra field if any 32-bit field overflowed.
        if csize == 0xffff_ffff || usize_ == 0xffff_ffff || local_off == 0xffff_ffff {
            let mut ep = 0;
            while ep + 4 <= extra.len() {
                let id = u16_at(extra, ep).ok_or_else(bad)?;
                let sz = u16_at(extra, ep + 2).ok_or_else(bad)? as usize;
                let payload = extra.get(ep + 4..ep + 4 + sz).ok_or_else(bad)?;
                ep += 4 + sz;
                if id == 0x0001 {
                    let mut off = 0;
                    if usize_ == 0xffff_ffff {
                        usize_ = u64_at(payload, off).ok_or_else(bad)?;
                        off += 8;
                    }
                    if csize == 0xffff_ffff {
                        csize = u64_at(payload, off).ok_or_else(bad)?;
                        off += 8;
                    }
                    if local_off == 0xffff_ffff {
                        local_off = u64_at(payload, off).ok_or_else(bad)?;
                    }
                    break;
                }
            }
        }

        let is_dir = name.ends_with('/') || name.ends_with('\\');
        let Some(rel) = safe_rel_path(&name, strip_prefix) else {
            continue;
        };
        let full = dest.join(&rel);
        if is_dir {
            fs::create_dir_all(&full).map_err(|e| format!("{}: {e}", full.display()))?;
            continue;
        }
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        file.seek(SeekFrom::Start(local_off)).map_err(|_| bad())?;
        let mut lhdr = [0u8; 30];
        file.read_exact(&mut lhdr).map_err(|_| bad())?;
        if lhdr[0..4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(bad());
        }
        let lnlen = u16_at(&lhdr, 26).ok_or_else(bad)? as u64;
        let lelen = u16_at(&lhdr, 28).ok_or_else(bad)? as u64;
        file.seek(SeekFrom::Start(local_off + 30 + lnlen + lelen))
            .map_err(|_| bad())?;

        let out = File::create(&full).map_err(|e| format!("{}: {e}", full.display()))?;
        let mut writer = BufWriter::new(out);
        let written = match method {
            0 => io::copy(&mut (&mut file).take(csize), &mut writer)
                .map_err(|e| format!("{}: {e}", full.display()))?,
            8 => {
                let mut dec = flate2::read::DeflateDecoder::new((&mut file).take(csize));
                io::copy(&mut dec, &mut writer)
                    .map_err(|e| format!("{}: {e}", full.display()))?
            }
            _ => return Err(bad()),
        };
        if written != usize_ {
            return Err(bad());
        }
        writer.flush().map_err(|e| format!("{}: {e}", full.display()))?;
        drop(writer);
        #[cfg(unix)]
        if (made_by >> 8) == 3 {
            use std::os::unix::fs::PermissionsExt;
            let perms = (ext_attr >> 16) & 0o777;
            if perms != 0 {
                let _ = fs::set_permissions(&full, fs::Permissions::from_mode(perms));
            }
        }
        #[cfg(not(unix))]
        let _ = (made_by, ext_attr);
    }
    Ok(())
}

/// Lexically normalize `.` and `..` components without requiring the path to exist on disk.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(unix)]
fn check_quarto_link_replaceable(dest: &Path, bin_dir: &Path, quarto_root: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dest) {
        Ok(meta) => {
            if !meta.file_type().is_symlink() {
                return Err(format!("{}: exists and is not a symlink we manage", dest.display()));
            }
            let target = fs::read_link(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            let resolved = if target.is_absolute() {
                target
            } else {
                bin_dir.join(target)
            };
            let norm_target = normalize_lexical(&resolved);
            let norm_root = normalize_lexical(quarto_root);
            if norm_target.starts_with(&norm_root) {
                return Ok(());
            }
            if let (Ok(ct), Ok(cr)) = (fs::canonicalize(&resolved), fs::canonicalize(quarto_root))
                && ct.starts_with(&cr)
            {
                return Ok(());
            }
            Err(format!("{}: exists and points outside {}", dest.display(), quarto_root.display()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", dest.display())),
    }
}

#[cfg(unix)]
fn put_quarto_symlink(bin_dir: &Path, tree_dir: &Path, quarto_root: &Path) -> Result<PathBuf, String> {
    let dest = bin_dir.join("quarto");
    check_quarto_link_replaceable(&dest, bin_dir, quarto_root)?;
    fs::create_dir_all(bin_dir).map_err(|e| format!("{}: {e}", bin_dir.display()))?;
    let target = tree_dir.join("bin").join("quarto");
    let tmp = bin_dir.join(format!(".quarto.{}.part", unique_suffix()));
    let res = (|| -> Result<(), String> {
        std::os::unix::fs::symlink(&target, &tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        fs::rename(&tmp, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res?;
    Ok(dest)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn check_quarto_cmd_replaceable(dest: &Path, quarto_root: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dest) {
        Ok(meta) => {
            if !meta.file_type().is_file() {
                return Err(format!("{}: exists and is not a regular file", dest.display()));
            }
            let content = fs::read_to_string(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            let root_norm = normalize_lexical(quarto_root).to_string_lossy().replace('/', "\\");
            let content_norm = content.replace('/', "\\");
            if content.starts_with("@\"") && content_norm.contains(&root_norm) {
                return Ok(());
            }
            Err(format!("{}: exists and is not an octavo quarto shim", dest.display()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", dest.display())),
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn put_quarto_cmd(bin_dir: &Path, tree_dir: &Path, quarto_root: &Path) -> Result<PathBuf, String> {
    let dest = bin_dir.join("quarto.cmd");
    check_quarto_cmd_replaceable(&dest, quarto_root)?;
    fs::create_dir_all(bin_dir).map_err(|e| format!("{}: {e}", bin_dir.display()))?;
    let target = tree_dir.join("bin").join("quarto.cmd");
    let target_str = target.to_string_lossy().replace('/', "\\");
    let body = format!("@\"{target_str}\" %*\r\n");
    let tmp = bin_dir.join(format!(".quarto.cmd.{}.part", unique_suffix()));
    let res = (|| -> Result<(), String> {
        fs::write(&tmp, body.as_bytes()).map_err(|e| format!("{}: {e}", tmp.display()))?;
        fs::rename(&tmp, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res?;
    Ok(dest)
}

/// Ensure Quarto (>= 1.4) is runnable, downloading the pinned tree into
/// `<home>/.local/share/octavo/quarto/<ver>/` and placing the symlink/shim in `<home>/.local/bin`.
fn ensure_quarto_in(home: &Path, path_env: Option<&OsStr>) -> Result<(PathBuf, bool), String> {
    let bin_dir = home.join(".local").join("bin");
    if let Some(existing) = find_existing_quarto(&bin_dir, path_env) {
        let path_str = existing.to_string_lossy().into_owned();
        eprintln!(
            "{}",
            t("{tool} is already installed: {path}", &[("tool", "quarto"), ("path", &path_str)])
        );
        return Ok((existing, true));
    }

    let (os, arch) = current_platform();
    let build = pinned_tree_for(QUARTO_BUILDS, os, arch)?;
    let quarto_root = home.join(".local").join("share").join("octavo").join("quarto");
    let tree_dir = quarto_root.join(QUARTO_VER);

    // Fail fast before downloading 146-248 MB if ~/.local/bin/quarto(.cmd) cannot be replaced.
    #[cfg(unix)]
    check_quarto_link_replaceable(&bin_dir.join("quarto"), &bin_dir, &quarto_root)?;
    #[cfg(windows)]
    check_quarto_cmd_replaceable(&bin_dir.join("quarto.cmd"), &quarto_root)?;

    eprintln!(
        "{}",
        t("Fetching {tool} {version}...", &[("tool", "quarto"), ("version", QUARTO_VER)])
    );
    let archive_guard =
        download_to_file_checked(build.url, build.sha256, QUARTO_ARCHIVE_LIMIT, &quarto_root)?;

    eprintln!(
        "{}",
        t("Extracting {tool} {version}...", &[("tool", "quarto"), ("version", QUARTO_VER)])
    );
    let mut tmp_tree = TempPath::dir(quarto_root.join(format!(".{QUARTO_VER}-{}.part", unique_suffix())));
    match build.kind {
        ArchiveKind::TarGz => extract_tar_gz_tree(archive_guard.path(), tmp_tree.path(), build.strip_prefix)?,
        ArchiveKind::Zip => extract_zip_tree(archive_guard.path(), tmp_tree.path(), build.strip_prefix)?,
    }
    // Archive is no longer needed; free disk space before finishing.
    drop(archive_guard);

    let entry_rel = if cfg!(windows) {
        Path::new("bin").join("quarto.cmd")
    } else {
        Path::new("bin").join("quarto")
    };
    if !tmp_tree.path().join(&entry_rel).is_file() {
        return Err(format!("{}: missing {}", build.url, entry_rel.display()));
    }

    // Atomically swap into `<home>/.local/share/octavo/quarto/<ver>/`.
    let old_backup = if tree_dir.exists() {
        let bak = quarto_root.join(format!(".{QUARTO_VER}-{}.old", unique_suffix()));
        fs::rename(&tree_dir, &bak).map_err(|e| format!("{}: {e}", tree_dir.display()))?;
        Some(bak)
    } else {
        None
    };
    if let Err(e) = fs::rename(tmp_tree.path(), &tree_dir) {
        if let Some(ref bak) = old_backup {
            let _ = fs::rename(bak, &tree_dir);
        }
        return Err(format!("{}: {e}", tree_dir.display()));
    }
    tmp_tree.disarm();
    if let Some(bak) = old_backup {
        let _ = fs::remove_dir_all(&bak);
    }

    #[cfg(unix)]
    let cmd_path = put_quarto_symlink(&bin_dir, &tree_dir, &quarto_root)?;
    #[cfg(windows)]
    let cmd_path = put_quarto_cmd(&bin_dir, &tree_dir, &quarto_root)?;

    let path_str = cmd_path.to_string_lossy().into_owned();
    eprintln!(
        "{}",
        t("Installed {tool} to {path}", &[("tool", "quarto"), ("path", &path_str)])
    );
    Ok((cmd_path, false))
}

fn emit_json(ok: bool, tool: &str, path: Option<&Path>, already: bool, error: Option<&str>) {
    let path_str = path.map(|p| p.to_string_lossy().into_owned());
    println!(
        "{}",
        json!({
            "ok": ok,
            "tool": tool,
            "path": path_str,
            "already": already,
            "error": error,
        })
    );
}

/// `octavo tool-get [--probe | pandoc | uv | quarto | octavo-kit | fonts | fonts-ja | fonts-en]`.
pub fn command(args: &[String]) -> ExitCode {
    if args.len() == 1 && args[0] == "--probe" {
        println!("{PROBE}");
        return ExitCode::SUCCESS;
    }
    let [tool] = args else {
        eprintln!("usage: octavo tool-get [--probe | pandoc | uv | quarto | octavo-kit | fonts | fonts-ja | fonts-en]");
        return ExitCode::from(2);
    };

    let home = match user_home_dir() {
        Ok(h) => h,
        Err(err) => {
            eprintln!("{}", t("{tool}: {error}", &[("tool", tool), ("error", &err)]));
            emit_json(false, tool, None, false, Some(&err));
            return ExitCode::from(1);
        }
    };
    let bin_dir = home.join(".local").join("bin");
    let path_env = std::env::var_os("PATH");

    match tool.as_str() {
        "pandoc" => match ensure_binary_in(BinaryTool::Pandoc, &bin_dir, path_env.as_deref()) {
            Ok((path, already)) => {
                emit_json(true, "pandoc", Some(&path), already, None);
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{}", t("{tool}: {error}", &[("tool", "pandoc"), ("error", &err)]));
                emit_json(false, "pandoc", None, false, Some(&err));
                ExitCode::from(1)
            }
        },
        "uv" => match ensure_binary_in(BinaryTool::Uv, &bin_dir, path_env.as_deref()) {
            Ok((path, already)) => {
                emit_json(true, "uv", Some(&path), already, None);
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{}", t("{tool}: {error}", &[("tool", "uv"), ("error", &err)]));
                emit_json(false, "uv", None, false, Some(&err));
                ExitCode::from(1)
            }
        },
        "quarto" => match ensure_quarto_in(&home, path_env.as_deref()) {
            Ok((path, already)) => {
                emit_json(true, "quarto", Some(&path), already, None);
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{}", t("{tool}: {error}", &[("tool", "quarto"), ("error", &err)]));
                emit_json(false, "quarto", None, false, Some(&err));
                ExitCode::from(1)
            }
        },
        "octavo-kit" => match ensure_octavo_kit(&bin_dir, path_env.as_deref()) {
            Ok(path) => {
                emit_json(true, "octavo-kit", path.as_deref(), false, None);
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{}", t("{tool}: {error}", &[("tool", "octavo-kit"), ("error", &err)]));
                emit_json(false, "octavo-kit", None, false, Some(&err));
                ExitCode::from(1)
            }
        },
        "fonts" | "fonts-ja" | "fonts-en" => match fontget::ahead(tool) {
            Ok((path, already)) => {
                emit_json(true, tool, Some(&path), already, None);
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{}", t("{tool}: {error}", &[("tool", tool), ("error", &err)]));
                emit_json(false, tool, None, false, Some(&err));
                ExitCode::from(1)
            }
        },
        other => {
            let err = format!("unknown tool: {other}");
            eprintln!("{}", t("{tool}: {error}", &[("tool", other), ("error", &err)]));
            emit_json(false, other, None, false, Some(&err));
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_tar_entry_full(
        tar: &mut Vec<u8>,
        name: &str,
        prefix: &str,
        typeflag: u8,
        mode: u32,
        linkname: &str,
        data: &[u8],
    ) {
        let mut hdr = [0u8; 512];
        let nb = name.as_bytes();
        hdr[..nb.len()].copy_from_slice(nb);
        let mode_s = format!("{mode:07o}");
        hdr[100..107].copy_from_slice(mode_s.as_bytes());
        let size_s = format!("{:011o}", data.len());
        hdr[124..135].copy_from_slice(size_s.as_bytes());
        hdr[156] = typeflag;
        let lb = linkname.as_bytes();
        hdr[157..157 + lb.len()].copy_from_slice(lb);
        hdr[257..263].copy_from_slice(b"ustar\0");
        hdr[263..265].copy_from_slice(b"00");
        let pb = prefix.as_bytes();
        hdr[345..345 + pb.len()].copy_from_slice(pb);
        hdr[148..156].copy_from_slice(b"        ");
        let sum: u64 = hdr.iter().map(|&b| b as u64).sum();
        let cksum = format!("{sum:06o}\0 ");
        hdr[148..156].copy_from_slice(cksum.as_bytes());
        tar.extend_from_slice(&hdr);
        tar.extend_from_slice(data);
        let pad = (512 - (data.len() % 512)) % 512;
        tar.extend(std::iter::repeat_n(0u8, pad));
    }

    fn write_tar_entry(tar: &mut Vec<u8>, name: &str, prefix: &str, typeflag: u8, data: &[u8]) {
        write_tar_entry_full(tar, name, prefix, typeflag, 0o755, "", data);
    }

    fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(raw).unwrap();
        enc.finish().unwrap()
    }

    fn build_zip(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
        let mut z = Vec::new();
        let mut central = Vec::new();
        for &(name, plain, method) in entries {
            let compressed = match method {
                0 => plain.to_vec(),
                8 => {
                    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                    e.write_all(plain).unwrap();
                    e.finish().unwrap()
                }
                _ => panic!("unsupported method"),
            };
            let off = z.len() as u32;
            z.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0]);
            z.extend_from_slice(&method.to_le_bytes());
            z.extend_from_slice(&[0; 8]);
            z.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            z.extend_from_slice(&(plain.len() as u32).to_le_bytes());
            z.extend_from_slice(&(name.len() as u16).to_le_bytes());
            z.extend_from_slice(&[0, 0]);
            z.extend_from_slice(name.as_bytes());
            z.extend_from_slice(&compressed);

            central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
            central.extend_from_slice(&method.to_le_bytes());
            let mut crc = flate2::Crc::new();
            crc.update(plain);
            central.extend_from_slice(&[0; 4]);
            central.extend_from_slice(&crc.sum().to_le_bytes());
            central.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            central.extend_from_slice(&(plain.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&off.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd = z.len() as u32;
        z.extend_from_slice(&central);
        z.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        z.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        z.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        z.extend_from_slice(&(central.len() as u32).to_le_bytes());
        z.extend_from_slice(&cd.to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        z
    }

    #[test]
    fn tar_gz_extracts_regular_files_including_prefix_gnu_long_and_pax() {
        let mut tar = Vec::new();
        // Directory entry (ignored)
        write_tar_entry(&mut tar, "pandoc-3.11/bin/", "", b'5', b"");
        // Plain regular file
        write_tar_entry(&mut tar, "pandoc-3.11/bin/pandoc", "", b'0', b"PANDOC_BIN");
        // Regular file using ustar prefix
        write_tar_entry(&mut tar, "uvx", "uv-x86_64-unknown-linux-musl", b'0', b"UVX_BIN");
        // Symlink whose name is requested: must NOT be extracted
        write_tar_entry(&mut tar, "link-target", "", b'2', b"");
        // GNU long-name 'L' entry
        let long_path = format!("{}/bin/tool", "a".repeat(110));
        let mut long_payload = long_path.as_bytes().to_vec();
        long_payload.push(0);
        write_tar_entry(&mut tar, "././@LongLink", "", b'L', &long_payload);
        write_tar_entry(&mut tar, "truncated", "", b'0', b"LONG_BIN");
        // PAX 'x' entry with path=...
        let pax_body = "path=pax-dir/sub/bin\n";
        let pax_rec = format!("{} {pax_body}", pax_body.len() + 3);
        write_tar_entry(&mut tar, "PaxHeader", "", b'x', pax_rec.as_bytes());
        write_tar_entry(&mut tar, "ignored-short-name", "", b'0', b"PAX_BIN");
        // Extra unwanted regular file
        write_tar_entry(&mut tar, "README.md", "", b'0', b"ignore me");
        // Two 512-byte zero end-of-archive blocks
        tar.extend(std::iter::repeat_n(0u8, 1024));

        let gz = gzip_bytes(&tar);
        let want = [
            "pandoc-3.11/bin/pandoc",
            "uv-x86_64-unknown-linux-musl/uvx",
            "link-target",
            long_path.as_str(),
            "pax-dir/sub/bin",
        ];
        let got = untar_gz(&gz, &want).unwrap();
        assert_eq!(
            got,
            vec![
                ("pandoc-3.11/bin/pandoc".to_string(), b"PANDOC_BIN".to_vec()),
                ("uv-x86_64-unknown-linux-musl/uvx".to_string(), b"UVX_BIN".to_vec()),
                (long_path, b"LONG_BIN".to_vec()),
                ("pax-dir/sub/bin".to_string(), b"PAX_BIN".to_vec()),
            ]
        );

        // Non-gzip data is rejected
        assert!(untar_gz(b"not gzip", &["a"]).is_err());
        // Corrupt checksum is rejected
        let mut bad_tar = tar.clone();
        bad_tar[0] ^= 0xff;
        assert!(untar_gz(&gzip_bytes(&bad_tar), &["pandoc-3.11/bin/pandoc"]).is_err());
    }

    #[test]
    fn zip_extraction_and_sha_check() {
        let zip = build_zip(&[
            ("pandoc-3.11/pandoc.exe", b"PANDOC_EXE_BYTES", 8),
            ("uv.exe", b"UV_EXE", 0),
            ("uvx.exe", b"UVX_EXE_DEFLATED_UVX_EXE_DEFLATED", 8),
            ("README.txt", b"unused", 0),
        ]);
        let sha = fontget::sha_hex(&zip);
        assert!(fontget::checked(zip.clone(), &sha, "test.zip").is_ok());
        assert!(fontget::checked(zip.clone(), &"0".repeat(64), "test.zip").is_err());

        let got = extract_archive(ArchiveKind::Zip, &zip, &["pandoc-3.11/pandoc.exe", "uvx.exe"]).unwrap();
        assert_eq!(
            got,
            vec![
                ("pandoc-3.11/pandoc.exe".to_string(), b"PANDOC_EXE_BYTES".to_vec()),
                ("uvx.exe".to_string(), b"UVX_EXE_DEFLATED_UVX_EXE_DEFLATED".to_vec()),
            ]
        );
    }

    #[test]
    fn platform_table_covers_every_target_with_valid_sha256s() {
        let targets = [
            ("linux", "x86_64"),
            ("linux", "aarch64"),
            ("macos", "aarch64"),
            ("macos", "x86_64"),
            ("windows", "x86_64"),
            ("windows", "aarch64"),
        ];
        for &(table, ver, expected_members) in &[
            (PANDOC_BUILDS, PANDOC_VER, 1usize),
            (UV_BUILDS, UV_VER, 2usize),
        ] {
            for &(os, arch) in &targets {
                let b = pinned_for(table, os, arch).expect("target present");
                assert!(b.url.starts_with("https://"), "{}", b.url);
                assert!(b.url.contains(ver), "{}", b.url);
                assert_eq!(b.sha256.len(), 64, "{}", b.url);
                assert!(
                    b.sha256.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')),
                    "non-hex sha256 for {}",
                    b.url
                );
                assert_eq!(b.members.len(), expected_members, "{}", b.url);
                for m in b.members {
                    if os == "windows" {
                        assert!(m.dest_name.ends_with(".exe"), "{}", m.dest_name);
                    } else {
                        assert!(!m.dest_name.ends_with(".exe"), "{}", m.dest_name);
                    }
                }
            }
            assert_eq!(
                pinned_for(table, "freebsd", "riscv64").unwrap_err(),
                "no pinned build for this platform"
            );
        }

        assert!(pinned_for(UV_BUILDS, "windows", "aarch64").unwrap().url.contains("aarch64"));
        for &(os, arch) in &targets {
            let b = pinned_tree_for(QUARTO_BUILDS, os, arch).expect("quarto target present");
            assert!(b.url.starts_with("https://"), "{}", b.url);
            assert!(b.url.contains(QUARTO_VER), "{}", b.url);
            assert_eq!(b.sha256.len(), 64, "{}", b.url);
            assert!(
                b.sha256.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')),
                "non-hex sha256 for {}",
                b.url
            );
            if os == "linux" {
                assert_eq!(b.kind, ArchiveKind::TarGz);
                assert!(b.strip_prefix.is_some());
            } else if os == "macos" {
                assert_eq!(b.kind, ArchiveKind::TarGz);
                assert!(b.strip_prefix.is_none());
            } else {
                assert_eq!(b.kind, ArchiveKind::Zip);
                assert!(b.strip_prefix.is_none());
            }
        }
        assert_eq!(
            pinned_tree_for(QUARTO_BUILDS, "freebsd", "riscv64").unwrap_err(),
            "no pinned build for this platform"
        );
    }

    #[test]
    fn versions_match_setup_sh() {
        let setup = include_str!("../../setup.sh");
        let find_var = |name: &str| -> Option<String> {
            let prefix = format!("{name}=\"");
            setup.lines().find_map(|line| {
                let rest = line.trim().strip_prefix(&prefix)?;
                let val = rest.split('"').next()?;
                Some(val.to_string())
            })
        };
        assert_eq!(find_var("PANDOC_VER").as_deref(), Some(PANDOC_VER));
        assert_eq!(find_var("UV_VER").as_deref(), Some(UV_VER));
        assert_eq!(find_var("QUARTO_VER").as_deref(), Some(QUARTO_VER));
    }

    #[test]
    fn probe_matches_protocol() {
        assert_eq!(PROBE, "octavo tool-get 1");
        assert_eq!(command(&["--probe".to_string()]), ExitCode::SUCCESS);
    }

    #[test]
    fn version_parsing_and_comparison() {
        assert!(version_line_ok(BinaryTool::Pandoc, "pandoc 3.11"));
        assert!(version_line_ok(BinaryTool::Pandoc, "pandoc 3.11.0.1"));
        assert!(version_line_ok(BinaryTool::Pandoc, "pandoc 3.12"));
        assert!(version_line_ok(BinaryTool::Pandoc, "pandoc 4.0"));
        assert!(version_line_ok(BinaryTool::Pandoc, "pandoc.exe 3.11"));
        assert!(!version_line_ok(BinaryTool::Pandoc, "pandoc 3.9"));
        assert!(!version_line_ok(BinaryTool::Pandoc, "pandoc 3.10.9"));
        assert!(!version_line_ok(BinaryTool::Pandoc, "pandoc 2.17.1.1"));
        assert!(!version_line_ok(BinaryTool::Pandoc, "something 3.11"));

        assert!(version_line_ok(BinaryTool::Uv, "uv 0.12.18 (abcdef123 2026-01-01)"));
        assert!(version_line_ok(BinaryTool::Uv, "uv 0.5.0"));
        assert!(version_line_ok(BinaryTool::Uv, "uv.exe 0.12.18"));
        assert!(!version_line_ok(BinaryTool::Uv, "python 3.12"));

        assert!(quarto_version_ok("1.10.18"));
        assert!(quarto_version_ok("1.4.0"));
        assert!(quarto_version_ok("1.4.554"));
        assert!(quarto_version_ok("2.0.0"));
        assert!(quarto_version_ok("1.10.18-dev"));
        assert!(!quarto_version_ok("1.3.450"));
        assert!(!quarto_version_ok("0.9.649"));
        assert!(!quarto_version_ok("1"));
        assert!(!quarto_version_ok("quarto 1.10.18"));
        assert!(!quarto_version_ok(""));
    }

    #[test]
    fn tar_gz_tree_keeps_modes_skips_appledouble_ignores_pax_xattr_and_guards_symlinks() {
        let root = std::env::temp_dir().join(format!("octavo-toolget-tar-tree-{}", unique_suffix()));
        fs::create_dir_all(&root).unwrap();

        let pax_rec = |kv: &str| -> String {
            let body = format!("{kv}\n");
            // length includes digits + space + body
            let mut n = body.len() + 2;
            loop {
                let s = format!("{n} {body}");
                if s.len() == n {
                    return s;
                }
                n = s.len();
            }
        };

        // 1. macOS-style tarball (`./bin`, `./share`, AppleDouble `._*`, PAX xattr, symlinks)
        let mut tar = Vec::new();
        // PAX xattr header before ./bin/quarto
        let xattr_pax = format!(
            "{}{}",
            pax_rec("SCHILY.xattr.com.apple.quarantine=0081;00000000;Safari;"),
            pax_rec("LIBARCHIVE.xattr.com.apple.provenance=abc")
        );
        write_tar_entry_full(&mut tar, "PaxHeaders/quarto", "", b'x', 0o644, "", xattr_pax.as_bytes());
        write_tar_entry_full(&mut tar, "./bin/quarto", "", b'0', 0o755, "", b"#!/bin/sh\necho 1.10.18\n");
        // AppleDouble file must be skipped
        write_tar_entry_full(&mut tar, "./bin/._quarto", "", b'0', 0o644, "", b"APPLEDOUBLE");
        // Regular non-executable data file keeps 0644 mode
        write_tar_entry_full(
            &mut tar,
            "./share/extension-subtrees/julia-engine/AGENTS.md",
            "",
            b'0',
            0o644,
            "",
            b"agents doc",
        );
        // Symlink inside the tree -> kept on Unix
        write_tar_entry_full(
            &mut tar,
            "./share/extension-subtrees/julia-engine/CLAUDE.md",
            "",
            b'2',
            0o777,
            "AGENTS.md",
            b"",
        );
        // Symlink escaping with `..` -> skipped
        write_tar_entry_full(
            &mut tar,
            "./share/escape-rel",
            "",
            b'2',
            0o777,
            "../../outside",
            b"",
        );
        // Symlink with absolute target -> skipped
        write_tar_entry_full(
            &mut tar,
            "./share/escape-abs",
            "",
            b'2',
            0o777,
            "/etc/passwd",
            b"",
        );
        // Path traversal member -> skipped
        write_tar_entry_full(&mut tar, "../evil", "", b'0', 0o644, "", b"nope");
        tar.extend(std::iter::repeat_n(0u8, 1024));

        let archive = root.join("macos.tar.gz");
        fs::write(&archive, gzip_bytes(&tar)).unwrap();
        let dest = root.join("out-macos");
        extract_tar_gz_tree(&archive, &dest, None).unwrap();

        assert_eq!(fs::read(dest.join("bin/quarto")).unwrap(), b"#!/bin/sh\necho 1.10.18\n");
        assert!(!dest.join("bin/._quarto").exists());
        assert!(!root.join("evil").exists());
        assert!(!dest.join("share/escape-rel").exists());
        assert!(!dest.join("share/escape-abs").exists());
        assert_eq!(
            fs::read(dest.join("share/extension-subtrees/julia-engine/AGENTS.md")).unwrap(),
            b"agents doc"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(dest.join("bin/quarto")).unwrap().permissions().mode() & 0o777,
                0o755
            );
            assert_eq!(
                fs::metadata(dest.join("share/extension-subtrees/julia-engine/AGENTS.md"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o644
            );
            let link = dest.join("share/extension-subtrees/julia-engine/CLAUDE.md");
            assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
            assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from("AGENTS.md"));
            assert_eq!(fs::read(&link).unwrap(), b"agents doc");
        }

        // 2. Linux-style tarball with `quarto-1.10.18/` top folder stripped
        let mut ltar = Vec::new();
        write_tar_entry_full(&mut ltar, "quarto-1.10.18/", "", b'5', 0o755, "", b"");
        write_tar_entry_full(&mut ltar, "quarto-1.10.18/bin/quarto", "", b'0', 0o755, "", b"LINUX_Q");
        write_tar_entry_full(&mut ltar, "quarto-1.10.18/share/data.txt", "", b'0', 0o640, "", b"DATA");
        ltar.extend(std::iter::repeat_n(0u8, 1024));
        let larchive = root.join("linux.tar.gz");
        fs::write(&larchive, gzip_bytes(&ltar)).unwrap();
        let ldest = root.join("out-linux");
        extract_tar_gz_tree(&larchive, &ldest, Some("quarto-1.10.18/")).unwrap();
        assert_eq!(fs::read(ldest.join("bin/quarto")).unwrap(), b"LINUX_Q");
        assert_eq!(fs::read(ldest.join("share/data.txt")).unwrap(), b"DATA");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(ldest.join("share/data.txt")).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn zip_tree_extracts_streaming_and_skips_appledouble_and_traversal() {
        let root = std::env::temp_dir().join(format!("octavo-toolget-zip-tree-{}", unique_suffix()));
        fs::create_dir_all(&root).unwrap();
        let zip_bytes = build_zip(&[
            ("bin/quarto.cmd", b"@echo 1.10.18\r\n", 0),
            ("bin/quarto.exe", b"EXE_PAYLOAD_REPEATED_EXE_PAYLOAD_REPEATED", 8),
            ("share/._hidden", b"skip", 0),
            ("../escape.txt", b"no", 0),
            ("share/info.txt", b"hello", 8),
        ]);
        let zip_path = root.join("quarto-win.zip");
        fs::write(&zip_path, &zip_bytes).unwrap();
        let dest = root.join("out-win");
        extract_zip_tree(&zip_path, &dest, None).unwrap();

        assert_eq!(fs::read(dest.join("bin/quarto.cmd")).unwrap(), b"@echo 1.10.18\r\n");
        assert_eq!(
            fs::read(dest.join("bin/quarto.exe")).unwrap(),
            b"EXE_PAYLOAD_REPEATED_EXE_PAYLOAD_REPEATED"
        );
        assert_eq!(fs::read(dest.join("share/info.txt")).unwrap(), b"hello");
        assert!(!dest.join("share/._hidden").exists());
        assert!(!root.join("escape.txt").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn quarto_symlink_and_cmd_shim_replace_ours_and_refuse_foreign() {
        let root = std::env::temp_dir().join(format!("octavo-toolget-shim-{}", unique_suffix()));
        let bin_dir = root.join(".local/bin");
        let quarto_root = root.join(".local/share/octavo/quarto");
        let old_tree = quarto_root.join("1.9.0");
        let new_tree = quarto_root.join(QUARTO_VER);
        fs::create_dir_all(old_tree.join("bin")).unwrap();
        fs::create_dir_all(new_tree.join("bin")).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        fs::write(old_tree.join("bin/quarto"), b"old").unwrap();
        fs::write(new_tree.join("bin/quarto"), b"new").unwrap();
        fs::write(new_tree.join("bin/quarto.cmd"), b"new").unwrap();

        // Unix symlink tests
        #[cfg(unix)]
        {
            // Fresh install creates symlink
            let link = put_quarto_symlink(&bin_dir, &old_tree, &quarto_root).unwrap();
            assert_eq!(fs::read_link(&link).unwrap(), old_tree.join("bin/quarto"));
            // Replacing an old symlink of ours succeeds
            put_quarto_symlink(&bin_dir, &new_tree, &quarto_root).unwrap();
            assert_eq!(fs::read_link(&link).unwrap(), new_tree.join("bin/quarto"));
            // Foreign symlink is refused
            fs::remove_file(&link).unwrap();
            let foreign = root.join("other/quarto");
            fs::create_dir_all(foreign.parent().unwrap()).unwrap();
            fs::write(&foreign, b"foreign").unwrap();
            std::os::unix::fs::symlink(&foreign, &link).unwrap();
            assert!(put_quarto_symlink(&bin_dir, &new_tree, &quarto_root).is_err());
            assert_eq!(fs::read_link(&link).unwrap(), foreign);
            // Regular file is refused
            fs::remove_file(&link).unwrap();
            fs::write(&link, b"regular").unwrap();
            assert!(put_quarto_symlink(&bin_dir, &new_tree, &quarto_root).is_err());
            assert_eq!(fs::read(&link).unwrap(), b"regular");
        }

        // Windows .cmd shim tests (run on every platform)
        let cmd_path = put_quarto_cmd(&bin_dir, &old_tree, &quarto_root).unwrap();
        let old_body = fs::read_to_string(&cmd_path).unwrap();
        assert!(old_body.ends_with("\r\n"));
        assert!(old_body.starts_with("@\""));
        assert!(old_body.contains("\\bin\\quarto.cmd\" %*\r\n"));
        // Replacing an old shim of ours succeeds
        put_quarto_cmd(&bin_dir, &new_tree, &quarto_root).unwrap();
        let new_body = fs::read_to_string(&cmd_path).unwrap();
        assert!(new_body.contains(QUARTO_VER));
        assert!(new_body.ends_with("\r\n"));
        // Foreign regular file is refused
        fs::write(&cmd_path, b"@echo foreign\r\n").unwrap();
        assert!(put_quarto_cmd(&bin_dir, &new_tree, &quarto_root).is_err());
        // Directory is refused
        fs::remove_file(&cmd_path).unwrap();
        fs::create_dir(&cmd_path).unwrap();
        assert!(put_quarto_cmd(&bin_dir, &new_tree, &quarto_root).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn put_executable_replaces_regular_files_and_refuses_non_regular() {
        let dir = std::env::temp_dir().join(format!(
            "octavo-toolget-put-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();

        // Writes a new regular file
        let p = put_executable(&dir, "tool", b"v1").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"v1");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o755);
        }

        // Replaces an existing regular file
        put_executable(&dir, "tool", b"v2").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"v2");

        // Refuses a directory
        let sub = dir.join("adir");
        fs::create_dir(&sub).unwrap();
        assert!(put_executable(&dir, "adir", b"x").is_err());

        // Refuses a symlink
        #[cfg(unix)]
        {
            let link = dir.join("alink");
            std::os::unix::fs::symlink(&p, &link).unwrap();
            assert!(put_executable(&dir, "alink", b"x").is_err());
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn fetches_pandoc_and_uv_into_temp_home() {
        let home = std::env::temp_dir().join(format!(
            "octavo-toolget-net-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let bin_dir = home.join(".local").join("bin");

        let (pandoc_path, already) = ensure_binary_in(BinaryTool::Pandoc, &bin_dir, None).unwrap();
        assert!(!already);
        assert!(pandoc_path.starts_with(&bin_dir));
        let out = Command::new(&pandoc_path).arg("--version").output().unwrap();
        assert!(out.status.success());
        let first = String::from_utf8_lossy(&out.stdout);
        let first_line = first.lines().next().unwrap_or("");
        assert!(version_line_ok(BinaryTool::Pandoc, first_line), "unexpected pandoc --version: {first_line}");
        assert!(first_line.contains(PANDOC_VER), "unexpected pandoc --version: {first_line}");
        // Second call finds it already there
        let (pandoc_path2, already2) = ensure_binary_in(BinaryTool::Pandoc, &bin_dir, None).unwrap();
        assert!(already2);
        assert_eq!(pandoc_path2, pandoc_path);

        let (uv_path, already) = ensure_binary_in(BinaryTool::Uv, &bin_dir, None).unwrap();
        assert!(!already);
        assert!(uv_path.starts_with(&bin_dir));
        let out = Command::new(&uv_path).arg("--version").output().unwrap();
        assert!(out.status.success());
        let first = String::from_utf8_lossy(&out.stdout);
        let first_line = first.lines().next().unwrap_or("");
        assert!(version_line_ok(BinaryTool::Uv, first_line), "unexpected uv --version: {first_line}");
        assert!(first_line.contains(UV_VER), "unexpected uv --version: {first_line}");
        let uvx_path = bin_dir.join(if cfg!(windows) { "uvx.exe" } else { "uvx" });
        assert!(uvx_path.is_file());
        let uvx_out = Command::new(&uvx_path).arg("--version").output().unwrap();
        assert!(uvx_out.status.success());
        // Second call finds uv already there
        let (uv_path2, already2) = ensure_binary_in(BinaryTool::Uv, &bin_dir, None).unwrap();
        assert!(already2);
        assert_eq!(uv_path2, uv_path);

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    #[ignore]
    fn fetches_quarto_into_temp_home() {
        let home = std::env::temp_dir().join(format!("octavo-toolget-quarto-net-{}", unique_suffix()));
        let (q_path, already) = ensure_quarto_in(&home, None).unwrap();
        assert!(!already);
        assert!(q_path.starts_with(home.join(".local").join("bin")));
        let out = Command::new(&q_path).arg("--version").output().unwrap();
        assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
        let first = String::from_utf8_lossy(&out.stdout);
        let first_line = first.lines().next().unwrap_or("");
        assert!(quarto_version_ok(first_line), "unexpected quarto --version: {first_line}");
        assert_eq!(first_line.trim(), QUARTO_VER);
        // Second call finds quarto already there
        let (q_path2, already2) = ensure_quarto_in(&home, None).unwrap();
        assert!(already2);
        assert_eq!(q_path2, q_path);

        let _ = fs::remove_dir_all(&home);
    }
}
