//! Port of `octavo/pandocrun.py` and `octavo/mdconvert.py`.
//!
//! Markdown conversion runs in-process via `crate::markdown`, and citations run in-process via
//! `crate::citestep` (falling back to the `pandoc` executable only when `citestep` refuses),
//! sharing the same arguments and cache file (`.<stem>.octavo-md2typst.json`).

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, OnceLock};

use regex::Regex;
use serde_json::{Value, json};

use crate::markdown::{self, Options};
use crate::prepare::md as mdlib;

const FORMAT: u32 = 1;
const LEAD: &str = "X ";
const SEP_MD: &str = "\n\n```{=typst}\n// octavo-cite\n```\n\n";
const CITE_FILTERS: &[&str] = &["citecache.lua", "japanese.lua", "citeproc.lua"];
/// The pandoc version `citestep::run` reproduces (used to build citation args when pandoc is absent).
const RUST_CITESTEP_VERSION: &[u32] = &[3, 11];
/// Fixed version marker in `.octavo-md2typst.json` when pandoc is absent (matches `octavo/mdconvert.py`).
pub const RUST_CITESTEP_KEY: &str = "rust-citestep-1";

fn pandoc_not_found() -> String {
    format!(
        "{}\n  Ubuntu/WSL: sudo apt install pandoc\n  macOS: brew install pandoc\n  Windows: winget install JohnMacFarlane.Pandoc\n  {}",
        crate::build::tr_text("pandoc not found.", &[]),
        crate::build::tr_text(
            "For a newer one, take the .deb from https://github.com/jgm/pandoc/releases (apt's is often old)",
            &[],
        ),
    )
}

static SEP_OUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^// octavo-cite[ \t]*\n?").unwrap());
static MARK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("\u{E000}([^\u{E001}]*)\u{E001}").unwrap());
static END_MARK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\n*\u{E000}end\u{E001}\n*\z").unwrap());
static NOTE_STYLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<style\b[^>]*\bclass="note""#).unwrap());
static NOCITE_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^nocite\s*:").unwrap());
static DIGITS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());

// ---------------------------------------------------------------- SHA-1 (RFC 3174)

