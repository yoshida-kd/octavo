//! `octavo migrate`: a project brought to today's form. Ported from `octavo/cli.py::cmd_migrate`,
//! `octavo/relocate.py` (`--docs`), `octavo/syntax.py` (`--syntax`), `octavo/helpers.py` (`--helper`) and
//! `octavo/scaffold.py` (`--rules`, and CLAUDE.md -> AGENTS.md). What could be brought up to date
//! (`--json`) is found in `cli_json/migrate.rs`, with the same functions.
//!
//! `--toml` is in `configmove.rs`. A project still on the old settings file is read only for it (and for
//! `--json`); the other moves are refused there.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{Value, json};

use crate::analysis::which;
use crate::build::command::{Args, build_docs};
use crate::build::templates;
use crate::argparse;
use crate::cli_json::{self, read_text_universal, slot_map, tr, tr_pairs, tr_slots};
use crate::config::{self, Config, Document};
use crate::configmove;
use crate::difflib::{splitlines, unified_diff};
use crate::i18n;
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_strip};
use crate::prepare::values::{mask_code, unmask_code};
use crate::scaffold;
use crate::typeset;

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let lang = i18n::language();
    let a = argparse::given(args)?.filled()?;
    if !a.positional.is_empty() {
        return Err("arguments the command does not take".into());
    }
    if a.has("--json") {
        let (out, code) = cli_json::run(&cli_json::Command::Migrate { config: a.config().map(Path::to_path_buf) })?;
        print!("{out}");
        return Ok(code);
    }
    let first = !["--docs", "--syntax", "--rules", "--helper"].iter().any(|f| a.has(f)); // the order below
    if a.has("--toml")
        && first
        && let Some(old) = configmove::load(a.config())?
        && cli_json::check_old_config(&old.cfg.root)
    {
        return old.convert(a.has("--dry-run"), lang);
    }
    let cfg = cli_json::load_config(a.config(), None)?;
    if cfg.in_old_file() {
        return Err("a move of a project on octavo.config.py".into());
    }
    let (dry_run, allow_dirty) = (a.has("--dry-run"), a.has("--allow-dirty"));
    if a.has("--docs") {
        docs(&cfg, dry_run, allow_dirty, lang)
    } else if a.has("--syntax") {
        syntax(&cfg, dry_run, allow_dirty, lang)
    } else if a.has("--rules") {
        rules(&cfg.root, dry_run, allow_dirty, lang)
    } else if a.has("--helper") {
        helper(&cfg, dry_run, lang)
    } else if a.has("--toml") {
        toml(&cfg.root, lang)
    } else {
        instructions(&cfg, dry_run, lang)
    }
}

// ---------------------------------------------------------------- shared

fn plural(text: &str, lang: &str, name: &str, n: usize, more: &[(&str, &str)]) -> String {
    let mut slots = slot_map(&[(name, json!(n))]);
    slots.extend(more.iter().map(|(k, v)| (k.to_string(), Value::String(v.to_string()))));
    tr_slots(text, lang, &slots)
}

fn dry(lang: &str) -> String {
    format!("({}) ", tr("dry run", lang))
}

/// git in `root`: whether it succeeded, and what it printed.
fn git(root: &Path, args: &[&str]) -> (bool, String) {
    match Command::new("git").arg("-C").arg(root).args(args).output() {
        Ok(o) => (o.status.success(), String::from_utf8_lossy(&o.stdout).replace("\r\n", "\n")),
        Err(_) => (false, String::new()),
    }
}

/// Without git the Python CLI stops; so it is asked before anything is said.
fn need_git() -> Result<(), String> {
    which("git").map(|_| ()).ok_or("git is not found".into())
}

fn in_git(root: &Path) -> bool {
    git(root, &["rev-parse", "--is-inside-work-tree"]).0
}

/// What has uncommitted changes among `paths`.
fn uncommitted(root: &Path, paths: &[String]) -> String {
    let mut args = vec!["status", "--porcelain", "--"];
    args.extend(paths.iter().map(String::as_str));
    py_strip(&git(root, &args).1).to_string()
}

