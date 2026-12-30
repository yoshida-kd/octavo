//! `octavo bundle`: a document's output repacked for a journal's submission system, or (with
//! `--replication`, `replication.rs`) what is needed to reproduce the results. Port of
//! `octavo/bundle.py`.
//!
//! `build/` is never changed: the package is made from copies. Where the output goes, nothing that
//! Octavo did not write is removed (`check_out`, called before anything else).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use fancy_regex::{Captures, Regex};
use serde_json::{Map, Value};

use crate::audit::{fmt_commas, self_citations};
use crate::build::command::unknown_target;
use crate::build::pandoc_out::code_of;
use crate::build::{file_stem, strip_typst_line_comments, splits_appendix};
use crate::cli_json::{
    load_config, py_json_dumps_indent, py_stem, read_text_universal, slot_map, tr, tr_pairs, tr_slots,
};
use crate::argparse::{self, Given};
use crate::cmdkit::py_path;
use crate::config::{self, BackendAttrs, Config, Document, backend_attrs, py_resolve};
use crate::dataset::{walk_files, write_text};
use crate::i18n;
use crate::prepare::preprocess::{py_str, py_strip, py_truthy};
use crate::replication;
use crate::watch;
use crate::zipfile;

/// Why a bundle is not made: said to the reader, or a short reason.
pub enum Stop {
    Said(String),
    Python(String),
}

impl From<&'static str> for Stop {
    fn from(why: &'static str) -> Self {
        Self::Python(why.into())
    }
}

impl From<config::Refused> for Stop {
    fn from(_: config::Refused) -> Self {
        Self::Python("a setting or a path was refused".into())
    }
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Self {
        Self::Python(e.to_string())
    }
}

/// What went into the package, and what is said of it.
pub struct Package {
    pub files: Vec<PathBuf>,
    pub report: Vec<String>,
    pub ok: bool,
}

impl Package {
    pub fn new() -> Self {
        Self { files: Vec::new(), report: Vec::new(), ok: true }
    }

    pub fn say(&mut self, tag: &str, text: &str, lang: &str) {
        self.report.push(format!("{} {text}", tr(tag, lang)));
    }
}

/// Copy with the permissions and the time of the last change (`shutil.copy2`).
pub fn copy_file(src: &Path, dest: &Path) -> io::Result<()> {
    fs::copy(src, dest)?;
    let time = fs::metadata(src)?.modified()?;
    // the time is an extra: a read-only file on Windows keeps today's
    let _ = fs::OpenOptions::new().read(true).write(cfg!(windows)).open(dest).and_then(|f| f.set_modified(time));
    Ok(())
}

/// A temporary folder, removed when it goes out of use.
pub struct Holder(pub PathBuf);

impl Holder {
    pub fn new(prefix: &str) -> io::Result<Self> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let p = env::temp_dir().join(format!("{prefix}{}-{now:x}", std::process::id()));
        // the package may hold data that is not to be shared yet: for the owner alone
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(&p)?;
        #[cfg(not(unix))]
        fs::create_dir(&p)?;
        Ok(Self(py_resolve(&p).unwrap_or(p)))
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn name_of(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn sort_paths(paths: &mut [PathBuf]) {
    paths.sort_by(|a, b| a.components().cmp(b.components()));
}

// ---------------------------------------------------------------- the document's output

/// Make every reference to an outside file its name alone: the text, and the paths it had. Lines that
/// are comments are not followed (`TypstBackend.flatten_assets`).
fn flatten(text: &str) -> Result<(String, Vec<String>), Stop> {
    static REFS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
        [
            r#"(?P<head>image\()"(?P<path>[^"]+)""#,
            r#"(?P<head>(?<![\w-])#?include\s+)"(?P<path>[^"]+)""#,
            r#"(?P<head>#bibliography\()"(?P<path>[^"]+)""#,
        ]
        .map(|re| Regex::new(re).unwrap())
    });
    let mut refs = Vec::new();
    let mut out = Vec::new();
    for line in text.split('\n') {
        let mut line = line.to_string();
        if !py_strip(&line).starts_with("//") {
            for re in REFS.iter() {
                let flat = re.replace_all(&line, |m: &Captures| {
                    refs.push(m["path"].to_string());
                    format!("{}\"{}\"", &m["head"], name_of(&py_path(&m["path"])))
                });
                line = flat.into_owned();
            }
        }
        out.push(line);
    }
    Ok((out.join("\n"), refs))
}