/// Minimal pure-Rust SHA-1 digest (matches Python's `hashlib.sha1`).
pub struct Sha1 {
    state: [u32; 5],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha1 {
    pub fn new() -> Self {
        Self {
            state: [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0],
            buf: [0; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len += data.len() as u64;
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.process_block(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.process_block(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn hexdigest(mut self) -> String {
        let total_bits = self.total_len * 8;
        self.update(&[0x80]);
        let pad_zeros = if self.buf_len <= 56 {
            56 - self.buf_len
        } else {
            120 - self.buf_len
        };
        let zeros = [0u8; 64];
        let mut rem = pad_zeros;
        while rem > 0 {
            let chunk = rem.min(64);
            self.update(&zeros[..chunk]);
            rem -= chunk;
        }
        self.update(&total_bits.to_be_bytes());
        let mut out = String::with_capacity(40);
        for word in self.state {
            out.push_str(&format!("{word:08x}"));
        }
        out
    }

    fn process_block(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 80];
        for (i, &chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(chunk);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = self.state;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
    }
}

// ---------------------------------------------------------------- Python-exact JSON helpers

/// Encode a JSON string matching Python's `json.dumps(s, ensure_ascii=...)`.
fn py_json_str(s: &str, ensure_ascii: bool) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if ensure_ascii && !c.is_ascii() => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn py_json_str_list(items: &[String], ensure_ascii: bool) -> String {
    let inner: Vec<String> = items
        .iter()
        .map(|s| py_json_str(s, ensure_ascii))
        .collect();
    format!("[{}]", inner.join(", "))
}

// ---------------------------------------------------------------- pandocrun (octavo/pandocrun.py)

static PANDOC_VERSION: OnceLock<Option<Vec<u32>>> = OnceLock::new();
static TYPST_EXTS: OnceLock<HashSet<String>> = OnceLock::new();

pub fn pandoc_version() -> Result<&'static [u32], String> {
    let res = PANDOC_VERSION.get_or_init(|| {
        let output = Command::new("pandoc")
            .arg("-v")
            .stdin(Stdio::null())
            .output()
            .ok()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let first_line = stdout.lines().next().unwrap_or("");
        let ver_tok = first_line.split_whitespace().nth(1).unwrap_or("");
        let nums: Vec<u32> = DIGITS_RE
            .find_iter(ver_tok)
            .take(4)
            .filter_map(|m| m.as_str().parse().ok())
            .collect();
        Some(nums)
    });
    match res {
        Some(v) => Ok(v.as_slice()),
        None => Err(pandoc_not_found()),
    }
}

pub fn pandoc_version_str() -> Result<String, String> {
    Ok(pandoc_version()?
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join("."))
}

pub fn pandoc_at_least(want: &[u32]) -> bool {
    let Ok(got) = pandoc_version() else {
        return false;
    };
    got >= want
}

pub fn pandoc_require(want: &[u32], why: &str) -> Result<(), String> {
    if !pandoc_at_least(want) {
        let got = pandoc_version_str()?;
        let need = want
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(".");
        let tail = if why.is_empty() {
            String::new()
        } else {
            format!(" — {why}")
        };
        return Err(format!(
            "{}{tail}\n  {}",
            crate::build::tr_text(
                "pandoc {need} or newer is required (this is {got})",
                &[("need", json!(need)), ("got", json!(got))],
            ),
            crate::build::tr_text(
                "take a newer .deb from https://github.com/jgm/pandoc/releases",
                &[],
            ),
        ));
    }
    Ok(())
}

pub fn typst_writer_extensions() -> &'static HashSet<String> {
    TYPST_EXTS.get_or_init(|| {
        let Ok(output) = Command::new("pandoc")
            .arg("--list-extensions=typst")
            .stdin(Stdio::null())
            .output()
        else {
            return HashSet::new();
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        stdout
            .split_whitespace()
            .filter_map(|tok| tok.strip_prefix('+').or_else(|| tok.strip_prefix('-')))
            .map(str::to_string)
            .collect()
    })
}

pub fn input_format(east_asian: bool, extras: &[&str]) -> String {
    let mut exts: Vec<&str> = vec!["raw_attribute"];
    for &e in extras {
        if !exts.contains(&e) {
            exts.push(e);
        }
    }
    if east_asian && !exts.contains(&"east_asian_line_breaks") {
        exts.push("east_asian_line_breaks");
    }
    format!("markdown+{}", exts.join("+"))
}

/// Citation cache tuple `(cache_json_path, citecache.lua, citeproc.lua, salt_hex)`.
pub struct CiteCache {
    pub path: PathBuf,
    pub around: PathBuf,
    pub plain: PathBuf,
    pub salt: String,
}

#[allow(clippy::too_many_arguments)]
pub fn citeproc_args(
    bib: &Path,
    csl: Option<&Path>,
    locale: Option<&str>,
    ref_title: Option<&str>,
    link_citations: bool,
    suppress_bibliography: bool,
    lua_filter: Option<&Path>,
    cache: Option<&CiteCache>,
    plain: Option<&Path>,
) -> Result<Vec<String>, String> {
    // When pandoc is absent (or older than Typst support), build citation args as for pandoc 3.11
    // (the version `citestep::run` reproduces).
    let ver: &[u32] = match pandoc_version() {
        Ok(v) if v >= &[3, 1][..] => v,
        _ => RUST_CITESTEP_VERSION,
    };
    let has_lua_citeproc = ver >= &[2, 19, 1][..];
    let lua_filter = lua_filter.or(plain);
    let mut args = Vec::new();
    if let Some(c) = cache
        && has_lua_citeproc
    {
        let inner = lua_filter.unwrap_or(&c.plain);
        args.extend([
            "--lua-filter".to_string(),
            c.around.to_string_lossy().into_owned(),
            "--lua-filter".to_string(),
            inner.to_string_lossy().into_owned(),
            "--lua-filter".to_string(),
            c.around.to_string_lossy().into_owned(),
            "--bibliography".to_string(),
            bib.to_string_lossy().into_owned(),
            "-M".to_string(),
            format!("octavo-cite-cache={}", c.path.display()),
            "-M".to_string(),
            format!("octavo-cite-salt={}", c.salt),
        ]);
    } else if let Some(lf) = lua_filter
        && has_lua_citeproc
    {
        args.extend([
            "--lua-filter".to_string(),
            lf.to_string_lossy().into_owned(),
            "--bibliography".to_string(),
            bib.to_string_lossy().into_owned(),
        ]);
    } else {
        args.extend([
            "--citeproc".to_string(),
            "--bibliography".to_string(),
            bib.to_string_lossy().into_owned(),
        ]);
    }
    if let Some(csl_path) = csl {
        args.push("--csl".to_string());
        args.push(csl_path.to_string_lossy().into_owned());
    }
    if let Some(loc) = locale.filter(|s| !s.is_empty()) {
        args.push("-M".to_string());
        args.push(format!("lang={loc}"));
    }
    if let Some(title) = ref_title.filter(|s| !s.is_empty())
        && !suppress_bibliography
    {
        args.push("-M".to_string());
        args.push(format!("reference-section-title={title}"));
    }
    if link_citations {
        args.push("-M".to_string());
        args.push("link-citations=true".to_string());
    }
    if suppress_bibliography {
        args.push("-M".to_string());
        args.push("suppress-bibliography=true".to_string());
    }
    Ok(args)
}

/// `[WARNING] Invalid 'lang' value ''` comes with every Japanese LaTeX document: the template's
/// `lang` is emptied on purpose (`pandoc_out::no_babel_for_japanese`).
static EXPECTED_WARNINGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[WARNING\] Invalid 'lang' value ''\.\n\s*Use an IETF language tag[^\n]*\n?").unwrap()
});

fn show_warnings(stderr: &str) {
    let rest = EXPECTED_WARNINGS.replace_all(stderr, "");
    for line in rest.trim().split('\n').filter(|_| !rest.trim().is_empty()) {
        eprintln!("  pandoc: {line}");
    }
}

/// `pandocrun.run`: the text pandoc writes, its warnings shown unless `quiet`.
pub(crate) fn pandoc_text(md: &str, args: &[String], cwd: &Path, quiet: bool) -> Result<String, String> {
    let (out, warnings) = pandoc_output(md, args, cwd)?;
    if !quiet {
        show_warnings(&warnings);
    }
    Ok(out)
}

/// `pandocrun.run_to_file`: pandoc writes the file itself (Word).
pub(crate) fn pandoc_file(md: &str, args: &[String], out: &Path, cwd: &Path) -> Result<(), String> {
    let mut args = args.to_vec();
    args.extend(["-o".to_string(), out.to_string_lossy().into_owned()]);
    pandoc_text(md, &args, cwd, false).map(|_| ())
}

pub fn run_pandoc(md: &str, args: &[String], cwd: &Path) -> Result<String, String> {
    pandoc_output(md, args, cwd).map(|(out, _)| out)
}

/// Standard output and standard error of a pandoc that succeeded.
fn pandoc_output(md: &str, args: &[String], cwd: &Path) -> Result<(String, String), String> {
    let mut child = Command::new("pandoc")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                pandoc_not_found()
            } else {
                format!(
                    "{}\n  pandoc {}\n{e}",
                    crate::build::tr_text("pandoc failed:", &[]),
                    args.join(" ")
                )
            }
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(md.as_bytes());
    }
    let output = child.wait_with_output().map_err(|e| {
        format!(
            "{}\n  pandoc {}\n{e}",
            crate::build::tr_text("pandoc failed:", &[]),
            args.join(" ")
        )
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "{}\n  pandoc {}\n{stderr}",
            crate::build::tr_text("pandoc failed:", &[]),
            args.join(" ")
        ));
    }
    let stdout = String::from_utf8(output.stdout).map_err(|e| {
        format!(
            "{}\n  pandoc {}\n{e}",
            crate::build::tr_text("pandoc failed:", &[]),
            args.join(" ")
        )
    })?;
    let fold = |s: String| if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n") } else { s };
    Ok((fold(stdout), fold(String::from_utf8_lossy(&output.stderr).into_owned())))
}

