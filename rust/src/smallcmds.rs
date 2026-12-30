//! Four small commands: `octavo targets`, `octavo docs`, `octavo template` and `octavo csl`. Ported from
//! `octavo/cli.py` (`cmd_targets`, `cmd_docs`, `cmd_template`, `cmd_csl`), `octavo/docsref.py`,
//! `octavo/tmpl.py` and `octavo/csl.py`.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::analysis::which;
use crate::build::templates;
use crate::argparse;
use crate::cli_json::{self, py_json_dumps, read_text_universal, tr, tr_pairs};
use crate::config;
use crate::difflib::{splitlines, unified_diff};
use crate::i18n;
use crate::prepare::preprocess::py_strip;

const NO_MORE: &str = "arguments the command does not take";

// ---------------------------------------------------------------- targets

pub fn targets(args: &[String]) -> Result<ExitCode, String> {
    if args.len() > 1 {
        return Err(NO_MORE.into());
    }
    let lang = i18n::language();
    for name in config::output_names() {
        let b = config::backend_of(name).and_then(config::backend_attrs).ok_or("an output without a backend")?;
        println!("  {name:<8} {:<28} pandoc {}.{}+", tr(&b.label, lang), b.min_pandoc.0, b.min_pandoc.1);
    }
    println!("\n{}", tr("write them in the front matter (outputs: [pdf, slides]) or after --to", lang));
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------- docs

/// The reference of this version: it goes wherever the binary goes.
const REFERENCE: [&str; 2] =
    [include_str!("../../docs/reference.md"), include_str!("../../docs/reference.ja.md")];

/// (level, title, first line, the line after its end)
type Section<'a> = (usize, &'a str, usize, usize);

/// The sections by their headings, not those in code blocks (`docsref.sections`).
fn sections<'a>(lines: &[&'a str]) -> Vec<Section<'a>> {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(#{2,3}) (.+?)\s*\z").unwrap());
    let mut heads: Vec<(usize, &str, usize)> = Vec::new();
    let mut fence: Option<&str> = None;
    for (i, line) in lines.iter().enumerate() {
        let run = |c: char| line.len() - line.trim_start_matches(c).len();
        let ticks = run('`').max(run('~'));
        if ticks >= 3 {
            match fence {
                None => fence = Some(&line[..ticks]),
                Some(f) if line.strip_prefix(f).is_some_and(|rest| py_strip(rest).is_empty()) => fence = None,
                _ => {}
            }
        } else if fence.is_none()
            && let Some(m) = HEADING.captures(line)
        {
            heads.push((m[1].len(), m.get(2).map_or("", |t| t.as_str()), i));
        }
    }
    let end = |k: usize| heads[k + 1..].iter().find(|h| h.0 <= heads[k].0).map_or(lines.len(), |h| h.2);
    heads.iter().enumerate().map(|(k, &(level, title, start))| (level, title, start, end(k))).collect()
}

/// By number (`3`, `3.2`) or by words of the heading.
fn find_sections<'a>(secs: &[Section<'a>], query: &str) -> Vec<Section<'a>> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\d+(?:\.\d+)*\z").unwrap());
    static NUMBERED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(\d+(?:\.\d+)*)\.? ").unwrap());
    let q = py_strip(query).trim_end_matches('.');
    let low = q.to_lowercase();
    let by_number = NUMBER.is_match(q);
    let wanted = |title: &str| match by_number {
        true => NUMBERED.captures(title).is_some_and(|m| &m[1] == q),
        false => title.to_lowercase().contains(&low),
    };
    secs.iter().filter(|s| wanted(s.1)).copied().collect()
}

/// The smallest sections with the word in them.
fn search<'a>(lines: &[&str], secs: &[Section<'a>], word: &str) -> Vec<Section<'a>> {
    let low = word.to_lowercase();
    secs.iter()
        .map(|&(level, title, start, end)| {
            let inner = secs.iter().find(|s| s.0 > level && start < s.2 && s.2 < end);
            (level, title, start, inner.map_or(end, |s| s.2))
        })
        .filter(|s| lines[s.2..s.3].iter().any(|l| l.to_lowercase().contains(&low)))
        .collect()
}

