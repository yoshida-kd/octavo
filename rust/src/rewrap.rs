//! `octavo fmt`: the manuscripts put one sentence to a line (`octavo/rewrap.py`, `cli.py::cmd_fmt`).

use std::collections::HashSet;
use std::process::ExitCode;
use std::sync::LazyLock;

use regex::Regex;

use crate::cli_json::{read_text_universal, tr};
use crate::cmdkit::{Args, Said, Takes, git, path_text, refuse, say, text_of};
use crate::lint::{LineKind, body_offset, frozen_lines, hard_break, joinable, line_kind};
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_strip};
use crate::pydiff;

const OPEN: &str = "「『（(［[【〔";
const CLOSE: &str = "」』）)］]】〕";
/// Quotations, footnotes and attributes behind a full stop belong to its sentence.
static AFTER_STOP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:\s*(?:\[[^\]]*\]|\^\[[^\]]*\]|\{[^}]*\}))+").unwrap());
static LETTER_OR_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}]").unwrap());

fn is_wide(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}')
}

fn rstrip(s: &str) -> &str {
    s.trim_end_matches(is_py_ws)
}

/// A Japanese line cut after each 。, but not inside brackets or code.
fn split_sentences(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut from = 0;
    let mut depth = 0usize;
    let mut code = false;
    let mut i = 0;
    while let Some(c) = line[i..].chars().next() {
        i += c.len_utf8();
        if c == '`' {
            code = !code;
        } else if !code {
            if OPEN.contains(c) {
                depth += 1;
            } else if CLOSE.contains(c) {
                depth = depth.saturating_sub(1);
            } else if c == '。' && depth == 0 {
                i = line.len() - line[i..].trim_start_matches(|c| CLOSE.contains(c) || c == '*' || c == '_').len();
                i += AFTER_STOP.find(&line[i..]).map_or(0, |m| m.end());
                let next = line[i..].trim_start_matches(is_py_ws);
                if next.starts_with(is_wide) || LETTER_OR_NUMBER.is_match(next) {
                    parts.push(rstrip(&line[from..i]).to_string());
                    i = line.len() - line[i..].trim_start_matches(' ').len();
                    from = i;
                }
            }
        }
    }
    if !py_strip(&line[from..]).is_empty() {
        parts.push(rstrip(&line[from..]).to_string());
    }
    if parts.is_empty() { vec![line.to_string()] } else { parts }
}

pub(crate) fn rewrap(text: &str, split: bool) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let start = body_offset(text, &md::split_front_matter(text).1);
    let frozen: HashSet<usize> = frozen_lines(&lines);
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if i < start || frozen.contains(&i) {
            out.push(lines[i].to_string());
            i += 1;
            continue;
        }
        let kind = line_kind(lines[i]);
        let mut cur = lines[i].to_string();
        while matches!(kind, LineKind::Text | LineKind::Item) && joinable(&lines, i, &frozen) && !hard_break(&cur) {
            let next = py_strip(lines[i + 1]);
            let head = rstrip(&cur);
            let wide = head.ends_with(is_wide) || next.starts_with(is_wide);
            cur = format!("{head}{}{next}", if wide { "" } else { " " });
            i += 1;
        }
        if split && kind == LineKind::Text && !hard_break(&cur) {
            out.extend(split_sentences(&cur));
        } else {
            out.push(cur);
        }
        i += 1;
    }
    out.join("\n")
}

/// `octavo fmt [names] [--apply] [--no-split] [--allow-dirty]`.
pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let options =
        [("--apply", Takes::Nothing), ("--no-split", Takes::Nothing), ("--allow-dirty", Takes::Nothing)];
    let args = Args::parse(&args[1..], &options).ok_or("arguments this octavo does not read")?;
    let lang = crate::i18n::language();
    let cfg = args.config()?;
    let sources = cfg.sources();
    let mut unknown: Vec<&str> =
        args.rest.iter().map(String::as_str).filter(|n| !sources.iter().any(|(s, _, _)| s == n)).collect();
    unknown.sort_unstable();
    unknown.dedup();
    if !unknown.is_empty() {
        return Ok(refuse(say("no document {names}", lang, [("names", unknown.join(", ").into())]), 2));
    }
    let mut todo = Vec::new();
    for (name, src, _) in sources {
        if !args.rest.is_empty() && !args.rest.contains(&name) {
            continue;
        }
        let old = read_text_universal(&src)?;
        let new = rewrap(&old, !args.has("--no-split"));
        if new != old {
            todo.push((src, old, new));
        }
    }
    let mut said = Said::default();
    if todo.is_empty() {
        said.line(tr("every manuscript is already one sentence to a line", lang));
        return Ok(said.done(0));
    }
    for (src, old, new) in &todo {
        let rel = cfg.rel(src);
        let (a, b): (Vec<&str>, Vec<&str>) = (old.split('\n').collect(), new.split('\n').collect());
        said.line(pydiff::unified_diff(&a, &b, &rel, &format!("{rel} (fmt)")).join("\n"));
    }
    let n = todo.len();
    if !args.has("--apply") {
        said.line(format!(
            "\n{}",
            say("nothing was changed (add --apply to rewrite {n} {n|file|files})", lang, [("n", n.into())])
        ));
        return Ok(said.done(0));
    }
    let in_git = git(&cfg.root, &["rev-parse", "--is-inside-work-tree"])?.status.success();
    if in_git && !args.has("--allow-dirty") {
        let paths: Vec<String> = todo.iter().map(|(p, _, _)| path_text(p)).collect();
        let mut call = vec!["status", "--porcelain", "--"];
        call.extend(paths.iter().map(String::as_str));
        let changed = text_of(&git(&cfg.root, &call)?.stdout);
        let changed = py_strip(&changed);
        if !changed.is_empty() {
            said.line(format!(
                "{}\n{changed}\n\n{}",
                tr(
                    "there are uncommitted changes in the manuscripts — commit them first, so the rewrite is a change of its own",
                    lang
                ),
                tr("(or add --allow-dirty to rewrite them as they are)", lang)
            ));
            return Ok(said.done(1));
        }
    }
    for (src, _, new) in &todo {
        // the line endings stay the file's own
        let written = std::fs::read(src).and_then(|bytes| {
            let crlf = bytes.windows(2).any(|w| w == b"\r\n");
            std::fs::write(src, if crlf { new.replace('\n', "\r\n") } else { new.clone() })
        });
        if let Err(e) = written {
            said.warn(format!("{}: {e}", cfg.rel(src)));
            return Ok(said.done(1));
        }
    }
    said.line(say(
        "rewrote {n} {n|file|files} — git diff shows the change, git checkout undoes it",
        lang,
        [("n", n.into())],
    ));
    Ok(said.done(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_a_sentence() {
        assert_eq!(rewrap("ab\ncd ef.\nnew one", true), "ab cd ef.\nnew one");
        assert_eq!(
            rewrap("一つ。二つ（中。中）。 [@key] 三つ\n続き。", true),
            "一つ。\n二つ（中。中）。 [@key]\n三つ続き。"
        );
        assert_eq!(rewrap("一つ。二つ。", false), "一つ。二つ。");
        assert_eq!(rewrap("- 項目が\n  続く\n\n`。。`のあと。x", true), "- 項目が続く\n\n`。。`のあと。\nx");
    }
}