// ---------------------------------------------------------------- mdconvert (octavo/mdconvert.py)

fn parse_args(args: &[String]) -> Option<(Options, String, bool)> {
    let mut opts = Options::default();
    let mut writer: Option<String> = None;
    let mut cites = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let nxt = args.get(i + 1).map(String::as_str);
        match a {
            "-f" => {
                let nxt = nxt?;
                let mut parts = nxt.split('+');
                let base = parts.next()?;
                if base != "markdown" {
                    return None;
                }
                let mut has_raw = false;
                for ext in parts {
                    match ext {
                        "raw_attribute" => has_raw = true,
                        "east_asian_line_breaks" => opts.east_asian = true,
                        _ => return None,
                    }
                }
                if !has_raw {
                    return None;
                }
                i += 2;
            }
            "-t" | "--to" => {
                let nxt = nxt?;
                if nxt != "typst" && nxt != "typst-citations" {
                    return None;
                }
                writer = Some(nxt.to_string());
                i += 2;
            }
            "--wrap=preserve" | "--top-level-division=section" => {
                i += 1;
            }
            s if s.starts_with("--shift-heading-level-by=") => {
                let val = s.strip_prefix("--shift-heading-level-by=")?;
                opts.shift_headings = val.parse().ok()?;
                i += 1;
            }
            "--resource-path" => {
                nxt?;
                i += 2;
            }
            "--bibliography" | "--csl" | "-M" => {
                nxt?;
                if a != "-M" {
                    cites = true;
                }
                i += 2;
            }
            "--lua-filter" => {
                let nxt = nxt?;
                let fname = Path::new(nxt).file_name().and_then(|n| n.to_str())?;
                if !CITE_FILTERS.contains(&fname) {
                    return None;
                }
                cites = true;
                i += 2;
            }
            "--citeproc" => {
                cites = true;
                i += 1;
            }
            _ => return None,
        }
    }
    Some((opts, writer?, cites))
}