pub fn docs(args: &[String]) -> Result<ExitCode, String> {
    let a = argparse::given(args)?.filled()?;
    let lang = i18n::language();
    let text = match a.value("--lang").unwrap_or(lang) {
        "ja" => REFERENCE[1],
        "en" => REFERENCE[0],
        _ => return Err("a language there is none of".into()),
    };
    // without the note for those who read it on GitHub (and with LF, whatever the checkout has)
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.contains("<!-- pages:skip -->"))
        .collect();
    let print = |s: &Section| println!("{}\n", py_strip(&lines[s.2..s.3].join("\n")));
    if a.has("--all") {
        println!("{}", lines.join("\n"));
        return Ok(ExitCode::SUCCESS);
    }
    let secs = sections(&lines);
    if let Some(word) = a.value("--search") {
        let hits = search(&lines, &secs, word);
        if hits.is_empty() {
            println!("{}", tr_pairs("nothing in the reference mentions {word}", lang, &[("word", word)]));
            return Ok(ExitCode::from(1));
        }
        hits.iter().for_each(print);
        return Ok(ExitCode::SUCCESS);
    }
    if a.positional.is_empty() {
        println!("{}\n", py_strip(lines[0].trim_start_matches(['#', ' '])));
        for (level, title, _, _) in &secs {
            println!("{}{title}", if *level == 3 { "  " } else { "" });
        }
        println!(
            "\n{}",
            tr(
                "octavo docs <number or words> shows a section (octavo docs 3.2, octavo docs posters); --search WORD finds a word; --all prints everything",
                lang
            )
        );
        return Ok(ExitCode::SUCCESS);
    }
    let name = a.positional.join(" ");
    let hits = find_sections(&secs, &name);
    if hits.is_empty() {
        eprintln!("{}", tr_pairs("no section called {name}: octavo docs lists them", lang, &[("name", &name)]));
        return Ok(ExitCode::from(1));
    }
    // a section inside one already shown is not shown again
    let mut shown: Vec<Section> = Vec::new();
    for s in hits {
        if !shown.iter().any(|o| (o.2..o.3).contains(&s.2)) {
            print(&s);
            shown.push(s);
        }
    }
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------- template

/// Word's look: not a bundled file, but made from pandoc's default.
const WORD_TEMPLATE: &str = "word/reference.docx";

fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Files under `dir` with their paths from it, in the order `sorted(dir.rglob('*'))` gives.
fn files_under(dir: &Path) -> Vec<(String, PathBuf)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&e.path(), out);
            } else if e.path().is_file() {
                out.push(e.path());
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, &mut files);
    files.sort();
    files
        .into_iter()
        .filter_map(|p| {
            let rel: Vec<String> =
                p.strip_prefix(dir).ok()?.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            Some((rel.join("/"), p))
        })
        .collect()
}

pub fn template(args: &[String]) -> Result<ExitCode, String> {
    let lang = i18n::language();
    let a = argparse::given(args)?.filled()?;
    let (action, typed) = match a.positional.as_slice() {
        [action] => (action.as_str(), None),
        [action, name] => (action.as_str(), Some(name.as_str()).filter(|n| !n.is_empty())),
        _ => return Err(NO_MORE.into()),
    };
    if !matches!(action, "list" | "copy" | "diff") {
        return Err(NO_MORE.into());
    }
    let cp = config::resolve(a.config()).map_err(|_| "config::resolve refused")?;
    let root = cp.is_file().then(|| cp.parent()).flatten();
    let say = |text: &str, slots: &[(&str, &str)]| eprintln!("{}", tr_pairs(text, lang, slots));
    let name = match typed.map(|n| templates::normalize_rel(n).ok_or(n)) {
        None => None,
        Some(Ok(name)) => Some(name),
        Some(Err(typed)) => {
            say("not a template name: {name}", &[("name", typed)]);
            return Ok(ExitCode::from(2));
        }
    };
    let bundled: Vec<&str> =
        templates::embedded_templates().iter().map(|(n, _)| *n).filter(|n| *n != "README.md").collect();
    let user = templates::user_templates_dir().ok_or("no home folder")?;
    if action == "list" {
        return list_templates(&bundled, root, &user, a.has("--json"), lang);
    }
    // the word template is copied out of pandoc
    let word = action == "copy" && matches!(name.as_deref(), Some("word" | WORD_TEMPLATE));
    let name = if word { Some(WORD_TEMPLATE.to_string()) } else { name };
    let Some(name) = name else {
        say("which template? (octavo template list shows them)", &[]);
        return Ok(ExitCode::from(2));
    };
    if !word && !bundled.contains(&name.as_str()) {
        say("no bundled template called {name} (octavo template list shows them)", &[("name", &name)]);
        return Ok(ExitCode::from(1));
    }
    if action == "copy" {
        let dest = match (a.has("--user"), root) {
            (true, _) => user.join(&name),
            (false, Some(root)) => root.join("templates").join(&name),
            (false, None) => {
                say("not inside a project (no octavo.toml here) — add --user to copy it for all your projects", &[]);
                return Ok(ExitCode::from(1));
            }
        };
        let path = shown(&dest);
        if dest.exists() && !a.has("--force") {
            say("{path} is already there (--force overwrites it)", &[("path", &path)]);
            return Ok(ExitCode::from(1));
        }
        let data = if word { word_template()? } else { templates::bundled_bytes(&name).ok_or("no such template")? };
        write_new(&dest, &data).map_err(|e| e.to_string())?;
        let text = if word {
            "wrote {path} — open it in Word and set up the styles (Heading 1, Body Text, Table Caption and so on); Word output uses it from now on"
        } else {
            "wrote {path} — edit it; it is used instead of the bundled one"
        };
        println!("{}", tr_pairs(text, lang, &[("path", &path)]));
        return Ok(ExitCode::SUCCESS);
    }
    // diff: what the bundled side has that the copy does not (after Octavo was updated)
    let own = root.map(|r| r.join("templates")).into_iter().chain([user]).map(|d| d.join(&name)).find(|p| p.is_file());
    let Some(path) = own else {
        println!("{}", tr_pairs("{name} is not overridden — the bundled one is in use", lang, &[("name", &name)]));
        return Ok(ExitCode::SUCCESS);
    };
    let source = String::from_utf8(templates::bundled_bytes(&name).ok_or("no such template")?)
        .map_err(|_| "a template that is not text")?
        .replace("\r\n", "\n");
    let mine = read_text_universal(&path)?;
    let (from, to) = (format!("bundled/{name}"), shown(&path));
    let diff = unified_diff(&splitlines(&source, true), &splitlines(&mine, true), &from, &to, "\n", 3);
    if diff.is_empty() {
        println!("{}", tr_pairs("{path} is the same as the bundled one", lang, &[("path", &to)]));
    }
    print!("{}", diff.concat());
    Ok(ExitCode::SUCCESS)
}

