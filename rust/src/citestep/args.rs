//! Argument parsing for the build's citation run.
//!
//! Accepts only the flags Octavo's build passes (and refuses anything unknown or
//! any Lua filter other than `citecache.lua`, `citeproc.lua`, `japanese.lua`).

use std::path::{Path, PathBuf};

use super::Refused;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterMode {
    Plain,
    CiteprocLua,
    Japanese,
}

#[derive(Debug, Clone)]
pub struct ParsedArgs {
    pub east_asian: bool,
    pub shift_headings: i32,
    pub bibliographies: Vec<PathBuf>,
    pub csl: Option<PathBuf>,
    pub mode: FilterMode,
    /// `-M` metadata pairs `(key, value)` in order of appearance.
    pub meta: Vec<(String, String)>,
}

fn refuse<T>(why: &str) -> Result<T, Refused> {
    Err(Refused::new(why))
}

pub fn parse(args: &[String], cwd: &Path) -> Result<ParsedArgs, Refused> {
    let mut east_asian = false;
    let mut shift_headings = 0i32;
    let mut bibliographies = Vec::new();
    let mut csl = None;
    let mut mode: Option<FilterMode> = None;
    let mut meta = Vec::new();
    let mut has_writer = false;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let next = || -> Result<&str, Refused> {
            args.get(i + 1)
                .map(String::as_str)
                .ok_or_else(|| Refused(format!("args: missing value for {a}")))
        };
        match a {
            "-f" | "--from" => {
                let v = next()?;
                parse_input_format(v, &mut east_asian)?;
                i += 2;
            }
            s if s.starts_with("--from=") => {
                parse_input_format(&s["--from=".len()..], &mut east_asian)?;
                i += 1;
            }
            "-t" | "--to" => {
                let v = next()?;
                if v != "typst-citations" {
                    return Err(Refused(format!("args: unsupported output format {v}")));
                }
                has_writer = true;
                i += 2;
            }
            s if s.starts_with("--to=") => {
                let v = &s["--to=".len()..];
                if v != "typst-citations" {
                    return Err(Refused(format!("args: unsupported output format {v}")));
                }
                has_writer = true;
                i += 1;
            }
            "--wrap=preserve" | "--top-level-division=section" => {
                i += 1;
            }
            s if s.starts_with("--shift-heading-level-by=") => {
                let v = &s["--shift-heading-level-by=".len()..];
                shift_headings = v
                    .parse::<i32>()
                    .map_err(|_| Refused(format!("args: bad --shift-heading-level-by={v}")))?;
                i += 1;
            }
            "--resource-path" => {
                let _ = next()?;
                i += 2;
            }
            s if s.starts_with("--resource-path=") => {
                i += 1;
            }
            "--bibliography" => {
                let v = next()?;
                bibliographies.push(resolve(cwd, v));
                i += 2;
            }
            s if s.starts_with("--bibliography=") => {
                bibliographies.push(resolve(cwd, &s["--bibliography=".len()..]));
                i += 1;
            }
            "--csl" => {
                let v = next()?;
                csl = Some(resolve(cwd, v));
                i += 2;
            }
            s if s.starts_with("--csl=") => {
                csl = Some(resolve(cwd, &s["--csl=".len()..]));
                i += 1;
            }
            "--citeproc" => {
                if mode.is_some() {
                    return refuse("args: multiple citeproc filters");
                }
                mode = Some(FilterMode::Plain);
                i += 1;
            }
            "--lua-filter" => {
                let v = next()?;
                apply_lua_filter(v, &mut mode)?;
                i += 2;
            }
            s if s.starts_with("--lua-filter=") => {
                apply_lua_filter(&s["--lua-filter=".len()..], &mut mode)?;
                i += 1;
            }
            "-M" | "--metadata" => {
                let v = next()?;
                meta.push(parse_meta_pair(v));
                i += 2;
            }
            s if s.starts_with("--metadata=") => {
                meta.push(parse_meta_pair(&s["--metadata=".len()..]));
                i += 1;
            }
            _ => {
                return Err(Refused(format!("args: unsupported flag {a}")));
            }
        }
    }

    if !has_writer {
        return refuse("args: missing -t typst-citations");
    }
    let Some(mode) = mode else {
        return refuse("args: no citeproc filter specified");
    };

    Ok(ParsedArgs {
        east_asian,
        shift_headings,
        bibliographies,
        csl,
        mode,
        meta,
    })
}

fn resolve(cwd: &Path, p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

fn parse_input_format(fmt: &str, east_asian: &mut bool) -> Result<(), Refused> {
    if fmt.contains('-') {
        return Err(Refused(format!("args: unsupported input format {fmt}")));
    }
    let mut parts = fmt.split('+');
    let base = parts.next().unwrap_or("");
    if base != "markdown" {
        return Err(Refused(format!("args: unsupported input format {fmt}")));
    }
    let mut has_raw = false;
    for ext in parts {
        match ext {
            "raw_attribute" => has_raw = true,
            "east_asian_line_breaks" => *east_asian = true,
            _ => return Err(Refused(format!("args: unsupported markdown extension {ext}"))),
        }
    }
    if !has_raw {
        return Err(Refused(format!("args: unsupported input format {fmt}")));
    }
    Ok(())
}

fn apply_lua_filter(path: &str, mode: &mut Option<FilterMode>) -> Result<(), Refused> {
    let fname = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Refused(format!("args: invalid lua filter path {path}")))?;
    match fname {
        "citecache.lua" => Ok(()),
        "citeproc.lua" => {
            if mode.is_some() {
                return refuse("args: multiple citeproc filters");
            }
            *mode = Some(FilterMode::CiteprocLua);
            Ok(())
        }
        "japanese.lua" => {
            if mode.is_some() {
                return refuse("args: multiple citeproc filters");
            }
            *mode = Some(FilterMode::Japanese);
            Ok(())
        }
        _ => Err(Refused(format!("args: unsupported lua filter {fname}"))),
    }
}

fn parse_meta_pair(s: &str) -> (String, String) {
    match s.split_once(['=', ':']) {
        Some((k, v)) => (k.to_string(), v.to_string()),
        None => (s.to_string(), "true".to_string()),
    }
}