fn arg_values<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    for i in 0..args.len().saturating_sub(1) {
        if args[i] == name {
            out.push(args[i + 1].as_str());
        }
    }
    out
}

fn is_note_style(args: &[String], cwd: &Path) -> bool {
    for c in arg_values(args, "--csl") {
        let Ok(bytes) = fs::read(cwd.join(c)) else {
            return true;
        };
        let text = String::from_utf8_lossy(&bytes);
        let head: String = text.chars().take(4000).collect();
        if NOTE_STYLE_RE.is_match(&head) {
            return true;
        }
    }
    false
}

fn digest_parts(parts: &[&[u8]]) -> String {
    let mut h = Sha1::new();
    for p in parts {
        h.update(p);
        h.update(b"\0");
    }
    h.hexdigest()
}

fn formatted(
    md: &str,
    marked: &markdown::Marked,
    args: &[String],
    cwd: &Path,
    store: Option<&Path>,
    mut cache: Option<&mut crate::build::cache::PreviewCache>,
) -> Result<Option<Vec<String>>, String> {
    let mut doc = match mdlib::front_matter_end(md) {
        Some(end) => format!("{}\n", &md[..end]),
        None => "\n".to_string(),
    };
    for block in &marked.meta {
        doc.push_str(block);
        doc.push_str("\n\n");
    }
    for c in &marked.cites {
        doc.push_str(LEAD);
        doc.push_str(c);
        doc.push_str(SEP_MD);
    }
    if marked.refs {
        doc.push_str("::: {#refs}\n:::\n");
    }

    // Read each unique referenced file once, preserving exact argument order for SHA-1.
    let mut unique_files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut order_indices: Vec<usize> = Vec::new();
    for name in ["--bibliography", "--csl", "--lua-filter"] {
        for p in arg_values(args, name) {
            let full = cwd.join(p);
            if let Some(pos) = unique_files.iter().position(|(ep, _)| *ep == full) {
                order_indices.push(pos);
            } else {
                let bytes = fs::read(&full).unwrap_or_default();
                let pos = unique_files.len();
                unique_files.push((full, bytes));
                order_indices.push(pos);
            }
        }
    }

    // In-memory cache hit check: exact bytes of all inputs + on-disk store file bytes.
    let store_bytes = store.and_then(|p| fs::read(p).ok());
    if let (Some(store_path), Some(sbytes), Some(c)) =
        (store, store_bytes.as_deref(), cache.as_deref())
        && let Some(kept) = c.cite_pieces.get(store_path)
        && kept.doc == doc
        && kept.args == args
        && kept.files == unique_files
        && kept.store_bytes == sbytes
    {
        return Ok(Some(kept.pieces.clone()));
    }

    let fmt_str = FORMAT.to_string();
    let ver_str = pandoc_version_str().unwrap_or_else(|_| RUST_CITESTEP_KEY.to_string());
    let args_json = py_json_str_list(args, true);
    let mut parts: Vec<&[u8]> = vec![
        fmt_str.as_bytes(),
        ver_str.as_bytes(),
        doc.as_bytes(),
        args_json.as_bytes(),
    ];
    for &idx in &order_indices {
        parts.push(unique_files[idx].1.as_slice());
    }
    let key = digest_parts(&parts);

    if let (Some(store_path), Some(sbytes)) = (store, store_bytes)
        && let Ok(text) = std::str::from_utf8(&sbytes)
        && let Ok(kept) = serde_json::from_str::<Value>(text)
        && kept.get("key").and_then(Value::as_str) == Some(key.as_str())
        && let Some(arr) = kept.get("pieces").and_then(Value::as_array)
        && arr.iter().all(Value::is_string)
    {
        let pieces: Vec<String> = arr
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        if let Some(c) = cache.as_deref_mut() {
            c.cite_pieces.insert(
                store_path.to_path_buf(),
                crate::build::cache::CachedCitePieces {
                    doc,
                    args: args.to_vec(),
                    files: unique_files,
                    store_bytes: sbytes,
                    pieces: pieces.clone(),
                },
            );
        }
        return Ok(Some(pieces));
    }

    let out = match crate::citestep::run(&doc, args, cwd) {
        Ok(s) => s,
        Err(_) => {
            let why = crate::build::tr_text(
                "needed to write {what}",
                &[("what", json!(crate::build::tr_text("Typst", &[])))],
            );
            pandoc_require(&[3, 1], &why)?;
            run_pandoc(&doc, args, cwd)?
        }
    };
    let pieces: Vec<&str> = SEP_OUT.split(&out).collect();
    if pieces.len() != marked.cites.len() + 1 {
        return Ok(None);
    }
    let mut got = Vec::with_capacity(pieces.len());
    for &p in &pieces[..pieces.len() - 1] {
        let p = p.trim_matches('\n');
        if !p.starts_with(LEAD) || p.contains("\n\n") {
            return Ok(None);
        }
        got.push(p[LEAD.len()..].to_string());
    }
    got.push(pieces[pieces.len() - 1].trim_matches('\n').to_string());

    if let Some(store_path) = store {
        let json_text = format!(
            "{{\"key\": {}, \"pieces\": {}}}",
            py_json_str(&key, false),
            py_json_str_list(&got, false)
        );
        let _ = fs::write(store_path, &json_text);
        if let Some(c) = cache {
            c.cite_pieces.insert(
                store_path.to_path_buf(),
                crate::build::cache::CachedCitePieces {
                    doc,
                    args: args.to_vec(),
                    files: unique_files,
                    store_bytes: json_text.into_bytes(),
                    pieces: got.clone(),
                },
            );
        }
    }
    Ok(Some(got))
}