fn shown(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Written with the line endings the file had (`syntax.write_like`).
fn write_like(path: &Path, text: &str, original: &[u8]) -> io::Result<()> {
    let crlf = original.windows(2).any(|w| w == b"\r\n");
    let text = text.replace("\r\n", "\n");
    fs::write(path, if crlf { text.replace('\n', "\r\n") } else { text })
}

/// A write that failed after others had been made: said, and the command ends there.
fn failed(path: &Path, e: &io::Error) -> ExitCode {
    eprintln!("{}: {e}", path.display());
    ExitCode::from(1)
}

// ---------------------------------------------------------------- CLAUDE.md -> AGENTS.md

fn instructions(cfg: &Config, dry_run: bool, lang: &str) -> Result<ExitCode, String> {
    let root = &cfg.root;
    let (claude, agents) = (root.join("CLAUDE.md"), root.join("AGENTS.md"));
    let moves = cli_json::check_migrate_instructions(root)?;
    let outdated: Vec<&str> =
        cli_json::helpers_status(cfg)?.into_iter().filter(|h| h.2 == "old").map(|h| h.0).collect();
    let line = if moves {
        "Moved the rules from CLAUDE.md to AGENTS.md; CLAUDE.md now points at it."
    } else if agents.is_file() {
        "AGENTS.md is already there, so there is nothing to move."
    } else if claude.is_file() {
        "CLAUDE.md already only points at AGENTS.md."
    } else {
        "There is no CLAUDE.md, so there is nothing to move."
    };
    if moves && !dry_run {
        let text = read_text_universal(&claude)?;
        let stub = templates::read_template("claude/en/stub.md", Some(root)).map_err(|_| "no template of CLAUDE.md")?;
        let stub = scaffold::render(&stub, &[("NAME", &root_name(root))], true);
        for (p, t) in [(&agents, &text), (&claude, &stub)] {
            if let Err(e) = fs::write(p, t) {
                return Ok(failed(p, &e));
            }
        }
    }
    println!("{}{}", if dry_run && moves { dry(lang) } else { String::new() }, tr(line, lang));
    if !moves && agents.is_file() {
        let slots = [("cmd", "octavo migrate --rules")];
        println!("{}", tr_pairs("to bring its Octavo sections up to date: {cmd}", lang, &slots));
    }
    if !outdated.is_empty() {
        println!(
            "{}",
            tr_pairs(
                "{files}: an older copy of the analysis helper; to update it: {cmd}",
                lang,
                &[("files", &outdated.join(", ")), ("cmd", "octavo migrate --helper")],
            )
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn root_name(root: &Path) -> String {
    root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

// ---------------------------------------------------------------- --toml

fn toml(root: &Path, lang: &str) -> Result<ExitCode, String> {
    if root.join("octavo.toml").is_file() {
        println!("{}", tr_pairs("{file} is already the settings file", lang, &[("file", "octavo.toml")]));
    } else {
        println!("{}", tr_pairs("no {file} here", lang, &[("file", "octavo.config.py")]));
    }
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------- --rules

fn rules(root: &Path, dry_run: bool, allow_dirty: bool, lang: &str) -> Result<ExitCode, String> {
    let Some(st) = cli_json::rules_update_and_edited(root)? else {
        println!(
            "{}",
            tr("There is no AGENTS.md (or CLAUDE.md with rules), so there is nothing to update.", lang)
        );
        return Ok(ExitCode::SUCCESS);
    };
    let file = [("file", st.file_name.as_str())];
    if st.changed.is_empty() {
        println!("{}", tr_pairs("{file}: every Octavo section is already current", lang, &file));
        return Ok(ExitCode::SUCCESS);
    }
    if !dry_run {
        need_git()?;
    }
    let p = root.join(&st.file_name);
    let original = fs::read(&p).map_err(|e| e.to_string())?;
    let name = &st.file_name;
    let (old, new) = (splitlines(&st.old, false), splitlines(&st.new, false));
    println!("{}", unified_diff(&old, &new, &format!("{name} (now)"), &format!("{name} (updated)"), "", 1).join("\n"));
    println!("\n{}", tr_pairs("sections to replace: {names}", lang, &[("names", &st.changed.join(", "))]));
    println!(
        "{}",
        tr(
            "anything you wrote inside these sections is replaced too — copy it out first if you want to keep it (text before the first section is kept)",
            lang
        )
    );
    if dry_run {
        println!("{}", tr("nothing was changed (drop --dry-run to update it)", lang));
        return Ok(ExitCode::SUCCESS);
    }
    let has_git = in_git(root);
    let path = shown(&p);
    if has_git && !allow_dirty && !uncommitted(root, std::slice::from_ref(&path)).is_empty() {
        println!(
            "{}",
            tr_pairs(
                "{file} has uncommitted changes — commit them first (so git can show and undo the update), or add --allow-dirty",
                lang,
                &file,
            )
        );
        return Ok(ExitCode::from(1));
    }
    let tracked = has_git && git(root, &["ls-files", "--error-unmatch", &path]).0;
    if !tracked {
        let bak = root.join(format!("{name}.bak"));
        if let Err(e) = fs::write(&bak, &st.old) {
            return Ok(failed(&bak, &e));
        }
        let kept = format!("{name}.bak");
        println!("{}", tr_pairs("the previous version is kept as {file}", lang, &[("file", &kept)]));
    }
    if let Err(e) = write_like(&p, &st.new, &original) {
        return Ok(failed(&p, &e));
    }
    let undo = if tracked {
        format!(" — {}", tr("git diff shows the change, git checkout undoes it", lang))
    } else {
        String::new()
    };
    println!("{}{undo}", tr_pairs("updated {file}", lang, &file));
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------- --helper

/// The versions from when numbers went to results/, figures and tables to figures/ and tables/
/// (`helpers.WROTE_TO_RESULTS`).
const WROTE_TO_RESULTS: &[&str] = &[
    "1fc41a6eb0352a9317a6c440e427d984e35d4ddf8de331f048bc8c779ca59634",
    "25658298bf8045b4a845d375b8f9cc931756b8c43ca50244b7100db82b98d8dc",
    "55ad1f03979dd3f56fcbda75ec34eb6baa691481a352ae4d53e726848e58d57c",
    "7386c693693b9a607ecbb24e36070bee0e09db171b5e420a4fd6ebfdf7202e1a",
];

fn helper(cfg: &Config, dry_run: bool, lang: &str) -> Result<ExitCode, String> {
    // everything is read before anything is said
    let mut rows = Vec::new();
    for (name, path, state) in cli_json::helpers_status(cfg)?.into_iter().filter(|h| h.2 != "unused") {
        let template = cli_json::HELPERS.iter().find(|h| h.0 == name).map(|h| h.2).unwrap_or_default();
        let new = String::from_utf8(cli_json::load_helper_template_bytes(template, &cfg.root)?)
            .map_err(|_| "a helper template that is not UTF-8")?;
        let old = if path.is_file() { fs::read(&path).map_err(|e| e.to_string())? } else { Vec::new() };
        rows.push((path, state, template, new, old));
    }
    if rows.is_empty() {
        println!("{}", tr("This project has no analysis, so there is no helper to update.", lang));
        return Ok(ExitCode::SUCCESS);
    }
    let (mut changed, mut replaced) = (0, 0);
    for (path, state, template, new, old) in rows {
        let rel = cfg.rel(&path);
        let say = |text: &str| println!("{}", tr_pairs(text, lang, &[("file", &rel)]));
        match state {
            "current" => {
                say("{file}: already the current version");
                continue;
            }
            "edited" => {
                let at = templates::find_template(template, Some(&cfg.root)).map(|p| shown(&p)).unwrap_or_default();
                println!(
                    "{}",
                    tr_pairs(
                        "{file}: left as it is — it matches no version Octavo has shipped, so it has been edited. To take the current version anyway, delete it and run this again (the current one, to compare: {template})",
                        lang,
                        &[("file", &rel), ("template", &at)],
                    )
                );
                continue;
            }
            "missing" if dry_run => say("{file}: would be put back (an analysis here uses it)"),
            "missing" => say("{file}: put back (an analysis here uses it)"),
            _ if dry_run => say("{file}: would be replaced with the current version"),
            _ => say("{file}: replaced with the current version"),
        }
        changed += 1;
        replaced += usize::from(state != "missing");
        if WROTE_TO_RESULTS.contains(&cli_json::helper_fingerprint(&old).as_str()) {
            println!(
                "  {}",
                tr(
                    "note: the old copy wrote values to results/ and figures and tables to figures/ and tables/; the current one writes where octavo.toml says (assets/ unless set)",
                    lang
                )
            );
        }
        if !dry_run {
            let made = path.parent().map_or(Ok(()), fs::create_dir_all);
            if let Err(e) = made.and_then(|()| write_like(&path, &new, &old)) {
                return Ok(failed(&path, &e));
            }
        }
    }
    if changed > 0 && dry_run {
        println!("{}", tr("nothing was changed (drop --dry-run to update it)", lang));
    } else if replaced > 0 {
        println!(
            "{}",
            tr_pairs(
                "The results on disk were made by the old copy; to make them again: {cmd}",
                lang,
                &[("cmd", "octavo analysis run")],
            )
        );
    }
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------- --docs

const DOCS_TABLE: &str = "[documents.docs]\nsrc = \"docs/*/\"\n";

struct Move<'a> {
    doc: &'a Document,
    dest: PathBuf,
    /// What moves along: (from, to)
    others: Vec<(PathBuf, PathBuf)>,
    /// The lines for the front matter
    front: Vec<String>,
    notes: Vec<String>,
}

/// (what moves, why others do not) (`relocate.plan`)
fn plan_moves<'a>(cfg: &'a Config, lang: &str) -> Result<(Vec<Move<'a>>, Vec<String>), String> {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#{1,3}[ \t]+\S").unwrap());
    let (mut moves, mut skipped) = (Vec::new(), Vec::new());
    for doc in &cfg.documents {
        if doc.derived || !doc.src.is_file() || doc.src.strip_prefix(&cfg.root).is_err() {
            continue;
        }
        let folder = cfg.root.join("docs").join(&doc.name);
        if folder.exists() {
            let slots = [("name", doc.name.as_str())];
            skipped.push(tr_pairs("{name}: docs/{name}/ is already there, so it was left alone", lang, &slots));
            continue;
        }
        let mut mv = Move {
            doc,
            dest: folder.join(format!("{}.md", doc.name)),
            others: Vec::new(),
            front: vec![format!("outputs: [{}]", doc.outputs().join(", "))],
            notes: Vec::new(),
        };
        let dir = doc.src.parent().unwrap_or(&cfg.root);
        // a paper has a folder of its own: everything in it is the paper's
        if doc.profile == "paper" && dir != cfg.root && dir.file_name().is_some_and(|n| n == doc.name.as_str()) {
            let mut files: Vec<PathBuf> =
                fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
            files.sort();
            for f in files {
                let name = f.file_name().unwrap_or_default().to_os_string();
                if f != doc.src && !name.to_string_lossy().starts_with('.') {
                    mv.others.push((f, folder.join(name)));
                }
            }
        } else if let Some(apx) = doc.appendix.as_ref().filter(|p| p.is_file()) {
            mv.others.push((apx.clone(), folder.join("appendix.md")));
        }
        if doc.sessions {
            mv.front.push("sessions: true".into());
        }
        let text = read_text_universal(&doc.src)?;
        for (f, _) in &mv.others {
            if f.extension().is_some_and(|e| e == "md") {
                read_text_universal(f)?; // must be readable: its links are rewritten after the move
            }
        }
        if doc.profile == "paper" {
            let masked = mask_code(&md::split_front_matter(&text).1).0;
            if let Some(first) = HEADING.find(&masked)
                && !py_strip(&md::strip_comments(&masked[..first.start()])).is_empty()
            {
                mv.notes.push(tr_pairs(
                    "{name}: the text before the first heading used to be left out of a paper; it will now be typeset (delete it if it was a note)",
                    lang,
                    &[("name", &doc.name)],
                ));
            }
        }
        moves.push(mv);
    }
    // an appendix that `src` finds too would move twice: it goes with its manuscript only
    let mut alone: Vec<usize> = Vec::new();
    for (i, mv) in moves.iter().enumerate() {
        let owner = moves.iter().enumerate().find(|(j, o)| {
            *j != i && !alone.contains(j) && o.others.iter().any(|(a, _)| *a == mv.doc.src)
        });
        if let Some((_, owner)) = owner {
            skipped.push(tr_pairs(
                "{name}: it is the appendix of {owner}, and goes with it",
                lang,
                &[("name", &mv.doc.name), ("owner", &owner.doc.name)],
            ));
            alone.push(i);
        }
    }
    let mut i = 0;
    moves.retain(|_| {
        i += 1;
        !alone.contains(&(i - 1))
    });
    Ok((moves, skipped))
}

/// A paper's only `# title`, where `##` follows it, and the text without that line (`relocate.take_title`).
fn take_title(body: &str) -> Option<(String, String)> {
    static H1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#[ \t]+(\S.*)$").unwrap());
    static SUB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#{2,3}[ \t]+\S").unwrap());
    let (masked, code) = mask_code(body);
    let mut h1 = H1.captures_iter(&masked);
    let (only, sub) = (h1.next()?, SUB.find(&masked)?);
    if h1.next().is_some() || only.get(0)?.start() >= sub.start() {
        return None;
    }
    let line = only.get(0)?;
    let after = &masked[line.end()..];
    let rest = format!("{}{}", &masked[..line.start()], after.strip_prefix('\n').unwrap_or(after));
    Some((unmask_code(py_strip(&only[1]), &code), unmask_code(&rest, &code)))
}

/// The moved manuscript: figure paths, what it makes, and a paper's title (`relocate.rewrite`).
fn rewrite(text: &str, mv: &Move, old_dir: &Path, new_dir: &Path) -> String {
    let mut text = md::rebase_links(text, old_dir, new_dir);
    let has_title = md::split_front_matter(&text).0.contains_key("title");
    if let Some(block) = md::front_matter_block(&text) {
        // targets: gives way to outputs:
        let kept: Vec<&str> = text[block.clone()]
            .split('\n')
            .filter(|l| !l.strip_prefix("targets").is_some_and(|r| r.trim_start_matches(is_py_ws).starts_with(':')))
            .collect();
        text = format!("{}{}{}", &text[..block.start], kept.join("\n"), &text[block.end..]);
    }
    let mut front = mv.front.clone();
    let off = md::front_matter_end(&text).unwrap_or(0);
    if mv.doc.profile == "paper"
        && let Some((title, body)) = take_title(&text[off..])
    {
        if !has_title {
            front.insert(0, format!("title: {}", md::yq(&json!(title))));
        }
        text.replace_range(off.., &body);
    }
    scaffold::with_front(&text, &front.iter().map(String::as_str).collect::<Vec<_>>())
}

fn move_path(root: &Path, from: &Path, to: &Path, in_git: bool) -> io::Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let (a, b) = (shown(from), shown(to));
    if in_git && git(root, &["ls-files", "--error-unmatch", &a]).0 && git(root, &["mv", &a, &b]).0 {
        return Ok(());
    }
    fs::rename(from, to)
}

/// docs/*/ added to the settings' documents. False: it has to be done by hand.
fn add_docs_entry(source: &Path) -> io::Result<bool> {
    let text = read_text_universal(source).map_err(io::Error::other)?;
    let table: toml::Table = toml::from_str(&text).map_err(io::Error::other)?;
    let docs = table.get("documents").and_then(|d| d.as_table());
    let read = |d: &toml::Value| {
        d.get("src").and_then(|s| s.as_str()).is_some_and(|s| s.trim_end_matches('/') == "docs/*")
    };
    if docs.is_some_and(|d| d.values().any(read)) {
        return Ok(true);
    }
    if docs.is_some_and(|d| d.contains_key("docs")) {
        return Ok(false);
    }
    fs::write(source, format!("{}\n\n{DOCS_TABLE}", text.trim_end_matches('\n')))?;
    Ok(true)
}

fn docs(cfg: &Config, dry_run: bool, allow_dirty: bool, lang: &str) -> Result<ExitCode, String> {
    let (moves, skipped) = plan_moves(cfg, lang)?;
    let root = &cfg.root;
    if !moves.is_empty() {
        need_git()?;
    }
    for line in skipped {
        println!("  {line}");
    }
    if moves.is_empty() {
        println!("{}", tr("nothing to move: every manuscript is already in docs/", lang));
        return Ok(ExitCode::SUCCESS);
    }
    let has_git = in_git(root);
    if has_git && !dry_run && !allow_dirty {
        let mut paths: Vec<String> = moves.iter().map(|m| shown(&m.doc.src)).collect();
        paths.extend(moves.iter().flat_map(|m| m.others.iter().map(|(a, _)| shown(a))));
        paths.extend(cfg.source.as_deref().map(shown));
        let dirty = uncommitted(root, &paths);
        if !dirty.is_empty() {
            println!(
                "{}\n{dirty}\n\n{}",
                tr(
                    "there are uncommitted changes in the manuscripts or the config — commit them first, then run this again",
                    lang
                ),
                tr_pairs(
                    "next: {commit}, then {migrate} (or {dirty} to move them as they are)",
                    lang,
                    &[
                        ("commit", "git commit -am \"…\""),
                        ("migrate", "octavo migrate --docs"),
                        ("dirty", "octavo migrate --docs --allow-dirty"),
                    ],
                )
            );
            return Ok(ExitCode::from(1));
        }
    }
    let head = if dry_run { dry(lang) } else { String::new() };
    for (i, mv) in moves.iter().enumerate() {
        println!("{head}{} -> {}", cfg.rel(&mv.doc.src), cfg.rel(&mv.dest));
        for (a, b) in &mv.others {
            println!("{head}  {} -> {}", cfg.rel(a), cfg.rel(b));
        }
        println!("{head}  {}", tr_pairs("front matter: {lines}", lang, &[("lines", &mv.front.join(", "))]));
        for n in &mv.notes {
            println!("  {}  {n}", tr("note", lang));
        }
        if !dry_run && let Err(e) = carry_out(root, mv, &moves[i + 1..], has_git) {
            return Ok(failed(&mv.dest, &e));
        }
    }
    if dry_run {
        println!("{}", tr("nothing was changed (drop --dry-run to move them)", lang));
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(source) = &cfg.source {
        match add_docs_entry(source) {
            Ok(true) => {}
            Ok(false) => println!(
                "{}\n{DOCS_TABLE}",
                tr("add this to documents in octavo.toml so docs/ is read:", lang)
            ),
            Err(e) => return Ok(failed(source, &e)),
        }
    }
    println!(
        "{}",
        plural(
            "moved {n} {n|manuscript|manuscripts} into docs/. The document names are the same, so builds, tags and the preview carry on as before",
            lang,
            "n",
            moves.len(),
            &[],
        )
    );
    Ok(ExitCode::SUCCESS)
}

fn carry_out(root: &Path, mv: &Move, later: &[Move], in_git: bool) -> io::Result<()> {
    let read = |p: &Path| read_text_universal(p).map_err(io::Error::other);
    let src = &mv.doc.src;
    let old_dir = src.parent().unwrap_or(root);
    let new_dir = mv.dest.parent().unwrap_or(root);
    let files = || std::iter::once((src, &mv.dest)).chain(mv.others.iter().map(|(a, b)| (a, b)));
    let locks: Vec<_> = files().map(|(a, _)| crate::locks::before_move(a)).collect();
    move_path(root, src, &mv.dest, in_git)?;
    for (a, b) in &mv.others {
        if later.iter().any(|m| m.others.iter().any(|(x, _)| x == a)) {
            fs::write(b, fs::read(a)?)?; // an appendix several manuscripts share: the last one takes the file
        } else {
            move_path(root, a, b, in_git)?;
        }
        if b.extension().is_some_and(|e| e == "md") {
            fs::write(b, md::rebase_links(&read(b)?, old_dir, new_dir))?;
        }
    }
    fs::write(&mv.dest, rewrite(&read(&mv.dest)?, mv, old_dir, new_dir))?;
    for ((a, b), l) in files().zip(locks) {
        crate::locks::after_move(a, b, l)?;
    }
    if old_dir != root {
        let _ = fs::remove_dir(old_dir); // only if nothing is left in it
    }
    Ok(())
}

// ---------------------------------------------------------------- --syntax

/// One line rewritten: (its number from 1, before, after or "" for a line taken out).
type Change = (usize, String, String);

pub(crate) struct SyntaxPlan {
    pub(crate) path: PathBuf,
    text: String,
    pub(crate) changes: Vec<Change>,
    /// (line, why it stays)
    left: Vec<(usize, String)>,
}

/// The older notation of a manuscript in the current one (`syntax.plan`). `keep_handout`: why
/// `.handout-only` stays, if it does.
fn plan_syntax(path: &Path, text: &str, keep_handout: Option<&str>, lang: &str) -> SyntaxPlan {
    let lines: Vec<&str> = text.split('\n').collect();
    let hidden = cli_json::syntax_hidden_lines(text);
    let mut new: Vec<Option<String>> = lines.iter().map(|l| Some(l.to_string())).collect();
    let (mut changes, mut left) = (Vec::new(), Vec::new());
    let mut closes: HashSet<usize> = HashSet::new();
    let is_close = |j: usize| cli_json::SYNTAX_DIV_CLOSE.is_match(lines[j]);
    for (i, &line) in lines.iter().enumerate() {
        if closes.contains(&i) {
            new[i] = None;
            continue;
        }
        if hidden.contains(&i) {
            continue;
        }
        if let Some(c) = cli_json::SYNTAX_SESSION_OPEN.captures(line) {
            let Some(repl) = cli_json::syntax_session_line(&c["attr"]) else {
                let why = "a session marker with attributes the one-line form cannot hold";
                left.push((i + 1, tr(why, lang).to_string()));
                continue;
            };
            changes.push((i + 1, line.to_string(), repl.clone()));
            new[i] = Some(repl);
            if let Some(close) = cli_json::syntax_empty_until_close(&lines, i) {
                new[i + 1..close].fill(None);
                closes.insert(close);
                continue;
            }
            // with contents: they stay at the head of the session, only the closing line goes
            let mut depth = 1;
            for (j, l) in lines.iter().enumerate().skip(i + 1) {
                if is_close(j) {
                    depth -= 1;
                    if depth == 0 {
                        closes.insert(j);
                        break;
                    }
                } else if cli_json::SYNTAX_DIV_OPEN.is_match(l) {
                    depth += 1;
                }
            }
            continue;
        }
        if let Some(c) = cli_json::SYNTAX_SLIDE_MARK.captures(line) {
            let close = cli_json::syntax_empty_until_close(&lines, i);
            let Some((close, repl)) = close.and_then(|j| Some((j, cli_json::syntax_newslide(&c["attr"])?))) else {
                left.push((i + 1, tr("a slide marker with contents or other attributes", lang).to_string()));
                continue;
            };
            changes.push((i + 1, line.to_string(), repl.clone()));
            new[i] = Some(repl);
            new[i + 1..close].fill(None);
            closes.insert(close);
            continue;
        }
        // `.handout-only` and the like: the opening of a block, and [..]{.…} in a line
        let trimmed = py_strip(line);
        let is_div =
            cli_json::SYNTAX_DIV_OPEN.is_match(trimmed) && !cli_json::SYNTAX_DIV_CLOSE.is_match(trimmed);
        let fixed = cli_json::fix_handout_classes(line);
        if fixed == line || !(is_div || cli_json::SYNTAX_SPAN_ATTR.is_match(line)) {
            continue;
        }
        if let Some(why) = keep_handout {
            left.push((i + 1, why.to_string()));
            continue;
        }
        let fixed = if is_div {
            fixed
        } else {
            cli_json::SYNTAX_SPAN_ATTR
                .replace_all(line, |c: &regex::Captures<'_>| {
                    format!("{}{}{}", &c[1], cli_json::fix_handout_classes(&c[2]), &c[3])
                })
                .into_owned()
        };
        if fixed != line {
            changes.push((i + 1, line.to_string(), fixed.clone()));
            new[i] = Some(fixed);
        }
    }
    changes.extend(closes.iter().map(|&c| (c + 1, lines[c].to_string(), String::new())));
    changes.sort_by_key(|c| c.0);
    let text = new.into_iter().flatten().collect::<Vec<_>>().join("\n");
    SyntaxPlan { path: path.to_path_buf(), text, changes, left }
}

/// Every document with the plans of its manuscript and appendix (`syntax.plan_all`).
pub(crate) fn plan_all<'a>(cfg: &'a Config, lang: &str) -> Result<Vec<(&'a Document, Vec<SyntaxPlan>)>, &'static str> {
    let mut out = Vec::new();
    for doc in &cfg.documents {
        let keep = if doc.profile != "handout" {
            Some(
                ".handout-only: this document is not in the handout layout, so .handout-only shows in none of its outputs — left as it is",
            )
        } else if doc.outputs().iter().any(|o| o == "poster") {
            Some(
                ".handout-only: this document also makes a poster, where .no-slides shows but .handout-only does not — left as it is",
            )
        } else {
            None
        };
        let mut plans = Vec::new();
        for p in std::iter::once(&doc.src).chain(doc.appendix.as_ref().filter(|p| p.is_file())) {
            plans.push(plan_syntax(p, &read_text_universal(p)?, keep.map(|w| tr(w, lang)), lang));
        }
        out.push((doc, plans));
    }
    Ok(out)
}

/// The document built as `octavo build --offline --no-citations` does: every output's bytes.
fn build(cfg: &Config, name: &str, fonts: &Arc<typst_kit::fonts::FontStore>) -> Result<BTreeMap<PathBuf, Vec<u8>>, String> {
    let doc = cfg.document(name).map_err(|_| "the document after the rewrite")?;
    let args = Args { appendix: doc.appendix.is_some(), offline: true, ..Args::default() };
    let results = build_docs(cfg, &[doc], None, &args, fonts.clone())?;
    let files = results.into_iter().flat_map(|r| r.outputs).filter(|p| p.is_file());
    files.map(|p| fs::read(&p).map(|b| (p, b)).map_err(|e| e.to_string())).collect()
}

fn syntax(cfg: &Config, dry_run: bool, allow_dirty: bool, lang: &str) -> Result<ExitCode, String> {
    let plans = plan_all(cfg, lang)?;
    let mut out = String::new();
    for p in plans.iter().flat_map(|(_, ps)| ps) {
        for (line, why) in &p.left {
            let _ = writeln!(out, "  {}:{line}  {} — {why}", cfg.rel(&p.path), tr("left as it is", lang));
        }
    }
    if plans.iter().all(|(_, ps)| ps.iter().all(|p| p.changes.is_empty())) {
        println!("{out}{}", tr("nothing to rewrite: the manuscripts already use the current notation", lang));
        return Ok(ExitCode::SUCCESS);
    }
    let head = if dry_run { dry(lang) } else { String::new() };
    for p in plans.iter().flat_map(|(_, ps)| ps) {
        for (line, old, new) in &p.changes {
            let new = if new.is_empty() { format!("({})", tr("line removed", lang)) } else { new.clone() };
            let _ = writeln!(out, "{head}{}:{line}  {}  ->  {new}", cfg.rel(&p.path), py_strip(old));
        }
    }
    if dry_run {
        println!("{out}{}", tr("nothing was changed (drop --dry-run to rewrite them)", lang));
        return Ok(ExitCode::SUCCESS);
    }
    let root = &cfg.root;
    if !allow_dirty {
        need_git()?;
        let paths: Vec<String> = plans
            .iter()
            .flat_map(|(_, ps)| ps)
            .filter(|p| !p.changes.is_empty())
            .map(|p| shown(&p.path))
            .collect();
        let dirty = if in_git(root) { uncommitted(root, &paths) } else { String::new() };
        if !dirty.is_empty() {
            println!(
                "{out}{}\n{dirty}\n\n{}",
                tr(
                    "there are uncommitted changes in the manuscripts — commit them first, so the rewrite is a change of its own",
                    lang
                ),
                tr_pairs(
                    "next: {commit}, then {migrate} (or {dirty} to rewrite them as they are)",
                    lang,
                    &[
                        ("commit", "git commit -am \"…\""),
                        ("migrate", "octavo migrate --syntax"),
                        ("dirty", "octavo migrate --syntax --allow-dirty"),
                    ],
                )
            );
            return Ok(ExitCode::from(1));
        }
    }
    // Whether Rust can build every document shows only as it does: nothing is said until the end, and
    // a refusal puts every manuscript back, so that nothing is half moved.
    let mut originals: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let held = crate::locks::hold(cfg);
    match rewrite_all(cfg, &plans, &mut out, &mut originals, lang) {
        Ok(failed) => {
            held.release();
            print!("{out}");
            Ok(ExitCode::from(u8::from(failed)))
        }
        Err(why) => {
            for (path, data) in &originals {
                let _ = fs::write(path, data);
            }
            Err(why)
        }
    }
}

/// True if a document had to be put back.
fn rewrite_all(
    cfg: &Config,
    plans: &[(&Document, Vec<SyntaxPlan>)],
    out: &mut String,
    originals: &mut Vec<(PathBuf, Vec<u8>)>,
    lang: &str,
) -> Result<bool, String> {
    // The comparison does not need pandoc here, but without it the Python CLI goes ahead unchecked
    let can_check = which("pandoc").is_some();
    if !can_check {
        let _ = writeln!(
            out,
            "{}",
            tr("pandoc is not found, so the outputs could not be compared before and after", lang)
        );
    }
    let fonts = Arc::new(typeset::fonts());
    let mut failed = false;
    for (doc, plans) in plans {
        let todo: Vec<&SyntaxPlan> = plans.iter().filter(|p| !p.changes.is_empty()).collect();
        if todo.is_empty() {
            continue;
        }
        let name = doc.name.as_str();
        let before = if can_check { Some(build(cfg, name, &fonts)?) } else { None };
        let start = originals.len();
        for p in todo {
            let data = fs::read(&p.path).map_err(|e| e.to_string())?;
            originals.push((p.path.clone(), data));
            write_like(&p.path, &p.text, &originals[originals.len() - 1].1).map_err(|e| e.to_string())?;
        }
        let Some(before) = before else {
            let _ = writeln!(out, "{}", tr_pairs("rewrote {name}", lang, &[("name", name)]));
            continue;
        };
        let now = config::load(cfg.source.as_deref()).map_err(|_| "the settings after the rewrite")?;
        let after = build(&now, name, &fonts)?;
        let mut diff: Vec<&PathBuf> = before.keys().chain(after.keys()).filter(|k| before.get(*k) != after.get(*k)).collect();
        diff.sort();
        diff.dedup();
        if diff.is_empty() {
            let text = "rewrote {name} — every output is the same as before ({n} {n|file|files})";
            let _ = writeln!(out, "{}", plural(text, lang, "n", after.len(), &[("name", name)]));
            continue;
        }
        for (path, data) in originals.drain(start..) {
            fs::write(path, data).map_err(|e| e.to_string())?;
        }
        build(cfg, name, &fonts)?; // the outputs go back to the manuscript's too
        failed = true;
        let text = "{name}: the outputs changed, so it was put back as it was:";
        let _ = writeln!(out, "{}", tr_pairs(text, lang, &[("name", name)]));
        for k in diff.iter().take(8) {
            let _ = writeln!(out, "    {}", cfg.rel(k));
        }
    }
    Ok(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::cases::{check, s};
    use serde_json::json;

    #[test]
    fn plan_as_python() {
        check("syntax.plan", |r| {
            let args = &r["args"];
            let handout_ok = args["handout_ok"].as_bool().unwrap();
            let keep_handout = if handout_ok {
                None
            } else {
                Some(s(r, "handout_why"))
            };
            let pl = plan_syntax(Path::new(s(r, "path")), s(r, "text"), keep_handout, "en");
            let changes: Vec<serde_json::Value> = pl
                .changes
                .into_iter()
                .map(|(line, old, new)| json!({"line": line, "old": old, "new": new}))
                .collect();
            json!({
                "path": pl.path.to_string_lossy(),
                "text": pl.text,
                "changes": changes,
                "left": pl.left,
            })
        });
    }

    #[test]
    fn write_like_keeps_line_endings() {
        let dir = std::env::temp_dir().join(format!("octavo-migrate-eol-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.md");
        write_like(&f, "a\nb\n", b"old\r\nfile\r\n").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"a\r\nb\r\n");
        write_like(&f, "a\nb\n", b"old\nfile\n").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"a\nb\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn title_heading_moves_into_front_matter() {
        let doc = Document {
            name: "x".into(),
            src: PathBuf::from("a"),
            profile: "paper".into(),
            targets: vec!["typst".into()],
            appendix: None,
            out: None,
            meta: serde_json::Map::new(),
            sessions: false,
            part: None,
            config_targets: Vec::new(),
            derived: false,
            translation_of: None,
            lang: None,
        };
        let mv = Move {
            doc: &doc,
            dest: PathBuf::from("b"),
            others: Vec::new(),
            front: vec!["outputs: [pdf]".into()],
            notes: Vec::new(),
        };
        let got = rewrite(
            "```r\n# Of `lm()`\n```\n\n# Of `lm()`  \n\n## Intro\n",
            &mv,
            Path::new("/p/papers/x"),
            Path::new("/p/docs/x"),
        );
        let parts: Vec<&str> = got.split("---\n").skip(1).collect();
        assert_eq!(
            parts,
            vec!["title: Of `lm()`\noutputs: [pdf]\n", "\n```r\n# Of `lm()`\n```\n\n\n## Intro\n"],
            "{got}"
        );
        let got = rewrite(
            "# The Title\n\n## Intro\n\nText.\n",
            &mv,
            Path::new("/p/papers/x"),
            Path::new("/p/docs/x"),
        );
        assert!(got.starts_with("---\ntitle: The Title\noutputs: [pdf]\n---\n"), "{got}");
        assert!(!got.contains("# The Title"));
    }
}
