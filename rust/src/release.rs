//! `octavo release DOC LABEL`: this version tagged, and its PDF (and Word file), typeset here and now,
//! put on a GitHub Release. Port of `octavo/ghrelease.py`.
//!
//! What is attached must be what the tag points at, so before anything is typeset: the working tree is
//! clean, no analysis is stale and no value a placeholder, the tag is new, and `gh` can be used. The
//! analysis is not run. Nothing is tagged, pushed or uploaded before everything was typeset.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;

use crate::analysis::which;
use crate::build::command::{Args, build_docs};
use crate::bundle::Holder;
use crate::cli_json::{self, analysis_units, tr, tr_pairs};
use crate::argparse;
use crate::cmdkit::{self, text_of};
use crate::config::Config;
use crate::i18n;
use crate::prepare::preprocess::py_strip;
use crate::preview::PreviewResult;
use crate::{handmade, typeset, values, watch};

struct Git<'a>(&'a Path);

impl Git<'_> {
    /// (it succeeded, what it printed, what it complained of)
    fn ask(&self, args: &[&str]) -> Result<(bool, String, String), String> {
        let r = cmdkit::git(self.0, args)?;
        Ok((r.status.success(), text_of(&r.stdout), text_of(&r.stderr)))
    }
}

/// The tag's name; or everything that stands in the way, said at once.
fn preflight(cfg: &Config, doc: &str, label: &str, need_gh: bool, lang: &str) -> Result<Result<String, String>, String> {
    let git = Git(&cfg.root);
    let one = |why: &str| Ok(Err(tr(why, lang).to_string()));
    if which("git").is_none() {
        return one("git is not installed");
    }
    if !git.ask(&["rev-parse", "--is-inside-work-tree"])?.0 {
        return one("this project is not a git repository (git init, then commit)");
    }
    if let Err(why) = cmdkit::document(cfg, doc, lang) {
        return Ok(Err(why));
    }
    let mut problems: Vec<String> = Vec::new();
    let tag = format!("{doc}-{label}");
    let full = format!("refs/tags/{tag}");
    if !git.ask(&["check-ref-format", &full])?.0 {
        problems.push(tr_pairs("{tag} cannot be a git tag name", lang, &[("tag", &tag)]));
    } else if git.ask(&["rev-parse", "-q", "--verify", &full])?.0 {
        problems.push(tr_pairs("the tag {tag} already exists", lang, &[("tag", &tag)]));
    }
    let status = git.ask(&["status", "--porcelain"])?.1;
    let dirty = crate::lint::py_splitlines(&status);
    if !dirty.is_empty() {
        let lines: String = dirty.iter().take(10).map(|l| format!("\n    {l}")).collect();
        let why = "there are uncommitted changes — commit them first, so the tag points at what gets typeset:";
        problems.push(format!("{}{lines}", tr(why, lang)));
    }
    let values_dir = cfg.values.get("values_dir").and_then(|v| v.as_str()).ok_or("values_dir")?;
    if !values::placeholder_files(Path::new(values_dir)).is_empty() {
        let why = "the analysis values are still the placeholders octavo wrote — run the analysis first";
        problems.push(tr(why, lang).to_string());
    }
    let stamp = cli_json::read_stamp(cfg);
    let stale: Vec<PathBuf> =
        analysis_units(cfg)?.into_iter().filter(|u| cli_json::is_stale(cfg, u, &stamp)).map(|u| u.src).collect();
    for (files, why) in [
        (
            stale,
            "the analysis is stale ({files}) — run octavo analysis run, commit assets/values/, then release",
        ),
        (
            handmade::undrawn(cfg),
            "these figures have not been drawn since their .typ changed ({files}) — run octavo build, commit assets/figures/, then release",
        ),
        (
            handmade::unmade(cfg),
            "these tables have not been made since their .csv changed ({files}) — run octavo build, commit assets/tables/, then release",
        ),
    ] {
        if !files.is_empty() {
            let files = files.iter().map(|p| cfg.rel(p)).collect::<Vec<_>>().join(", ");
            problems.push(tr_pairs(why, lang, &[("files", &files)]));
        }
    }
    if !git.ask(&["remote", "get-url", "origin"])?.0 {
        problems.push(tr("there is no remote called origin to push the tag to", lang).to_string());
    }
    if need_gh {
        match which("gh") {
            None => problems.push(
                tr("the GitHub CLI (gh) is not installed: https://cli.github.com/ (then gh auth login)", lang).to_string(),
            ),
            Some(gh) => {
                if !Command::new(gh).args(["auth", "status"]).output().is_ok_and(|r| r.status.success()) {
                    problems.push(tr("gh is not logged in (gh auth login)", lang).to_string());
                }
            }
        }
    }
    if problems.is_empty() {
        return Ok(Ok(tag));
    }
    Ok(Err(problems.iter().map(|p| format!("  - {p}")).collect::<Vec<_>>().join("\n")))
}