fn put(text: &str, pieces: &[String]) -> String {
    let rest = pieces.last().map(String::as_str).unwrap_or("");
    let owned;
    let src = if rest.is_empty() {
        owned = END_MARK_RE.replace(text, "\n").into_owned();
        owned.as_str()
    } else {
        text
    };
    MARK_RE
        .replace_all(src, |c: &regex::Captures<'_>| {
            let k = &c[1];
            if k == "refs" || k == "end" {
                rest.to_string()
            } else {
                let idx: usize = k.parse().unwrap_or(0);
                pieces.get(idx).cloned().unwrap_or_default()
            }
        })
        .into_owned()
}

/// Output of `run_with_pieces`: converted Typst text plus the formatted citation pieces (if any).
pub struct Converted {
    pub typst: String,
    pub pieces: Option<Vec<String>>,
}

impl Converted {
    /// The whole document, converted by pandoc.
    pub(crate) fn whole(typst: String) -> Self {
        Self { typst, pieces: None }
    }
}

/// Port of `octavo/mdconvert.py::run`.
/// Returns `Ok(Some(typst))`, `Ok(None)` if this path refuses, or `Err(msg)` if pandoc fails.
pub fn run(
    md: &str,
    args: &[String],
    cwd: &Path,
    store: Option<&Path>,
) -> Result<Option<String>, String> {
    Ok(run_with_pieces(md, args, cwd, store)?.map(|c| c.typst))
}