/// The same for LaTeX (`LatexBackend.flatten_assets`). The definitions of commands (`#1`) and what is
/// read only if it is there (`\\IfFileExists`) are not followed either.
fn flatten_latex(text: &str) -> (String, Vec<String>) {
    static GRAPHICS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?P<head>\\includegraphics(?:\[[^\]]*\])?)\{(?P<path>[^{}#]+)\}").unwrap());
    static KEYED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?P<head>\\(?:inputtable|input|include))\{(?P<path>[^{}#]+)\}").unwrap());
    let mut refs = Vec::new();
    let mut out = Vec::new();
    for line in text.split('\n') {
        let mut code = code_of(line).to_string();
        let comment = &line[code.len()..];
        if !code.contains('#') && !code.contains("\\IfFileExists") {
            for (re, ext) in [(&*GRAPHICS, ""), (&*KEYED, ".tex")] {
                let flat = re.replace_all(&code, |m: &Captures| {
                    refs.push(format!("{}{ext}", &m["path"]));
                    format!("{}{{{}}}", &m["head"], name_of(&py_path(&m["path"])))
                });
                code = flat.into_owned();
            }
        }
        out.push(code + comment);
    }
    (out.join("\n"), refs)
}

/// The document's output and the files it refers to, side by side in `dest`.
fn collect(cfg: &Config, backend: &BackendAttrs, dest: &Path, doc: &Document, lang: &str) -> Result<Package, Stop> {
    let mut res = Package::new();
    let out_dir = cfg.out_dir(&backend.name, Some(doc))?;
    let target = backend.name.as_str();
    let dir = out_dir.to_string_lossy();
    if !out_dir.is_dir() {
        res.ok = false;
        let why = "no output at {dir} (run octavo build --to {target} first)";
        res.say("[stopped]", &tr_pairs(why, lang, &[("dir", &dir), ("target", target)]), lang);
        return Ok(res);
    }
    // a document whole in itself lies beside the others', one with a main.* has the folder to itself
    let whole = backend.always_standalone || doc.profile != "paper";
    let one = format!("{}{}", file_stem(backend, &doc.name, None), backend.ext);
    let mut texts: Vec<PathBuf> = fs::read_dir(&out_dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && if whole { name_of(p) == one } else { name_of(p).ends_with(&backend.ext) })
        .collect();
    texts.sort();
    if texts.is_empty() && !backend.binary {
        res.ok = false;
        let pattern = if whole { one } else { format!("*{}", backend.ext) };
        let why = "no {pattern} in {dir} (run octavo build {doc} --to {target} first)";
        let slots = [("pattern", pattern.as_str()), ("dir", &dir), ("doc", &doc.name), ("target", target)];
        res.say("[stopped]", &tr_pairs(why, lang, &slots), lang);
        return Ok(res);
    }
    fs::create_dir_all(dest)?;
    // names taken, with where they came from: two files of one name clash
    let mut taken: Vec<(String, PathBuf)> = Vec::new();
    let mut wanted: Vec<(PathBuf, String)> = Vec::new();
    if backend.binary {
        wanted.extend(texts.into_iter().map(|p| (p, tr("output", lang).to_string())));
    } else {
        // the texts first: one referring to another must not put the original over the flattened copy
        for src in &texts {
            let text = read_text_universal(src)?;
            let (flat, refs) = match target {
                "latex" => flatten_latex(&text),
                "beamer" => (text.clone(), Vec::new()),
                _ => flatten(&text)?,
            };
            let copy = dest.join(name_of(src));
            write_text(&copy, &flat)?;
            res.files.push(copy);
            taken.push((name_of(src), py_resolve(src)?));
            for rel in refs {
                let p = py_resolve(&out_dir.join(&rel))?;
                // a layout that makes the appendix its own PDF needs none when the paper has none
                let appendix = name_of(&py_path(&rel)) == format!("appendix{}", backend.ext);
                if !p.is_file() && appendix && splits_appendix(&text) {
                    continue;
                }
                wanted.push((p, tr_pairs("referenced by {name}", lang, &[("name", &name_of(src))])));
            }
        }
    }
    let bib = PathBuf::from(cfg.values.get("bib_file").and_then(Value::as_str).ok_or("bib_file")?);
    if bib.is_file() {
        wanted.push((bib, tr("bibliography", lang).to_string()));
    }
    for (src, why) in wanted {
        let name = name_of(&src);
        let full = py_resolve(&src)?;
        if let Some((_, first)) = taken.iter().find(|(n, _)| *n == name) {
            if *first != full {
                let slots = [("name", name.as_str()), ("a", &first.to_string_lossy()), ("b", &src.to_string_lossy())];
                let why = "two files share the name {name} ({a} and {b}) — rename one";
                res.say("[clash]", &tr_pairs(why, lang, &slots), lang);
                res.ok = false;
            }
        } else if !src.is_file() {
            res.say("[missing]", &format!("{why}: {}", src.display()), lang);
            res.ok = false;
        } else {
            copy_file(&src, &dest.join(&name))?;
            res.files.push(dest.join(&name));
            taken.push((name, full));
        }
    }
    Ok(res)
}

// ---------------------------------------------------------------- blind review

/// Whether the layout really switches on `anonymous` (a comment about it does not count).
fn uses_guard(backend: &BackendAttrs, text: &str) -> bool {
    static GUARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#if\s+anonymous\b").unwrap());
    static TEX_GUARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?<!\\newif)\\ifanonymous").unwrap());
    if backend.name == "latex" {
        let code: Vec<&str> = text.split('\n').map(code_of).collect();
        return TEX_GUARD.is_match(&code.join("\n")).unwrap_or(false);
    }
    if backend.anonymous_guard.is_empty() {
        return false;
    }
    let code = strip_typst_line_comments(text);
    GUARD.is_match(&code).unwrap_or(false) || code.contains("octavo-article")
}

/// Look for what tells who the author is in the gathered files.
fn check_anonymous(cfg: &Config, backend: &BackendAttrs, dest: &Path, res: &mut Package, lang: &str) -> Result<(), Stop> {
    const TAG: &str = "[anonymous]";
    let meta = cfg.values.get("meta");
    let mut needles: Vec<String> = match meta.and_then(|m| m.get("author")).filter(|a| py_truthy(a)) {
        None => Vec::new(),
        Some(Value::Array(a)) => a.iter().map(py_str).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        Some(other) => vec![py_str(other)],
    };
    needles.extend(meta.and_then(|m| m.get("institute")).filter(|i| py_truthy(i)).map(py_str));
    needles.retain(|n| !py_strip(n).is_empty());
    let guard = match backend.anonymous_guard.as_str() {
        "" => tr("a conditional", lang),
        guard => guard,
    };
    let mut built_so = false;
    let mut files: Vec<PathBuf> = fs::read_dir(dest)?.filter_map(Result::ok).map(|e| e.path()).collect();
    files.sort();
    for p in files {
        let name = name_of(&p);
        if !p.is_file() || !matches!(&name[py_stem(&p).len()..], ".tex" | ".typ" | ".md") {
            continue;
        }
        let text = String::from_utf8_lossy(&fs::read(&p)?).into_owned();
        if name == "flags.tex" || name == "flags.typ" {
            built_so = text.contains("true");
            continue;
        }
        let guarded = uses_guard(backend, &text);
        for needle in needles.iter().filter(|n| text.contains(*n)) {
            let slots = [("file", name.as_str()), ("guard", guard), ("needle", needle)];
            let why = if guarded {
                "{file} switches on {guard}, so it does not reach the typeset output. But **{needle} is still in the source file** — delete it if the journal wants the .tex itself"
            } else {
                res.ok = false;
                "{needle} is still in {file} (guard it with {guard}, or delete it by hand)"
            };
            res.say(TAG, &tr_pairs(why, lang, &slots), lang);
        }
    }
    if !built_so {
        let why = "no sign this was built anonymously. Run octavo build --anonymous --to <format> first";
        res.say(TAG, tr(why, lang), lang);
        res.ok = false;
    }
    let mine = self_citations(cfg)?;
    if !mine.is_empty() {
        let keys = mine.join(if lang == "ja" { "、" } else { ", " });
        let slots = slot_map(&[("n", Value::from(mine.len())), ("keys", Value::String(keys))]);
        let why = "{n} possible {n|self-citation|self-citations}: {keys} (whether to mask {n|it|them} depends on the journal)";
        res.say(TAG, &tr_slots(why, lang, &slots), lang);
    }
    Ok(())
}

// ---------------------------------------------------------------- which document, and where to

fn pick_paper(cfg: &Config, name: Option<&str>, lang: &str) -> Result<Document, Stop> {
    if let Some(name) = name.filter(|n| !n.is_empty()) {
        return Ok(cfg.document(name)?);
    }
    let papers: Vec<&Document> = cfg.documents.iter().filter(|d| d.profile == "paper").collect();
    match papers[..] {
        [one] => Ok(one.clone()),
        [] => Err(Stop::Said(
            tr("there is no paper. Name the document to package (octavo bundle <name>)", lang).to_string(),
        )),
        _ => {
            let names = papers.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ");
            Err(Stop::Said(format!(
                "{}\n  {}",
                tr("there is more than one paper. Name the one to package: octavo bundle <name>", lang),
                tr_pairs("papers: {names}", lang, &[("names", &names)])
            )))
        }
    }
}

fn record_path(cfg: &Config) -> PathBuf {
    cfg.root.join("build").join(".bundle-folders.json")
}

fn files_in(folder: &Path) -> BTreeSet<String> {
    let mut files = Vec::new();
    walk_files(folder, &mut files);
    files
        .iter()
        .filter_map(|p| p.strip_prefix(folder).ok())
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .collect()
}

/// The folders Octavo made, with the files it put there.
fn folders(cfg: &Config) -> Map<String, Value> {
    match fs::read_to_string(record_path(cfg)).ok().and_then(|s| serde_json::from_str(&s).ok()) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn remember(cfg: &Config, folder: &Path) -> io::Result<()> {
    let mut got = folders(cfg);
    let files = files_in(folder).into_iter().map(Value::String).collect();
    got.insert(folder.to_string_lossy().into_owned(), Value::Array(files));
    let path = record_path(cfg);
    path.parent().map_or(Ok(()), fs::create_dir_all)?;
    write_text(&path, &(py_json_dumps_indent(&Value::Object(got)) + "\n"))
}

/// Refuse an output place where something not ours would be lost. Nothing has been removed yet.
fn check_out(cfg: &Config, out: &Path, as_dir: bool, lang: &str) -> Result<(), Stop> {
    let shown = out.to_string_lossy();
    let refuse = |why: &str| Err(Stop::Said(tr_pairs(why, lang, &[("path", &shown)])));
    let root = py_resolve(&cfg.root)?;
    if root.starts_with(out) {
        return refuse("{path} holds this project, so it cannot be the output");
    }
    if as_dir {
        if out.is_file() {
            return refuse("{path} is a file. Choose another --out");
        }
        if out.is_dir() {
            let known = folders(cfg);
            let ours: BTreeSet<&str> =
                known.get(&*shown).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            if !files_in(out).iter().all(|f| ours.contains(f.as_str())) {
                return refuse(
                    "{path} already exists and has files Octavo did not write, so it was left alone. Choose another --out, or move it",
                );
            }
        }
    } else if out.is_dir() {
        return refuse("{path} is a folder, so the zip cannot go there. Choose another --out, or move the folder");
    } else if out.is_file() && !zipfile::is_zip(out) {
        return refuse("{path} already exists and is not a zip, so it was left alone. Choose another --out");
    }
    Ok(())
}

// ---------------------------------------------------------------- octavo bundle

fn make(cfg: &Config, a: &Given, target: &'static str, lang: &str) -> Result<ExitCode, Stop> {
    let as_replication = a.has("--replication");
    let verify = a.has("--verify");
    if a.has("--standalone") && !as_replication {
        return Err(Stop::Said(tr("--standalone goes with --replication", lang).into()));
    }
    if (a.value("--lang").is_some() || verify) && !as_replication {
        return Err(Stop::Said(tr("--lang and --verify go with --replication", lang).into()));
    }
    let document = a.positional.first().map(String::as_str);
    let doc = if as_replication { None } else { Some(pick_paper(cfg, document, lang)?) };
    let backend = backend_attrs(target).ok_or("an output this octavo does not know")?;
    let as_dir = a.has("--dir");
    let default = doc.as_ref().map_or("replication".to_string(), |d| format!("submission-{}", d.name));
    let name = match a.value("--out").filter(|o| !o.is_empty()) {
        Some(out) => out.to_string(),
        None if as_dir => default,
        None => format!("{default}.zip"),
    };
    let out = py_resolve(&cfg.root.join(name))?;
    check_out(cfg, &out, as_dir, lang)?;

    // a zip is made in a temporary folder: a folder of the same name beside it is not touched
    let holder = if as_dir { None } else { Some(Holder::new("octavo-bundle-")?) };
    let work = holder.as_ref().map_or(out.clone(), |h| h.0.join("bundle"));
    if as_dir && out.is_dir() {
        fs::remove_dir_all(&out)?;
    }
    let gathered = match &doc {
        Some(doc) => collect(cfg, backend, &work, doc, lang).and_then(|mut res| {
            if a.has("--anonymous") && !res.files.is_empty() {
                check_anonymous(cfg, backend, &work, &mut res, lang)?;
            }
            Ok(res)
        }),
        None => {
            let asked = replication::Asked {
                raw: a.has("--with-raw-data"),
                standalone: a.has("--standalone"),
                japanese: a.value("--lang") == Some("ja"),
                verify,
            };
            replication::gather(cfg, &work, &asked, lang)
        }
    };
    let sizes = |files: &[PathBuf]| files.iter().filter_map(|p| fs::metadata(p).ok()).map(|m| m.len()).sum::<u64>();
    let mut res = match gathered {
        Ok(res) if as_dir || (sizes(&res.files) < zipfile::MOST_BYTES && res.files.len() < zipfile::MOST_FILES) => res,
        other => {
            // Python starts over: a half-made folder would look like someone else's to it
            if as_dir {
                let _ = fs::remove_dir_all(&out);
            }
            return Err(other.err().unwrap_or("a package too large for this octavo's zip".into()));
        }
    };

    // from here on things are said, so nothing is refused
    for line in &res.report {
        println!("  {line}");
    }
    if !res.ok && res.files.is_empty() {
        return Ok(ExitCode::from(1));
    }
    let shown = out.to_string_lossy().into_owned();
    let mut slots = slot_map(&[("n", Value::from(res.files.len())), ("path", Value::String(shown.clone()))]);
    sort_paths(&mut res.files);
    let name = |p: &Path| match p.strip_prefix(&work) {
        Ok(rel) if as_replication => rel.to_string_lossy().replace('\\', "/"),
        _ => name_of(p),
    };
    let failed_check = as_replication && verify && !res.ok;
    let cannot = |e: io::Error| {
        eprintln!("{shown}: {e}");
        Ok(ExitCode::from(1))
    };
    if as_dir {
        if let Err(e) = remember(cfg, &out) {
            return cannot(e);
        }
        println!("\n{}", tr_slots("gathered {n} {n|file|files} into {path}", lang, &slots));
    } else if failed_check {
        let why = "the package did not pass --verify, so no zip was made. Fix what is above and run it again";
        println!("\n{}", tr(why, lang));
        return Ok(ExitCode::from(1));
    } else {
        let files = res.files.iter().map(|p| (p.as_path(), name(p)));
        let made = out.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| zipfile::write(&out, files));
        match made.and_then(|()| fs::metadata(&out)) {
            Ok(m) => slots.insert("size".into(), Value::String(fmt_commas(m.len() as i64))),
            Err(e) => return cannot(e),
        };
        println!("\n{}", tr_slots("packed {n} {n|file|files} into {path} ({size} bytes)", lang, &slots));
    }
    for p in &res.files {
        println!("  {}", name(p));
    }
    if failed_check {
        let why = "the package did not pass --verify. Fix what is above before sending it";
        println!("\n{}", tr(why, lang));
    } else if !res.ok {
        let why = "something is missing, clashing, or not anonymised. Fix what is above before submitting";
        println!("\n{}", tr(why, lang));
    }
    Ok(ExitCode::from(u8::from(!res.ok)))
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = argparse::given(args)?;
    if !matches!(a.value("--lang"), None | Some("en" | "ja")) {
        return Err("--lang".into());
    }
    let target = match a.value("--to").filter(|t| !t.is_empty()) {
        None => "typst",
        Some(to) => {
            if let Some(why) = unknown_target(to, i18n::language()) {
                eprintln!("{why}");
                return Ok(ExitCode::from(1));
            }
            match watch::targets(to)?[..] {
                [one] => one,
                _ => {
                    eprintln!("{}", tr("bundle packs one format at a time (--to typst, say)", i18n::language()));
                    return Ok(ExitCode::from(1));
                }
            }
        }
    };
    let cfg = load_config(a.config(), None)?;
    match make(&cfg, &a, target, i18n::language()) {
        Ok(code) => Ok(code),
        Err(Stop::Python(why)) => Err(why),
        Err(Stop::Said(why)) => {
            eprintln!("{why}");
            Ok(ExitCode::from(1))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_become_names_but_for_comments() {
        let text = "// #include \"appendix.typ\"\n#include \"a/body.typ\"\n#image(\"../x/a b.png\") image(\"y.png\")\nre-include \"z\"";
        let (flat, refs) = flatten(text).ok().unwrap();
        assert_eq!(refs, ["a/body.typ", "../x/a b.png", "y.png"]);
        assert_eq!(flat, "// #include \"appendix.typ\"\n#include \"body.typ\"\n#image(\"a b.png\") image(\"y.png\")\nre-include \"z\"");
    }

    #[test]
    fn guard_detection_ignores_declaration_and_comments() {
        let latex = backend_attrs("latex").unwrap();
        assert!(!uses_guard(latex, "\\newif\\ifanonymous\\anonymousfalse\n"));
        assert!(!uses_guard(latex, "% \\ifanonymous を使う\n"));
        assert!(uses_guard(latex, "\\newif\\ifanonymous\n\\ifanonymous\\else\\author{X}\\fi\n"));
        let typst = backend_attrs("typst").unwrap();
        assert!(!uses_guard(typst, "// #if anonymous と書く\n"));
        assert!(uses_guard(typst, "#if anonymous [A] else [B]\n"));
    }
}