/// What is attached: (the file, the name it gets). A paper's PDF is `main.pdf`, which does not say what
/// version it is; the output's name is added only where two would be called the same.
fn assets(results: &[PreviewResult], label: &str) -> Vec<(PathBuf, String)> {
    let ext = |p: &Path| p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut picked: Vec<(&PreviewResult, &PathBuf, String)> = Vec::new();
    for r in results {
        let word = r.outputs.iter().filter(|p| ext(p) == ".docx");
        for p in r.compiled.iter().chain(word).filter(|p| p.is_file()) {
            let part = if r.appendix { "-appendix" } else { "" };
            picked.push((r, p, format!("{}-{label}{part}{}", r.doc, ext(p))));
        }
    }
    let twice = |name: &str| picked.iter().filter(|(_, _, n)| n == name).count() > 1;
    picked
        .iter()
        .map(|(r, p, name)| {
            let name = if twice(name) { format!("{}-{label}-{}{}", r.doc, r.target, ext(p)) } else { name.clone() };
            ((*p).clone(), name)
        })
        .collect()
}

/// The Release's text: from what and with what it was typeset.
fn notes(tag: &str, sha: &str, files: &[(PathBuf, String)]) -> String {
    let first_line = |exe: &str, arg: &str| {
        let out = Command::new(which(exe)?).arg(arg).output().ok()?;
        Some(text_of(&out.stdout))
    };
    // `pandoc 3.11` -> its numbers
    let pandoc = first_line("pandoc", "-v")
        .and_then(|t| t.split('\n').next()?.split_whitespace().nth(1).map(str::to_string))
        .filter(|v| v.split('.').all(|n| n.parse::<u64>().is_ok()))
        .unwrap_or_else(|| "?".into());
    let typst = first_line("typst", "--version").map_or_else(|| "-".into(), |t| py_strip(&t).to_string());
    let mut out = format!("`{tag}` — commit `{sha}`\n\n- Octavo {}\n- pandoc {pandoc}\n- {typst}\n\n", crate::VERSION);
    for (_, name) in files {
        out += &format!("- `{name}`\n");
    }
    out
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = argparse::given(args)?;
    let lang = i18n::language();
    let cfg = cli_json::load_config(a.config(), None)?;
    let targets = a.value("--to").filter(|t| !t.is_empty()).map(watch::targets).transpose()?;
    let (name, label) = (a.positional[0].as_str(), a.positional[1].as_str());
    let stop = |why: String| {
        eprintln!("{why}");
        Ok(ExitCode::from(1))
    };
    let dry_run = a.has("--dry-run");
    let tag = match preflight(&cfg, name, label, !dry_run, lang)? {
        Ok(tag) => tag,
        Err(why) => return stop(format!("{}\n{why}", tr("not released:", lang))),
    };
    let doc = cfg.document(name).map_err(|_| "the document")?;
    let ask = Args {
        appendix: doc.appendix.is_some(),
        compile: true,
        offline: a.has("--offline"),
        citations: true,
        anonymous: a.has("--anonymous"),
        ..Args::default()
    };
    // only build/ is written so far
    let results = build_docs(&cfg, &[doc], targets.as_deref(), &ask, Arc::new(typeset::fonts()))
        .map_err(str::to_string)?;
    if results.iter().any(|r| !r.ok) {
        for r in results.iter().filter(|r| !r.ok) {
            eprintln!("== {} -> {}", r.doc, r.target);
            for line in &r.report {
                eprintln!("  {line}");
            }
        }
        return stop(tr("not released: the build failed", lang).to_string());
    }
    let files = assets(&results, label);
    if files.is_empty() {
        return stop(tr("not released: nothing was typeset to attach (no PDF or Word file)", lang).to_string());
    }
    let git = Git(&cfg.root);
    let sha = git.ask(&["rev-parse", "--short", "HEAD"])?.1;
    let sha = py_strip(&sha);
    let body = notes(&tag, sha, &files);
    // made ready before the tag: nothing here may fail once it is pushed
    let holder = Holder::new("octavo-release-").map_err(|e| e.to_string())?;
    let mut upload = Vec::new();
    for (p, name) in &files {
        let to = holder.0.join(name);
        fs::copy(p, &to).map_err(|e| e.to_string())?;
        upload.push(to);
    }
    let text = holder.0.join("notes.md");
    fs::write(&text, &body).map_err(|e| e.to_string())?;

    println!("{}", tr_pairs("tag {tag} on {sha}, with:", lang, &[("tag", &tag), ("sha", sha)]));
    for (p, name) in &files {
        println!("  {name}  ({})", cfg.rel(p));
    }
    if dry_run {
        println!("{}", tr("(dry run — nothing tagged, pushed or uploaded)", lang));
        return Ok(ExitCode::SUCCESS);
    }
    let said = |r: Result<(bool, String, String), String>| r.unwrap_or_else(|why| (false, String::new(), why));
    let title = format!("{name} {label}");
    let (ok, _, err) = said(git.ask(&["tag", "-a", &tag, "-m", &title]));
    if !ok {
        return stop(err);
    }
    let (ok, _, err) = said(git.ask(&["push", "origin", &format!("refs/tags/{tag}")]));
    if !ok {
        let why = "the tag was created locally but not pushed: git push origin {tag}";
        return stop(format!("{err}\n{}", tr_pairs(why, lang, &[("tag", &tag)])));
    }
    let made = Command::new(which("gh").unwrap_or_else(|| "gh".into()))
        .args(["release", "create", &tag])
        .args(&upload)
        .args(["--title", &title, "--notes-file"])
        .arg(&text)
        .current_dir(&cfg.root)
        .output();
    let (ok, out, err) = match made {
        Ok(r) => (r.status.success(), text_of(&r.stdout), text_of(&r.stderr)),
        Err(e) => (false, String::new(), e.to_string()),
    };
    if !ok {
        let why = "the tag {tag} is pushed, but the release was not made. Run octavo release again after deleting the tag (git tag -d {tag} && git push origin :refs/tags/{tag}), or attach the files by hand with gh release create";
        return stop(format!("{err}\n{}", tr_pairs(why, lang, &[("tag", &tag)])));
    }
    println!("{}", py_strip(&out));
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(doc: &str, target: &str, compiled: Option<PathBuf>, outputs: Vec<PathBuf>) -> PreviewResult {
        PreviewResult {
            doc: doc.into(),
            target: target.into(),
            ok: true,
            outputs,
            compiled,
            report: Vec::new(),
            appendix: false,
            lines: None,
            hint: None,
            needs: Vec::new(),
        }
    }

    #[test]
    fn attachments_are_named_after_the_version() {
        let holder = Holder::new("octavo-release-assets-").unwrap();
        let f = &holder.0;
        for n in ["main.pdf", "mypaper.docx", "deck.pdf", "deck-notes.pdf"] {
            fs::write(f.join(n), b"x").unwrap();
        }
        let got = assets(
            &[
                result("mypaper", "typst", Some(f.join("main.pdf")), vec![]),
                result("mypaper", "docx", None, vec![f.join("mypaper.docx")]),
                result("deck", "typst-slides", Some(f.join("deck.pdf")), vec![]),
                result("deck", "typst-notes", Some(f.join("deck-notes.pdf")), vec![]),
            ],
            "v1",
        );
        let names: Vec<&str> = got.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, ["mypaper-v1.pdf", "mypaper-v1.docx", "deck-v1-typst-slides.pdf", "deck-v1-typst-notes.pdf"]);
    }
}