/// Same as `run`, also returning the formatted citation `pieces` (when citation formatting ran)
/// so an internal line-map pass can reuse them without touching disk or invoking citeproc again.
pub fn run_with_pieces(
    md: &str,
    args: &[String],
    cwd: &Path,
    store: Option<&Path>,
) -> Result<Option<Converted>, String> {
    run_with_pieces_cached(md, args, cwd, store, None)
}

pub(crate) fn run_with_pieces_cached(
    md: &str,
    args: &[String],
    cwd: &Path,
    store: Option<&Path>,
    cache: Option<&mut crate::build::cache::PreviewCache>,
) -> Result<Option<Converted>, String> {
    let timing = std::env::var_os("OCTAVO_PREVIEW_TIMES").is_some();
    let t0 = timing.then(std::time::Instant::now);
    let Some((opts, writer, cites)) = parse_args(args) else {
        return Ok(None);
    };
    let Ok(marked) = markdown::to_typst_marked(md, opts) else {
        return Ok(None);
    };
    let t1 = timing.then(std::time::Instant::now);
    if !cites {
        if marked.cites.is_empty() && !marked.refs {
            let typst = put(&marked.typst, &[String::new()]);
            if let (Some(t0), Some(t1)) = (t0, t1) {
                eprintln!(
                    "octavo mdconvert times: md2typst {:.2} ms, cites 0.00 ms, put {:.2} ms",
                    (t1 - t0).as_secs_f64() * 1000.0,
                    t1.elapsed().as_secs_f64() * 1000.0,
                );
            }
            return Ok(Some(Converted {
                typst,
                pieces: None,
            }));
        }
        if writer != "typst-citations" {
            return Ok(None);
        }
        return Ok(markdown::to_typst(md, opts)
            .ok()
            .map(|typst| Converted { typst, pieces: None }));
    }
    if writer != "typst-citations" || is_note_style(args, cwd) {
        return Ok(None);
    }
    let nocite = NOCITE_LINE_RE.is_match(md)
        || arg_values(args, "-M")
            .iter()
            .any(|v| v.starts_with("nocite="));
    if marked.cites.is_empty() && !marked.refs && !nocite {
        let typst = put(&marked.typst, &[String::new()]);
        if let (Some(t0), Some(t1)) = (t0, t1) {
            eprintln!(
                "octavo mdconvert times: md2typst {:.2} ms, cites 0.00 ms, put {:.2} ms",
                (t1 - t0).as_secs_f64() * 1000.0,
                t1.elapsed().as_secs_f64() * 1000.0,
            );
        }
        return Ok(Some(Converted {
            typst,
            pieces: None,
        }));
    }
    let Some(pieces) = formatted(md, &marked, args, cwd, store, cache)? else {
        return Ok(None);
    };
    let t2 = timing.then(std::time::Instant::now);
    let typst = put(&marked.typst, &pieces);
    if let (Some(t0), Some(t1), Some(t2)) = (t0, t1, t2) {
        eprintln!(
            "octavo mdconvert times: md2typst {:.2} ms, cites {:.2} ms, put {:.2} ms",
            (t1 - t0).as_secs_f64() * 1000.0,
            (t2 - t1).as_secs_f64() * 1000.0,
            t2.elapsed().as_secs_f64() * 1000.0,
        );
    }
    Ok(Some(Converted {
        typst,
        pieces: Some(pieces),
    }))
}