fn write_new(dest: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(dest, data)
}

fn word_template() -> Result<Vec<u8>, String> {
    let pandoc = which("pandoc").ok_or("pandoc is not found")?;
    let out = Command::new(pandoc).args(["--print-default-data-file", "reference.docx"]).output();
    match out {
        Ok(o) if o.status.success() => Ok(o.stdout),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).into_owned()),
        Err(e) => Err(e.to_string()),
    }
}

/// `octavo reference-docx [OUT]`: pandoc's own styles in a file to edit in Word.
pub fn reference_docx(args: &[String]) -> Result<ExitCode, String> {
    let a = argparse::given(args)?;
    let dest = PathBuf::from(a.positional.first().map_or("reference.docx", String::as_str));
    write_new(&dest, &word_template()?).map_err(|e| e.to_string())?;
    let said = tr_pairs(
        "Wrote {path}. Open it in Word, set up the styles (Heading 1, Body Text, Table Caption and so on), then write this in octavo.toml:",
        i18n::language(),
        &[("path", &shown(&dest))],
    );
    println!("{said}\n  docx_reference = \"{}\"", dest.file_name().unwrap_or_default().to_string_lossy());
    Ok(ExitCode::SUCCESS)
}

fn list_templates(
    bundled: &[&str],
    root: Option<&Path>,
    user: &Path,
    json: bool,
    lang: &str,
) -> Result<ExitCode, String> {
    let home = templates::bundled_dir().ok_or("the bundled templates are only inside this octavo")?;
    let mut layers: Vec<(&str, PathBuf)> = root.map(|r| ("project", r.join("templates"))).into_iter().collect();
    layers.push(("user", user.to_path_buf()));
    let mut rows: Vec<(String, &str, String)> = Vec::new();
    for rel in bundled {
        let own = layers.iter().map(|(layer, d)| (*layer, d.join(rel))).find(|(_, p)| p.is_file());
        let (layer, path) = own.unwrap_or_else(|| ("bundled", home.join(rel)));
        rows.push((rel.to_string(), layer, shown(&path)));
    }
    let known: HashSet<&str> = bundled.iter().copied().collect();
    for (layer, dir) in &layers {
        for (rel, path) in files_under(dir) {
            if rel != "README.md" && !known.contains(rel.as_str()) {
                rows.push((rel, layer, shown(&path)));
            }
        }
    }
    if !rows.iter().any(|r| r.0 == WORD_TEMPLATE) {
        rows.push((WORD_TEMPLATE.into(), "bundled", String::new())); // listed though not made yet
    }
    layers.push(("bundled", home));
    if json {
        let dirs: serde_json::Map<String, Value> =
            layers.iter().map(|(n, d)| (n.to_string(), json!(shown(d)))).collect();
        let rows: Vec<Value> = rows.iter().map(|(n, l, p)| json!({"name": n, "from": l, "path": p})).collect();
        println!("{}", py_json_dumps(&json!({"layers": dirs, "templates": rows})));
        return Ok(ExitCode::SUCCESS);
    }
    let width = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
    for (name, layer, _) in &rows {
        let label = match *layer {
            "project" => tr("this project", lang),
            "user" => tr("yours", lang),
            _ => "",
        };
        println!("{}", format!("  {name:<width$}  {label}").trim_end());
    }
    println!("\n{}", tr("Looked for in this order (the first one found is used):", lang));
    for (name, dir) in &layers {
        println!("  {name:<8} {}", shown(dir));
    }
    println!("{}", tr("Start your own with octavo template copy <name> [--user].", lang));
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------- csl

/// The style's name as it is written in it (`csl.title_of`).
fn title_of(path: &Path) -> String {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<title>(.*?)</title>").unwrap());
    let Ok(data) = fs::read(path) else { return String::new() };
    let head: String = String::from_utf8_lossy(&data).chars().take(4000).collect();
    TITLE.captures(&head).map(|m| m[1].split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

pub fn csl(args: &[String]) -> Result<ExitCode, String> {
    let lang = i18n::language();
    let a = argparse::given(args)?.filled()?;
    let cache = templates::csl_write_dir().ok_or("no home folder")?;
    match a.positional.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["list"] | ["list", _] => {
            let mut files: Vec<PathBuf> =
                fs::read_dir(&cache).into_iter().flatten().flatten().map(|e| e.path()).collect();
            files.retain(|p| p.to_string_lossy().ends_with(".csl"));
            files.sort();
            if files.is_empty() {
                println!("{}", tr("the cache is empty. Fetch one with e.g. octavo csl get apa", lang));
            }
            for p in &files {
                println!("  {:<44} {}", cli_json::py_stem(p), title_of(p));
            }
            println!("\n{}", tr_pairs("kept in: {path}", lang, &[("path", &shown(&cache))]));
            let mut names: Vec<&str> = templates::CSL_ALIASES.iter().map(|(n, _)| *n).collect();
            names.sort_unstable();
            println!("{} {}", tr("aliases:", lang), names.join(", "));
        }
        ["get"] => {
            eprintln!("{}", tr("name the style to fetch, e.g. octavo csl get apa", lang));
            return Ok(ExitCode::from(2));
        }
        ["get", name] if py_strip(name).is_empty() => {
            eprintln!("{}", tr("name the style to fetch, e.g. octavo csl get apa", lang));
            return Ok(ExitCode::from(2));
        }
        ["get", name] => {
            let id = templates::style_id(name);
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
                eprintln!("{id}: {}", tr("what came back is not a CSL (check the ID)", lang));
                return Ok(ExitCode::from(1));
            }
            let why = match templates::fetch_csl(&id, 0) {
                Ok(p) => {
                    println!("{}\n  {}", shown(&p), title_of(&p));
                    let slots = [("id", cli_json::py_stem(&p))];
                    println!(
                        "\n  {}",
                        tr_pairs("write  csl = \"{id}\"  in octavo.toml", lang, &[("id", &slots[0].1)])
                    );
                    return Ok(ExitCode::SUCCESS);
                }
                Err(failed) => failed.said(lang),
            };
            eprintln!("{why}");
            return Ok(ExitCode::from(1));
        }
        ["which"] | ["which", _] => {
            let cfg = cli_json::load_config(a.config(), None)?;
            let name = cfg.values.get("csl").and_then(Value::as_str);
            match templates::resolve_csl(name, Some(&cfg.root), false).map_err(|_| "the style")? {
                templates::CslOutcome::Default => {
                    println!("{}", tr("pandoc's built-in chicago-author-date is used (no .csl file)", lang));
                }
                templates::CslOutcome::File(p) => println!("{}\n  {}", shown(&p), title_of(&p)),
                templates::CslOutcome::Error(why) => {
                    eprintln!("{why}");
                    return Ok(ExitCode::from(1));
                }
            }
        }
        _ => return Err(NO_MORE.into()),
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_inside_code_are_not_sections() {
        let text = "# T\n\n## 1. A\n\n```bash\n## not a heading\n```\n\n### 1.1 B\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let titles: Vec<&str> = sections(&lines).into_iter().map(|s| s.1).collect();
        assert_eq!(titles, vec!["1. A", "1.1 B"]);
    }
}