/// Convert `md` to Typst reusing pre-formatted citation `pieces` from the unmarked pass.
/// Returns `None` if parsing refuses or the citation/refs shape does not match `pieces`.
pub fn run_with_cached_pieces(
    md: &str,
    args: &[String],
    pieces: Option<&[String]>,
) -> Option<String> {
    let (opts, writer, cites) = parse_args(args)?;
    let marked = markdown::to_typst_marked(md, opts).ok()?;
    if !cites {
        if marked.cites.is_empty() && !marked.refs {
            return Some(put(&marked.typst, &[String::new()]));
        }
        if writer != "typst-citations" {
            return None;
        }
        return markdown::to_typst(md, opts).ok();
    }
    match pieces {
        Some(p) => {
            if p.len() != marked.cites.len() + 1 {
                return None;
            }
            Some(put(&marked.typst, p))
        }
        None => {
            if !marked.cites.is_empty() || marked.refs {
                return None;
            }
            Some(put(&marked.typst, &[String::new()]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_standard_vectors() {
        let mut h = Sha1::new();
        assert_eq!(h.hexdigest(), "da39a3ee5e6b4b0d3255bfef95601890afd80709");

        h = Sha1::new();
        h.update(b"abc");
        assert_eq!(h.hexdigest(), "a9993e364706816aba3e25717850c26c9cd0d89d");

        h = Sha1::new();
        h.update(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq");
        assert_eq!(h.hexdigest(), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
    }

    #[test]
    fn py_json_matches_python() {
        assert_eq!(
            py_json_str_list(&["-f".into(), "日本語".into()], true),
            r#"["-f", "\u65e5\u672c\u8a9e"]"#
        );
        assert_eq!(
            py_json_str_list(&["-f".into(), "日本語".into()], false),
            r#"["-f", "日本語"]"#
        );
    }

    #[test]
    fn mdconvert_formats_citations_via_citestep() {
        let dir = std::env::temp_dir().join(format!("octavo-mdconv-cite-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let bib = dir.join("refs.bib");
        fs::write(
            &bib,
            "@article{smith2020,\n  author = {Smith, Jane},\n  title = {A Study},\n  journaltitle = {Examples},\n  date = {2020},\n}\n",
        )
        .unwrap();
        let csl = dir.join("style.csl");
        fs::write(
            &csl,
            r#"<?xml version="1.0" encoding="utf-8"?>
<style xmlns="http://purl.org/net/xbiblio/csl" class="in-text" version="1.0">
  <info><title>t</title><id>t</id><updated>2020-01-01T00:00:00+00:00</updated></info>
  <citation>
    <layout prefix="(" suffix=")" delimiter="; ">
      <group delimiter=", "><names variable="author"><name form="short"/></names><date variable="issued"><date-part name="year"/></date></group>
    </layout>
  </citation>
  <bibliography>
    <layout><names variable="author"/><text value=". "/><text variable="title"/></layout>
  </bibliography>
</style>
"#,
        )
        .unwrap();
        let store = dir.join(".body.octavo-md2typst.json");
        let args = vec![
            "-f".into(),
            "markdown+raw_attribute".into(),
            "-t".into(),
            "typst-citations".into(),
            "--wrap=preserve".into(),
            "--citeproc".into(),
            "--bibliography".into(),
            bib.to_string_lossy().into_owned(),
            "--csl".into(),
            csl.to_string_lossy().into_owned(),
            "-M".into(),
            "link-citations=true".into(),
        ];
        let md = "See [@smith2020].\n\n::: {#refs}\n:::\n";
        let got = run(md, &args, &dir, Some(&store))
            .expect("mdconvert should succeed")
            .expect("mdconvert should not refuse");
        assert!(got.contains("Smith, 2020"), "{got}");
        assert!(got.contains("Jane Smith. A study"), "{got}");
        assert!(store.is_file());
        let _ = fs::remove_dir_all(&dir);
    }
}
