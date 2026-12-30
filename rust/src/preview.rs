//! `octavo preview-server`: resident preview server in Rust (ported from
//! `octavo/preview_server.py`, `octavo/build.py`, and the Typst backends).
//!
//! Reads one JSON request per line on stdin and writes one JSON answer per line on stdout:
//!
//! ```text
//! {"id": 1, "doc": "<name>", "to": "<target>"}
//!   -> {"id": 1, "ok": ..., "results": [...]}
//!   -> later (if a post-typeset step rewrote the .typ): {"event": "updated", "id": 1, "compiled": "<pdf>"}
//! {"quit": true} or EOF -> exit 0
//! ```
//!
//! Typst targets (`typst`, `typst-slides`, `typst-slides-handout`, `typst-notes`, `typst-poster`)
//! are built with `crate::build` and typeset in-process with `crate::typeset` (keeping one `Doc`
//! per document as `typst-server` does), after remaking any stale `figures/*.typ` and
//! `tables/*.csv` in-process. A request that cannot be answered gets an error with its reason.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, Stdout, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::thread;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fancy_regex::Regex as FancyRegex;
use serde_json::{Map, Value, json};
use typst_kit::fonts::FontStore;

use crate::argparse;
use crate::build::{self, BuildRefused, CompileInfo};
use crate::config::{self, BackendAttrs, Config, Document, py_resolve};
use crate::handmade;
use crate::i18n;
use crate::prepare::pdfpc::{self, Written};
use crate::prepare::{deck, md};
use crate::refused;
use crate::prepare::preprocess::{py_strip, py_truthy};
use crate::slidecuts::{self, CutRequest};
use crate::typeset::{self, Doc, Export, Key, Request};

/// Printed by `octavo preview-server --probe`.
pub const PROBE: &str = "octavo preview-server 1";

/// Idle time before running deferred idle jobs (seconds; matches `preview_server.IDLE`).
const IDLE_SECS: f64 = 1.5;

/// Quiet time before releasing cached Typst worlds (seconds; matches `preview_server.REST`).
const REST_SECS: u64 = 600;

/// Parse `preview-server` CLI arguments (`--config` / `-c`, matching `cli.py::with_config`).
/// Returns `None` for `--help`, unknown flags, missing option values, or positional arguments.
pub fn parse_args(args: &[String]) -> Option<Option<PathBuf>> {
    Some(argparse::of("preview-server", args)?.config().map(Path::to_path_buf))
}

// ---------------------------------------------------------------- lecture session helpers

/// Port of `octavo/build.py::empty_sessions`.
pub fn empty_sessions(doc: &Document) -> HashSet<String> {
    let Ok(text) = build::read_md(&doc.src) else {
        return HashSet::new();
    };
    let (_, parts, _) = md::sections(&text);
    parts
        .into_iter()
        .filter(|(_, _, body, _)| py_strip(&md::strip_comments(body)).is_empty())
        .map(|(key, _, _, _)| key)
        .collect()
}

/// Port of `octavo/build.py::unmarked_sessions`.
pub fn unmarked_sessions(doc: &Document, mark: &str) -> HashSet<String> {
    let Ok(text) = build::read_md(&doc.src) else {
        return HashSet::new();
    };
    let pat = format!(r"\.{}(?![\w-])", regex::escape(mark));
    let Ok(rx) = FancyRegex::new(&pat) else {
        return HashSet::new();
    };
    let (_, parts, _) = md::sections(&text);
    parts
        .into_iter()
        .filter(|(_, _, body, _)| !rx.is_match(body).unwrap_or(false))
        .map(|(key, _, _, _)| key)
        .collect()
}

/// Port of `octavo/build.py::marked_only` (returns just the mark class).
pub(crate) fn marked_only(cfg: &Config, backend: &BackendAttrs) -> Option<String> {
    let (key, mark, _) = backend.select_mark.as_ref()?;
    if cfg.values.get(key).and_then(Value::as_str) == Some("marked") {
        Some(mark.clone())
    } else {
        None
    }
}

/// Port of `octavo/build.py::clear_old_sessions`.
pub fn clear_old_sessions(cfg: &Config, doc: &Document, tgt: &str, built: &[String]) -> Vec<String> {
    let Ok(out_dir) = cfg.out_dir(tgt, Some(doc)) else {
        return Vec::new();
    };
    if !out_dir.is_dir() {
        return Vec::new();
    }
    let Some(backend) = config::backend_attrs(tgt) else {
        return Vec::new();
    };
    let others: HashSet<&str> = cfg
        .documents
        .iter()
        .map(|d| d.name.as_str())
        .filter(|&n| n != doc.name)
        .collect();
    let keep: HashSet<String> = built
        .iter()
        .map(|b| {
            let part = b.get(doc.name.len() + 1..).unwrap_or("");
            build::file_stem(backend, b, Some(part))
        })
        .collect();
    let keep_json: HashSet<&str> = built.iter().map(String::as_str).collect();

    let Ok(entries) = fs::read_dir(&out_dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    let doc_prefix = format!("{}-", doc.name);
    let mut gone = Vec::new();
    for f in paths {
        let Some(fname) = f.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let stem = fname.split('.').next().unwrap_or("");
        // Python Path.suffix: empty for dotfiles without another dot, else ".<last>"
        let suffix = py_suffix(fname);
        if !matches!(suffix, ".typ" | ".pdf" | ".tex" | ".json" | ".pdfpc") || !stem.starts_with(&doc_prefix) {
            continue;
        }
        if let Some(base) = stem.strip_suffix("-references")
            && keep.contains(base)
        {
            continue;
        }
        // the remembered cuts and the line map are named as the deck
        let is_line_sidecar = fname.ends_with(".typ.octavo-lines.json") || fname.ends_with(".octavo-cuts.json");
        let in_keep = if is_line_sidecar {
            keep.contains(stem)
        } else if suffix == ".json" {
            keep_json.contains(stem)
        } else {
            keep.contains(stem)
        };
        if in_keep
            || others.contains(stem)
            || others
                .iter()
                .any(|o| o.len() > doc.name.len() && stem.starts_with(&format!("{o}-")))
        {
            continue;
        }
        if suffix == ".pdfpc" {
            // speaker notes: one changed after Octavo wrote it stays
            if pdfpc::remove(&f) {
                gone.push(fname.to_string());
            }
            continue;
        }
        if fs::remove_file(&f).is_ok() && !is_line_sidecar {
            gone.push(fname.to_string());
        }
    }
    gone
}

/// Python `Path(name).suffix` on a file name.
fn py_suffix(name: &str) -> &str {
    let trimmed = name.trim_start_matches('.');
    match trimmed.rfind('.') {
        Some(pos) => {
            let lead = name.len() - trimmed.len();
            &name[lead + pos..]
        }
        None => "",
    }
}

// ---------------------------------------------------------------- build + compile + after_typeset

/// Options passed down through `build_and_compile_one` (matching `Ctx.build_opts`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct BuildOpts {
    pub anonymous: bool,
    pub citations: bool,
    pub offline: bool,
}

impl Default for BuildOpts {
    fn default() -> Self {
        Self {
            anonymous: false,
            citations: true,
            offline: false,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PreviewResult {
    pub(crate) doc: String,
    pub(crate) target: String,
    /// The document's appendix, built as an output of its own.
    pub(crate) appendix: bool,
    pub(crate) ok: bool,
    pub(crate) outputs: Vec<PathBuf>,
    pub(crate) compiled: Option<PathBuf>,
    pub(crate) report: Vec<String>,
    /// The preview's: where each manuscript line went (`syncmarks::positions`); not in `build --json`.
    pub(crate) lines: Option<Value>,
    /// How to typeset it, when it was not (`build` for a person says so).
    pub(crate) hint: Option<String>,
    /// What this machine lacks for it (pandoc), for the extension to offer.
    pub(crate) needs: Vec<&'static str>,
}

impl PreviewResult {
    pub(crate) fn to_json(&self) -> Value {
        let mut out = json!({
            "doc": self.doc,
            "target": self.target,
            "ok": self.ok,
            "outputs": self.outputs.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            "compiled": self.compiled.as_ref().map(|p| p.to_string_lossy().into_owned()),
            "report": self.report,
        });
        if let Some(lines) = &self.lines {
            out["lines"] = lines.clone();
        }
        out
    }
}

/// The `results` of a build or a preview, with `needs` when a tool is missing (the extension offers it).
pub(crate) fn answer(results: &[PreviewResult]) -> Value {
    let mut out = json!({"ok": results.iter().all(|r| r.ok)});
    let needs: std::collections::BTreeSet<&str> = results.iter().flat_map(|r| r.needs.iter().copied()).collect();
    if !needs.is_empty() {
        out["needs"] = json!(needs);
    }
    out["results"] = results.iter().map(PreviewResult::to_json).collect();
    out
}

/// Deferred post-typeset job scheduled via `Server.later`.
struct AfterJob {
    info: CompileInfo,
    compile_path: PathBuf,
    final_pdf: PathBuf,
    offline: bool,
    today: String,
}

pub(crate) struct PreviewState {
    pub(crate) fonts: Arc<FontStore>,
    pub(crate) docs: HashMap<Key, Doc>,
    resting: bool,
    now: Vec<(String, AfterJob)>,
    idle: Vec<(String, AfterJob)>,
    touched: Vec<Request>,
    /// Decks whose speaker notes are written once the screen was told of the final layout.
    last: Vec<(CompileInfo, PathBuf)>,
    cache: build::cache::PreviewCache,
    foreign_tables: handmade::ForeignCache,
    /// The document of the last request and the manuscript it was made from.
    built: Option<Built>,
    /// What the next words are shown from (`quick.rs`), by document and output.
    quick: HashMap<(String, String), Quick>,
    /// The pages last said to be in view, by document and output.
    near: HashMap<(String, String), (usize, usize, usize)>,
    held: Option<Held>,
    /// The pages the viewer was sent last.
    sent: Arc<Mutex<Option<crate::quick::Sent>>>,
}

/// The editor's text as it was last sent, for the next to be sent as what was typed.
struct Held {
    name: String,
    path: PathBuf,
    text: String,
    n: u64,
}

struct Built {
    name: (String, String),
    texts: Vec<(PathBuf, String)>,
}

struct Quick {
    texts: Vec<(PathBuf, String)>,
    key: Key,
    base: crate::quick::Base,
}

impl PreviewState {
    pub(crate) fn new(fonts: Arc<FontStore>) -> Self {
        Self {
            fonts,
            docs: HashMap::new(),
            resting: true,
            now: Vec::new(),
            idle: Vec::new(),
            touched: Vec::new(),
            last: Vec::new(),
            cache: build::cache::PreviewCache::new(),
            foreign_tables: HashMap::new(),
            built: None,
            quick: HashMap::new(),
            near: HashMap::new(),
            held: None,
            sent: Arc::new(Mutex::new(None)),
        }
    }

    /// What follows a layout (slides cut again, the appendix apart …), and the layout of what that changed: its lines, if
    /// it changed anything. `key`: the document that was laid out.
    fn settle(&mut self, key: &mut Option<Key>) -> Option<Option<Value>> {
        for (_, job) in std::mem::take(&mut self.now) {
            let _ = after_typeset(
                self,
                &job.info,
                &job.compile_path,
                Some(&job.final_pdf),
                true,
                job.offline,
                &job.today,
                None,
            );
        }
        let touched = std::mem::take(&mut self.touched);
        *key = touched.first().map(typeset::key_of);
        for req in touched {
            let ans = typeset::compile_in(&mut self.docs, &req, &self.fonts);
            if ans.changed {
                return Some(ans.lines);
            }
        }
        None
    }

    /// The editor's text of a request: whole (`texts`, one file, with its number `n`), or what was typed since the number
    /// `base`: `"edit": {"path", "base", "n", "at", "cut", "add"}`, in UTF-16 units as an editor counts. False if that is not the
    /// text held here: then it is to be sent whole.
    fn hold(&mut self, req: &Value) -> bool {
        if let Some(e) = req.get("edit") {
            let n = |k: &str| e.get(k).and_then(Value::as_u64);
            let (Some(name), Some(add)) = (e.get("path").and_then(Value::as_str), e.get("add").and_then(Value::as_str)) else {
                return false;
            };
            let Some(h) = self.held.as_mut().filter(|h| h.name == name && Some(h.n) == n("base")) else { return false };
            let (Some(at), Some(cut), Some(next)) = (n("at"), n("cut"), n("n")) else { return false };
            let (Some(from), Some(to)) = (utf16_at(&h.text, at as usize), utf16_at(&h.text, (at + cut) as usize)) else {
                self.held = None;
                return false;
            };
            h.text.replace_range(from..to, add);
            h.n = next;
            return true;
        }
        let mut texts = req.get("texts").and_then(Value::as_object).into_iter().flatten();
        if let (Some((name, text)), None) = (texts.next(), texts.next())
            && let (Ok(path), Some(text)) = (std::fs::canonicalize(name), text.as_str())
        {
            let n = req.get("n").and_then(Value::as_u64).unwrap_or(0);
            self.held = Some(Held { name: name.clone(), path, text: text.to_string(), n });
        }
        true
    }

    /// Keep what the next words are shown from, after a whole layout.
    fn remember(&mut self, results: &[PreviewResult], key: Option<Key>) {
        let Some(built) = self.built.take() else { return };
        let before = self.quick.remove(&built.name);
        let [one] = results else { return };
        let Some(key) = key.filter(|_| one.ok) else { return };
        let Some(doc) = self.docs.get(&key).filter(|d| d.laid().is_some()) else { return };
        if let Some(mut base) = crate::quick::Base::new(doc) {
            base.stand_as(before.as_ref().map(|b| &b.base));
            self.quick.insert(built.name, Quick { texts: built.texts, key, base });
        }
    }

    /// Get ready for the next words on the pages in view, until someone is waiting.
    fn prepare(&mut self, req: &Value, stop: &dyn Fn() -> bool) {
        let Some(name) = quick_name(req) else { return };
        let Some(near) = near_of(req).or_else(|| self.near.get(&name).copied()) else { return };
        self.near.insert(name.clone(), near);
        let Some(q) = self.quick.get_mut(&name) else { return };
        let Some(doc) = self.docs.get(&q.key) else { return };
        let Some(last) = doc.laid().filter(|l| l.pages().len() >= near.1) else { return };
        q.base.prepare(doc, last, (near.0 - 1, near.1 - 1), stop);
    }

    fn pages_as_they_are(&self, req: &Value) -> Option<Vec<typst_layout::Page>> {
        let near = near_of(req)?;
        let last = self.docs.get(&self.quick.get(&quick_name(req)?)?.key)?.laid()?;
        last.pages().get(near.0 - 1..near.1).map(<[_]>::to_vec)
    }

    /// The pages in view with the words changed since the last whole layout.
    fn pages_now(&self, req: &Value) -> Option<Vec<typst_layout::Page>> {
        let near = near_of(req)?;
        let q = self.quick.get(&quick_name(req)?)?;
        let doc = self.docs.get(&q.key)?;
        let last = doc.laid().filter(|l| l.pages().len() >= near.1)?;
        let (path, text) = self.held.as_ref().map(|h| (&h.path, &h.text))?;
        let was = &q.texts.iter().find(|(p, _)| p == path)?.1;
        let (old, new) = if text.contains('\r') {
            crate::quick::changed(was, &text.replace("\r\n", "\n"))?
        } else {
            crate::quick::changed(was, text)?
        };
        q.base.pages(doc, last, (near.0 - 1, near.1 - 1), &old, &new)
    }

    fn later(&mut self, key: String, job: AfterJob, now: bool) {
        self.idle.retain(|(k, _)| k != &key);
        if now {
            self.now.push((key, job));
        } else {
            self.idle.push((key, job));
        }
    }

    /// The work left for after the screen's update.
    fn finish(&mut self) {
        for (info, typ) in std::mem::take(&mut self.last) {
            if let Some(notes) = &info.speaker_notes {
                write_pdfpc(self, &info, &typ, notes, &mut Vec::new());
            }
        }
    }

    fn rest(&mut self) {
        self.docs.clear();
        self.cache.clear();
        self.foreign_tables.clear();
        self.quick.clear();
        comemo::evict(0);
        self.resting = true;
    }
}

/// Port of `octavo/build.py::compile_failure`.
pub fn compile_failure(output: &str, limit: usize) -> String {
    let trimmed = py_strip(output);
    let lines: Vec<&str> = trimmed.split('\n').collect();
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut in_block = false;
    for &line in &lines {
        if line.starts_with("error:") {
            blocks.push(vec![line]);
            in_block = true;
        } else if line.starts_with("warning:") {
            in_block = false;
        } else if in_block
            && let Some(cur) = blocks.last_mut()
        {
            cur.push(line);
        }
    }
    if blocks.is_empty() {
        let kept: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| !l.starts_with("warning: unknown font family"))
            .collect();
        let src = if kept.is_empty() { &lines } else { &kept };
        let start = src.len().saturating_sub(limit);
        return src[start..].join("\n");
    }
    let out: String = blocks
        .into_iter()
        .map(|b| {
            let joined = b.join("\n");
            joined.trim_end_matches(|c: char| c.is_whitespace()).to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let out_lines: Vec<&str> = out.split('\n').collect();
    let take = out_lines.len().min(limit * 2);
    out_lines[..take].join("\n")
}

/// Port of `TypstBackend.compiled_pdf`.
fn compiled_pdf(info: &CompileInfo, path: &Path) -> PathBuf {
    if path.file_name().and_then(|n| n.to_str()) == Some("main.typ")
        && info.appendix
        && info.appendix_apart
    {
        return path.with_file_name("appendix.pdf");
    }
    path.with_extension("pdf")
}

/// Port of `TypstBackend.watch_output`.
fn watch_output(info: &CompileInfo, path: &Path) -> PathBuf {
    let pdf = compiled_pdf(info, path);
    if info.is_handout
        && !info.appendix
        && info.has_inline_appendix
        && info.cfg.values.get("appendix_separate").is_some_and(py_truthy)
        && info
            .cfg
            .values
            .get("appendix_after_references")
            .is_some_and(py_truthy)
    {
        let stem = pdf
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        return pdf.with_file_name(format!("{stem}.preview.pdf"));
    }
    pdf
}

/// Port of `TypstBackend.compile_main`.
fn compile_main(info: &CompileInfo) -> Option<PathBuf> {
    let main = info.out_dir.join("main.typ");
    main.is_file().then_some(main)
}

/// Port of `TypstBackend.next_step` / `TypstNotesBackend.next_step`.
fn next_step(info: &CompileInfo) -> String {
    if info.backend_name == "typst-notes" {
        return build::tr_text(
            "octavo build {name} --to typst-notes --compile (it typesets the slides first and lays the notes under them)",
            &[("name", json!(info.doc_name))],
        );
    }
    if info.standalone {
        format!(
            "cd {} && typst compile --root {} {}",
            info.out_dir.display(),
            info.root_arg,
            info.out_name
        )
    } else {
        format!(
            "cd {} && typst compile --root {} main.typ   {}",
            info.out_dir.display(),
            info.root_arg,
            build::tr_text(
                "({name} lives beside the manuscript)",
                &[("name", json!("main.typ"))],
            )
        )
    }
}

/// `Backend.build_hint`: for a paper, Octavo's own command, which needs no Typst installed.
fn build_hint(info: &CompileInfo) -> String {
    if info.standalone || info.backend_name == "typst-notes" {
        next_step(info)
    } else {
        format!("octavo build {} --to {} --compile", info.doc_name, info.backend_name)
    }
}

/// Port of `TypstBackend.compile` (pure command builder for `typst`, `typst-slides`, `typst-slides-handout`).
fn typst_compile_cmd(info: &CompileInfo, path: &Path) -> Vec<String> {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name == "main.typ" && info.appendix && info.appendix_apart {
        vec![
            "typst".into(),
            "compile".into(),
            "--root".into(),
            info.root_arg.clone(),
            "--input".into(),
            "octavo-part=appendix".into(),
            name,
            "appendix.pdf".into(),
        ]
    } else {
        vec![
            "typst".into(),
            "compile".into(),
            "--root".into(),
            info.root_arg.clone(),
            name,
        ]
    }
}

/// Port of `preview_server.py::typst_request`.
fn build_typst_request(cmd: &[String], cwd: &Path, pdf: &Path) -> Result<Request, BuildRefused> {
    let cwd_res = py_resolve(cwd).map_err(|_| BuildRefused("resolve cwd"))?;
    let mut root = cwd_res.clone();
    let mut inputs: HashMap<String, String> = HashMap::new();
    let mut files: Vec<&str> = Vec::new();
    let args = cmd.get(2..).unwrap_or(&[]);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--root" && i + 1 < args.len() {
            root = py_resolve(&cwd_res.join(&args[i + 1]))
                .map_err(|_| BuildRefused("resolve root"))?;
            i += 2;
        } else if a == "--input" && i + 1 < args.len() {
            let (k, v) = args[i + 1].split_once('=').unwrap_or((&args[i + 1], ""));
            inputs.insert(k.to_string(), v.to_string());
            i += 2;
        } else {
            files.push(a);
            i += 1;
        }
    }
    let first = files.first().ok_or(BuildRefused("missing main file in cmd"))?;
    let main = py_resolve(&cwd_res.join(first)).map_err(|_| BuildRefused("resolve main"))?;
    let pdf_res = py_resolve(pdf).map_err(|_| BuildRefused("resolve pdf"))?;
    Ok(Request {
        root,
        main,
        pdf: Some(pdf_res),
        inputs,
        cwd: Some(cwd_res),
        ..Default::default()
    })
}

/// Format `notes.json` with Python's `json.dumps({"count": ..., "pages": [...]}) + "\n"` spacing.
fn format_notes_json(count: Option<i64>, pages: &[i64]) -> String {
    let count_str = match count {
        Some(n) => n.to_string(),
        None => "null".to_string(),
    };
    let pages_str = pages
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{{\"count\": {count_str}, \"pages\": [{pages_str}]}}\n")
}

/// Port of `TypstNotesBackend.compile`: synchronously builds & compiles the slides deck,
/// queries `<octavo-deck-end>` and `<octavo-note-at>`, writes `<doc>.notes.json`, and returns
/// the compile command for the script `.typ` (or an error string on failure).
fn compile_notes_prereq(
    state: &mut PreviewState,
    info: &CompileInfo,
    path: &Path,
    opts: BuildOpts,
    report: &mut Vec<String>,
    today: &str,
) -> Result<Result<Vec<String>, String>, BuildRefused> {
    // Synchronously build & compile typst-slides (as TypstNotesBackend.compile holds build.COMPILER = None)
    let r = build_and_compile_one(
        state,
        &info.cfg,
        &info.doc,
        "typst-slides",
        false,
        true,
        false,
        opts,
        today,
    )?;

    let slides_attrs = config::backend_attrs("typst-slides")
        .ok_or(BuildRefused("missing typst-slides attrs"))?;
    let slides_stem = build::file_stem(slides_attrs, &info.doc_name, info.doc.part.as_deref());
    let deck_pdf = info
        .cfg
        .out_dir("typst-slides", Some(&info.doc))
        .map_err(|_| BuildRefused("typst-slides out_dir failed"))?
        .join(format!("{slides_stem}.pdf"));

    if !r.ok || !deck_pdf.is_file() {
        let start = r.report.len().saturating_sub(12);
        let tail = r.report[start..].join("\n");
        return Ok(Err(format!(
            "{}\n{tail}",
            build::tr_text(
                "the slides could not be typeset, so the script has no pictures:",
                &[],
            )
        )));
    }

    let deck_typ = deck_pdf.with_extension("typ");
    let deck_dir = deck_typ
        .parent()
        .ok_or(BuildRefused("deck_typ has no parent"))?;
    let deck_dir_res = py_resolve(deck_dir).map_err(|_| BuildRefused("resolve deck_dir"))?;
    let deck_root = py_resolve(&deck_dir_res.join(&info.root_arg))
        .map_err(|_| BuildRefused("resolve deck root"))?;
    let deck_main = py_resolve(&deck_typ).map_err(|_| BuildRefused("resolve deck_typ"))?;

    let req = Request {
        root: deck_root,
        main: deck_main,
        pdf: None,
        cwd: Some(deck_dir_res),
        marks: vec!["octavo-deck-end".into(), "octavo-note-at".into()],
        ..Default::default()
    };
    let ans = typeset::compile_in(&mut state.docs, &req, &state.fonts);
    if !ans.ok {
        let trimmed = ans.output.trim();
        let tail: String = trimmed
            .chars()
            .rev()
            .take(800)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return Ok(Err(format!(
            "{}\n{tail}",
            build::tr_text(
                "could not read where the notes are in the slides (typst eval needs Typst 0.15):",
                &[],
            )
        )));
    }

    let marks = ans.marks.unwrap_or_default();
    let count = marks
        .get("octavo-deck-end")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|x| x.get("page"))
        .and_then(Value::as_i64);
    let mut pairs: Vec<(usize, i64)> = Vec::new();
    let mut max_idx: Option<usize> = None;
    for item in marks
        .get("octavo-note-at")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(v), Some(page)) = (
            item.get("value").and_then(Value::as_u64),
            item.get("page").and_then(Value::as_i64),
        ) {
            let idx = v as usize;
            max_idx = Some(max_idx.map_or(idx, |m| m.max(idx)));
            pairs.push((idx, page));
        }
    }
    let mut pages = vec![0i64; max_idx.map_or(0, |m| m + 1)];
    for (idx, page) in pairs {
        if idx < pages.len() {
            pages[idx] = page;
        }
    }
    let notes_path = info.out_dir.join(format!("{}.notes.json", info.doc_name));
    let _ = fs::write(&notes_path, format_notes_json(count, &pages));

    let n_val = match count {
        Some(n) => json!(n),
        None => Value::Null,
    };
    report.push(build::tr_tagged(
        "script",
        "{n} {n|slide|slides} from {deck}",
        &[("n", n_val), ("deck", json!(info.cfg.rel(&deck_pdf)))],
    ));
    Ok(Ok(typst_compile_cmd(info, path)))
}

/// Port of `octavo/build.py::_build_one` (build + compile / schedule after-typeset).
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_and_compile_one(
    state: &mut PreviewState,
    base_cfg: &Config,
    doc: &Document,
    target: &str,
    appendix: bool,
    do_compile: bool,
    preview_mode: bool,
    opts: BuildOpts,
    today: &str,
) -> Result<PreviewResult, BuildRefused> {
    let started = Instant::now();
    let prep = build::build_typst_doc(
        base_cfg,
        doc,
        target,
        appendix,
        opts.anonymous,
        opts.citations,
        opts.offline,
        today,
        preview_mode,
        Some(&mut state.cache),
    )?;
    let mut res = PreviewResult {
        doc: doc.name.clone(),
        target: target.to_string(),
        appendix,
        ok: prep.ok,
        outputs: prep.outputs,
        compiled: None,
        lines: None,
        hint: None,
        needs: prep.needs,
        report: prep.report,
    };
    if res.ok && !do_compile {
        res.hint = match &prep.latex {
            Some(l) => Some(l.next_step()),
            None => prep.info.as_ref().map(build_hint),
        };
    }
    if !res.ok || !do_compile {
        return Ok(res);
    }
    if let Some(latex) = &prep.latex {
        (res.ok, res.compiled) = latex.compile(&mut res.report);
        return Ok(res);
    }
    let Some(mut info) = prep.info else {
        return Ok(res);
    };

    let mut compile_path = info.out_path.clone();
    let mut cmd: Option<Vec<String>> = if info.backend_name == "typst-notes" {
        match compile_notes_prereq(state, &info, &compile_path, opts, &mut res.report, today)? {
            Ok(c) => Some(c),
            Err(err) => {
                res.ok = false;
                res.report.push(format!(
                    "{} {}\n{err}",
                    build::tag("typeset"),
                    build::tr_text("failed:", &[])
                ));
                return Ok(res);
            }
        }
    } else {
        Some(typst_compile_cmd(&info, &compile_path))
    };

    if cmd.is_some() && !info.standalone {
        if let Some(main) = compile_main(&info) {
            compile_path = main;
            cmd = Some(typst_compile_cmd(&info, &compile_path));
        } else {
            cmd = None;
            res.report.push(build::tr_tagged(
                "typeset",
                "this is the main.* arrangement, so --compile does not typeset it ({next})",
                &[("next", json!(next_step(&info)))],
            ));
        }
    }

    let Some(cmd) = cmd else {
        return Ok(res);
    };

    let write_error_linemaps = |info: &mut CompileInfo, typst_output: &str| {
        build::write_line_map_from_info(info);
        if !info.standalone && info.doc.appendix.is_some() {
            let sibling_name = if info.appendix { "body.typ" } else { "appendix.typ" };
            if typst_output.contains(sibling_name) {
                build::write_line_map_for_sibling(
                    base_cfg,
                    doc,
                    target,
                    !info.appendix,
                    opts.anonymous,
                    opts.citations,
                    opts.offline,
                    today,
                    preview_mode,
                );
            }
        }
    };

    if preview_mode {
        let watch_pdf = watch_output(&info, &compile_path);
        let mut req = build_typst_request(&cmd, &info.out_dir, &watch_pdf)?;
        req.lines = true;
        if !info.appendix
            && let Ok(text) = state.cache.read_md_arc(&doc.src)
        {
            // a session's deck: its own lines only (other sessions have headings with the same words)
            let part = doc.part.as_ref().and_then(|p| {
                let spans = crate::prepare::md::section_spans(&text);
                spans.into_iter().find(|s| s.0 == *p).map(|s| (s.2, s.3))
            });
            let (from, to) = part.unwrap_or((1, usize::MAX));
            req.headings = crate::syncmarks::headings(&text, from, to);
        }
        state.resting = false;
        let text_done = Instant::now();
        let ans = typeset::compile_in(&mut state.docs, &req, &state.fonts);
        if std::env::var_os("OCTAVO_PREVIEW_TIMES").is_some() {
            // どこに時間がかかったか（調べるときだけ）: 文の処理と、Typst の組版
            eprintln!(
                "octavo preview times: text {:.1} ms, typeset {:.1} ms",
                (text_done - started).as_secs_f64() * 1000.0,
                text_done.elapsed().as_secs_f64() * 1000.0
            );
        }
        res.lines = ans.lines.clone();
        state.touched.push(req);
        res.report.push(format!("{} {}", build::tag("typeset"), cmd.join(" ")));
        if !ans.ok {
            write_error_linemaps(&mut info, &ans.output);
            res.ok = false;
            res.report.push(format!(
                "{} {}\n{}",
                build::tag("typeset"),
                build::tr_text("failed:", &[]),
                compile_failure(&ans.output, 25)
            ));
        } else {
            info.linemap = None;
            res.compiled = watch_pdf.exists().then_some(watch_pdf);
            let final_pdf = compiled_pdf(&info, &compile_path);
            let key = compile_path.to_string_lossy().into_owned();
            // in_memory is always true in Rust, so every after-typeset job runs with now = true
            state.later(
                key,
                AfterJob {
                    info,
                    compile_path,
                    final_pdf,
                    offline: opts.offline,
                    today: today.to_string(),
                },
                true,
            );
        }
    } else {
        // Synchronous `_typeset`
        res.report.push(format!("{} {}", build::tag("typeset"), cmd.join(" ")));
        let final_pdf = compiled_pdf(&info, &compile_path);
        let req = build_typst_request(&cmd, &info.out_dir, &final_pdf)?;
        state.resting = false;
        let ans = typeset::compile_in(&mut state.docs, &req, &state.fonts);
        if !ans.ok {
            write_error_linemaps(&mut info, &ans.output);
            res.ok = false;
            res.report.push(format!(
                "{} {}\n{}",
                build::tag("typeset"),
                build::tr_text("failed:", &[]),
                compile_failure(&ans.output, 25)
            ));
            return Ok(res);
        }
        info.linemap = None;
        res.compiled = final_pdf.exists().then_some(final_pdf.clone());
        let shown = res
            .compiled
            .as_deref()
            .unwrap_or(&info.out_dir)
            .display()
            .to_string();
        res.report.push(build::tr_tagged(
            "typeset",
            "made {path}",
            &[("path", json!(shown))],
        ));
        after_typeset(
            state,
            &info,
            &compile_path,
            Some(&final_pdf),
            false,
            opts.offline,
            today,
            Some(&mut res),
        )?;
    }

    Ok(res)
}

/// Port of `TypstBackend.after_compile` -> `split_appendix`.
pub(crate) fn split_appendix(
    state: &mut PreviewState,
    cfg: &Config,
    doc: &Document,
    has_inline_appendix: bool,
    root: &Path,
    typ: &Path,
    report: &mut Vec<String>,
) {
    let pdf = typ.with_extension("pdf");
    let dest = typ.with_file_name(format!("{}-appendix.pdf", doc.name));
    let own = doc.appendix.is_none();
    let sep = cfg
        .values
        .get("appendix_separate")
        .is_some_and(py_truthy);
    let after_refs = cfg
        .values
        .get("appendix_after_references")
        .is_some_and(py_truthy);
    if !(has_inline_appendix && sep && after_refs) {
        if own {
            let _ = fs::remove_file(&dest);
        }
        return;
    }

    let Ok(typ_res) = py_resolve(typ) else { return };
    let Ok(dir_res) = py_resolve(typ.parent().unwrap_or(typ)) else { return };
    let req = Request {
        root: root.to_path_buf(),
        main: typ_res.clone(),
        pdf: None,
        cwd: Some(dir_res.clone()),
        marks: vec!["octavo-appendix-page".into(), "octavo-end".into()],
        ..Default::default()
    };
    let ans = typeset::compile_in(&mut state.docs, &req, &state.fonts);
    if !ans.ok {
        report.push(format!(
            "{} {}\n{}",
            build::tag("appendix"),
            build::tr_text("typst failed:", &[]),
            compile_failure(&ans.output, 15)
        ));
        return;
    }
    let marks = ans.marks.unwrap_or_default();
    let first = marks
        .get("octavo-appendix-page")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|m| m.get("value"))
        .and_then(|v| v.get("page"))
        .and_then(Value::as_u64);
    let last = marks
        .get("octavo-end")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|m| m.get("value"))
        .and_then(|v| v.get("page"))
        .and_then(Value::as_u64);
    let (Some(first), Some(last)) = (first, last) else {
        report.push(build::tr_tagged(
            "appendix",
            "could not find where the appendix starts, so it stays in the same PDF (a templates/typst/crossref.typ of your own may need updating)",
            &[],
        ));
        return;
    };
    if first <= 1 || first > last {
        return;
    }
    let Ok(dest_res) = py_resolve(&dest) else { return };
    let Ok(pdf_res) = py_resolve(&pdf) else { return };
    let export_req = Request {
        root: root.to_path_buf(),
        main: typ_res,
        pdf: None,
        cwd: Some(dir_res),
        exports: vec![
            Export {
                from: first as usize,
                to: last as usize,
                pdf: dest_res,
                ranges: Vec::new(),
            },
            Export {
                from: 1,
                to: (first - 1) as usize,
                pdf: pdf_res,
                ranges: Vec::new(),
            },
        ],
        ..Default::default()
    };
    let exp_ans = typeset::compile_in(&mut state.docs, &export_req, &state.fonts);
    if !exp_ans.ok {
        report.push(format!(
            "{} {}\n{}",
            build::tag("appendix"),
            build::tr_text("typst failed:", &[]),
            exp_ans.output
        ));
        return;
    }
    report.push(build::tr_tagged(
        "appendix",
        "the appendix is a PDF of its own: {path}",
        &[("path", json!(dest.display().to_string()))],
    ));
}

/// Port of `TypstSlidesBackend.after_compile`.
fn slides_after_compile(
    state: &mut PreviewState,
    info: &CompileInfo,
    typ: &Path,
    preview_mode: bool,
    report: &mut Vec<String>,
) {
    let cont = if info.lang == "ja" {
        "（続き）"
    } else {
        " (cont.)"
    };
    let Ok(typ_res) = py_resolve(typ) else { return };
    let cut_req = CutRequest {
        typ: typ_res.clone(),
        root: info.root_path.clone(),
        cont: cont.to_string(),
        pre: info.precut.clone(),
        compile_after: !preview_mode,
    };
    let Ok(out) = slidecuts::run_cuts(&cut_req, &state.fonts, &mut state.docs) else {
        return;
    };
    for title in &out.done {
        report.push(build::tr_tagged(
            "slides",
            "the slide \"{title}\" did not fit, so it goes on over a slide titled \"{title}{cont}\" (add a \\newslide to choose where it breaks)",
            &[("title", json!(title)), ("cont", json!(cont))],
        ));
    }
    let left = match out.left {
        Some(l) => l,
        None => {
            let req = Request {
                root: info.root_path.clone(),
                main: typ_res,
                pdf: None,
                marks: vec!["octavo-slide-start".into(), "octavo-deck-end".into()],
                ..Default::default()
            };
            let ans = typeset::compile_in(&mut state.docs, &req, &state.fonts);
            if ans.ok {
                slidecuts::overflowing_from_marks(&ans.marks.unwrap_or_default())
            } else {
                Vec::new()
            }
        }
    };
    for (title, page, pages) in left {
        let line = if !title.is_empty() {
            build::tr_tagged(
                "slides",
                "the slide \"{title}\" (page {page}) did not fit and runs over {n} pages — split it with \\newslide, or shorten it",
                &[
                    ("title", json!(title)),
                    ("page", json!(page)),
                    ("n", json!(pages)),
                ],
            )
        } else {
            build::tr_tagged(
                "slides",
                "the untitled slide on page {page} did not fit and runs over {n} pages — split it with \\newslide, or shorten it",
                &[("page", json!(page)), ("n", json!(pages))],
            )
        };
        report.push(line);
    }
}

/// Port of `octavo/build.py::write_pdfpc`: the speaker notes beside the deck's PDF, on the pages
/// of the finished layout.
fn write_pdfpc(
    state: &mut PreviewState,
    info: &CompileInfo,
    typ: &Path,
    notes: &[String],
    report: &mut Vec<String>,
) {
    let mut at = Vec::new();
    if notes.iter().any(|n| !n.is_empty()) {
        let Ok(typ_res) = py_resolve(typ) else { return };
        let req = Request {
            root: info.root_path.clone(),
            main: typ_res,
            pdf: None,
            marks: vec!["octavo-note-at".into()],
            ..Default::default()
        };
        let ans = typeset::compile_in(&mut state.docs, &req, &state.fonts);
        if !ans.ok {
            return;
        }
        let marks = ans.marks.unwrap_or_default();
        for m in marks.get("octavo-note-at").and_then(Value::as_array).into_iter().flatten() {
            if let (Some(i), Some(page)) = (m["value"].as_u64(), m["page"].as_u64()) {
                at.push((i as usize, page));
            }
        }
    }
    let (path, text) = match pdfpc::write(&typ.with_extension("pdf"), notes, &at) {
        Ok(Written::Wrote(p)) => (p, "speaker notes for presenter programs: {path}"),
        Ok(Written::Kept(p)) => (
            p,
            "{path} was changed after Octavo wrote it, so it is left as it is (delete it and build again to get the notes of the manuscript)",
        ),
        Ok(Written::None) | Err(_) => return,
    };
    report.push(build::tr_tagged("notes", text, &[("path", json!(info.cfg.rel(&path)))]));
}

/// Port of `TypstPosterBackend.after_compile`.
fn poster_after_compile(
    state: &mut PreviewState,
    info: &CompileInfo,
    typ: &Path,
    report: &mut Vec<String>,
) {
    let Ok(typ_res) = py_resolve(typ) else { return };
    let Ok(dir_res) = py_resolve(&info.out_dir) else { return };
    let req = Request {
        root: info.root_path.clone(),
        main: typ_res,
        pdf: None,
        cwd: Some(dir_res),
        marks: vec!["octavo-overflow".into()],
        ..Default::default()
    };
    let ans = typeset::compile_in(&mut state.docs, &req, &state.fonts);
    if !ans.ok {
        return;
    }
    let marks = ans.marks.unwrap_or_default();
    for item in marks
        .get("octavo-overflow")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(o) = item.get("value").and_then(Value::as_object) else {
            continue;
        };
        let name = o
            .get("name")
            .filter(|v| py_truthy(v))
            .map(crate::prepare::preprocess::py_str)
            .unwrap_or_else(|| "?".to_string());
        let over = o
            .get("over")
            .and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
            })
            .unwrap_or(0.0);
        let mm = build::poster::format_overflow_mm(over);
        report.push(build::tr_tagged(
            "poster",
            "the cell {name} overflows by about {mm} mm — shorten it, make the cell bigger (span=, rows=, poster_rows) or the text smaller",
            &[("name", json!(name)), ("mm", json!(mm))],
        ));
    }
}

/// Port of `octavo/build.py::reference_sheet`.
fn build_reference_sheet(
    state: &mut PreviewState,
    info: &CompileInfo,
    deck_path: &Path,
    offline: bool,
    today: &str,
) -> Result<Option<PreviewResult>, BuildRefused> {
    let deck_stem = deck_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = format!("{deck_stem}-references");
    let Some(parent) = deck_path.parent().map(Path::to_path_buf) else {
        return Ok(None);
    };

    let sheet_req = json!({
        "stage": "sheet",
        "lang": info.lang,
        "reference_section_title": info.cfg.values.get("reference_section_title").cloned().unwrap_or(Value::Null),
        "title": info.meta_title.clone().unwrap_or(Value::Null),
        "keys": info.sheet_keys,
        "nocite": info.nocite_block,
    });
    let sheet_ans = deck::deck(&sheet_req);
    let Some(md_text) = sheet_ans.get("text").and_then(Value::as_str) else {
        return Ok(None);
    };

    let src = parent.join(format!("{stem}.md"));
    if fs::write(&src, md_text).is_err() {
        return Ok(None);
    }

    let mut meta = Map::new();
    if let Some(lang) = info.doc.meta.get("lang")
        && py_truthy(lang)
    {
        meta.insert("lang".to_string(), lang.clone());
    }
    let sheet_typ = parent.join(format!("{stem}.typ"));
    let sheet_doc = Document {
        name: stem,
        src: src.clone(),
        profile: "handout".to_string(),
        targets: vec!["typst".to_string()],
        appendix: None,
        out: Some(parent),
        meta,
        sessions: false,
        part: None,
        config_targets: Vec::new(),
        derived: false,
        translation_of: None,
        lang: None,
    };

    let sheet_opts = BuildOpts {
        anonymous: false,
        citations: true,
        offline,
    };
    let res = build_and_compile_one(
        state,
        &info.cfg,
        &sheet_doc,
        "typst",
        false,
        true,
        false,
        sheet_opts,
        today,
    );
    let _ = fs::remove_file(&src);
    crate::linemap::remove_sidecar(&sheet_typ);
    res.map(Some)
}

/// Port of `octavo/build.py::_after_typeset`.
#[allow(clippy::too_many_arguments)]
fn after_typeset(
    state: &mut PreviewState,
    info: &CompileInfo,
    compile_path: &Path,
    final_pdf: Option<&Path>,
    preview_mode: bool,
    offline: bool,
    today: &str,
    mut res: Option<&mut PreviewResult>,
) -> Result<(), BuildRefused> {
    let mut dummy_report = Vec::new();
    let report = match res.as_deref_mut() {
        Some(r) => &mut r.report,
        None => &mut dummy_report,
    };

    match info.backend_name {
        "typst" => {
            if info.is_handout && !info.appendix {
                let (doc, root) = (&info.doc, &info.root_path);
                split_appendix(state, &info.cfg, doc, info.has_inline_appendix, root, compile_path, report);
            }
        }
        "typst-slides" | "typst-slides-handout" => {
            slides_after_compile(state, info, compile_path, preview_mode, report);
        }
        "typst-poster" => {
            poster_after_compile(state, info, compile_path, report);
        }
        _ => {}
    }

    if let Some(notes) = &info.speaker_notes {
        if preview_mode && notes.iter().any(|n| !n.is_empty()) {
            // reading the pages lays the deck out: done now, the server would no longer see that
            // splitting a slide changed it, and the screen would keep the old pages
            state.last.push((info.clone(), compile_path.to_path_buf()));
        } else {
            write_pdfpc(state, info, compile_path, notes, report);
        }
    }

    if info.makes_reference_sheet
        && (info.bib_mode == "sheet" || info.bib_mode == "both")
        && info.cites
        && info.use_citeproc
    {
        if let Some(sheet) = build_reference_sheet(state, info, compile_path, offline, today)?
            && let Some(r) = res.as_deref_mut()
        {
            let typeset_tag = build::tag("typeset");
            let stopped_tag = build::tag("stopped");
            for line in sheet.report {
                if line.starts_with(&typeset_tag) || line.starts_with(&stopped_tag) {
                    r.report.push(line);
                }
            }
            if let Some(c) = sheet.compiled {
                r.outputs.push(c);
            } else if !sheet.ok {
                r.ok = false;
            }
        }
    } else if info.makes_reference_sheet {
        let stem = compile_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        for ext in [".pdf", ".typ", ".typ.octavo-lines.json"] {
            let _ = fs::remove_file(compile_path.with_file_name(format!("{stem}-references{ext}")));
        }
    }

    let compiled: Option<PathBuf> = final_pdf
        .map(Path::to_path_buf)
        .or_else(|| res.as_deref().and_then(|r| r.compiled.clone()));
    if let Some(compiled) = compiled
        && compiled.exists()
        && !info.standalone
        && let Some(parent) = info.out_dir.parent()
    {
        let named_file = if info.appendix {
            format!("{}-appendix.pdf", info.doc.name)
        } else {
            format!("{}.pdf", info.doc.name)
        };
        let named = parent.join(named_file);
        if fs::copy(&compiled, &named).is_ok()
            && let Some(r) = res
        {
            r.outputs.push(named);
        }
    }
    Ok(())
}

/// Port of `octavo/build.py::run` for one document and one target.
fn run_one_target(
    state: &mut PreviewState,
    base_cfg: &Config,
    doc: &Document,
    target: &str,
    today: &str,
) -> Result<Vec<PreviewResult>, BuildRefused> {
    let timing = std::env::var_os("OCTAVO_PREVIEW_TIMES").is_some();
    let t_target0 = timing.then(Instant::now);
    let backend = config::backend_attrs(target).ok_or(BuildRefused("unknown backend"))?;
    let parts = if backend.is_slides && doc.sessions && doc.part.is_none() {
        Some(
            base_cfg
                .parts(doc)
                .map_err(|_| BuildRefused("config::parts failed"))?,
        )
    } else {
        None
    };
    let t_parts = timing.then(Instant::now);
    let with_appendix = doc.appendix.is_some() && doc.profile == "paper";
    let mut results = Vec::new();

    if let Some(parts) = parts
        && backend.is_slides
    {
        if parts.is_empty() {
            let src_name = doc
                .src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            results.push(PreviewResult {
                doc: doc.name.clone(),
                target: target.to_string(),
                appendix: false,
                ok: false,
                outputs: Vec::new(),
                compiled: None,
                lines: None,
                hint: None,
                needs: Vec::new(),
                report: vec![build::tr_tagged(
                    "stopped",
                    "{file} has no `#` headings, so the slides cannot be split by session",
                    &[("file", json!(src_name))],
                )],
            });
        }
        let empty = empty_sessions(doc);
        let doc_cfg = base_cfg
            .for_document(doc)
            .map_err(|_| BuildRefused("for_document refused"))?;
        let sel_mark = marked_only(&doc_cfg, backend);
        let unmarked = sel_mark
            .as_deref()
            .map(|m| unmarked_sessions(doc, m))
            .unwrap_or_default();
        let mut built = Vec::new();

        for part in parts {
            let key = part.part.as_deref().unwrap_or("");
            if unmarked.contains(key) && !empty.contains(key) {
                let mark = sel_mark.as_deref().unwrap_or("");
                results.push(PreviewResult {
                    doc: part.name.clone(),
                    target: target.to_string(),
                    appendix: false,
                    ok: true,
                    outputs: Vec::new(),
                    compiled: None,
                    lines: None,
                    hint: None,
                    needs: Vec::new(),
                    report: vec![build::tr_tagged(
                        "split",
                        "session {key} has nothing marked .{mark}, so it gets no slides",
                        &[("key", json!(key)), ("mark", json!(mark))],
                    )],
                });
                continue;
            }
            if empty.contains(key) {
                results.push(PreviewResult {
                    doc: part.name.clone(),
                    target: target.to_string(),
                    appendix: false,
                    ok: true,
                    outputs: Vec::new(),
                    compiled: None,
                    lines: None,
                    hint: None,
                    needs: Vec::new(),
                    report: vec![build::tr_tagged(
                        "split",
                        "session {key} has nothing in it yet, so it gets no slides",
                        &[("key", json!(key))],
                    )],
                });
                continue;
            }
            built.push(part.name.clone());
            results.push(build_and_compile_one(
                state,
                base_cfg,
                &part,
                target,
                false,
                true,
                true,
                BuildOpts::default(),
                today,
            )?);
        }

        let gone = clear_old_sessions(base_cfg, doc, target, &built);
        if !gone.is_empty()
            && let Some(last) = results.last_mut()
        {
            last.report.push(build::tr_tagged(
                "split",
                "removed {n} old session {n|file|files} that no longer match the notes: {files}",
                &[("n", json!(gone.len())), ("files", json!(gone.join(", ")))],
            ));
        }
        return Ok(results);
    }

    let defer = if with_appendix && doc.profile == "paper" {
        let doc_cfg = base_cfg
            .for_document(doc)
            .map_err(|_| BuildRefused("for_document refused"))?;
        !build::appendix_apart(&doc_cfg, doc, backend)
    } else {
        false
    };
    if let (Some(t0), Some(tp)) = (t_target0, t_parts) {
        let now = Instant::now();
        eprintln!(
            "octavo target times: parts {:.2} ms, for_doc {:.2} ms",
            (tp - t0).as_secs_f64() * 1000.0,
            (now - tp).as_secs_f64() * 1000.0,
        );
    }

    results.push(build_and_compile_one(
        state,
        base_cfg,
        doc,
        target,
        false,
        !defer,
        true,
        BuildOpts::default(),
        today,
    )?);
    if with_appendix {
        results.push(build_and_compile_one(
            state,
            base_cfg,
            doc,
            target,
            true,
            true,
            true,
            BuildOpts::default(),
            today,
        )?);
    }
    Ok(results)
}

fn write_line(out: &Arc<Mutex<Stdout>>, line: &str) {
    let mut guard = out.lock().unwrap();
    let _ = writeln!(guard, "{line}");
    let _ = guard.flush();
}

fn send_json(out: &Arc<Mutex<Stdout>>, val: &Value) {
    if let Ok(line) = serde_json::to_string(val) {
        write_line(out, &line);
    }
}

// ---------------------------------------------------------------- main server loop

enum InboxMsg {
    Request(Value),
    Quit,
}

enum NativeOutcome {
    Answered(Vec<PreviewResult>),
    /// What stands in place of the preview (a failing figure or table, wrong settings).
    Error(String),
    /// Not done, and why, in short.
    Refused(&'static str),
}

/// Answer one request.
fn try_native(
    state: &mut PreviewState,
    config_path: Option<&Path>,
    req: &Value,
) -> NativeOutcome {
    state.cache.begin_request();
    config::take_said();
    let res = try_native_inner(state, config_path, req);
    state.cache.end_request();
    match (res, config::take_said()) {
        // the settings are wrong: shown in place of the preview
        (NativeOutcome::Refused(_), Some(why)) => NativeOutcome::Error(why),
        (res, _) => res,
    }
}

fn try_native_inner(
    state: &mut PreviewState,
    config_path: Option<&Path>,
    req: &Value,
) -> NativeOutcome {
    let timing = std::env::var_os("OCTAVO_PREVIEW_TIMES").is_some();
    let t0 = timing.then(Instant::now);
    let Some(doc_name) = req.get("doc").and_then(Value::as_str) else {
        return NativeOutcome::Refused("no document in the request");
    };
    let Some(target) = req.get("to").and_then(Value::as_str) else {
        return NativeOutcome::Refused("no output in the request");
    };
    let Ok(base_cfg) = state.cache.load_config(config_path) else {
        return NativeOutcome::Refused("the settings cannot be read");
    };
    let t_cfg = timing.then(Instant::now);
    if let Err(err) = handmade::run_for_preview(
        &base_cfg,
        &state.fonts,
        i18n::language(),
        &mut state.foreign_tables,
    ) {
        return NativeOutcome::Error(err);
    }
    let t_stale = timing.then(Instant::now);
    let Ok(doc) = state.cache.document(&base_cfg, doc_name) else {
        return match crate::confedit::document(&base_cfg, doc_name, i18n::language()) {
            Ok(_) => NativeOutcome::Refused("the document cannot be read"),
            Err(why) => NativeOutcome::Error(why),
        };
    };
    let t_doc = timing.then(Instant::now);
    if let (Some(t0), Some(t_cfg), Some(t_stale), Some(t_doc)) = (t0, t_cfg, t_stale, t_doc) {
        eprintln!(
            "octavo req times: cfg_load {:.2} ms, stale {:.2} ms, doc_lookup {:.2} ms",
            (t_cfg - t0).as_secs_f64() * 1000.0,
            (t_stale - t_cfg).as_secs_f64() * 1000.0,
            (t_doc - t_stale).as_secs_f64() * 1000.0,
        );
    }
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let saved_now = state.now.len();
    let saved_touched = state.touched.len();
    match run_one_target(state, &base_cfg, &doc, target, &today) {
        Ok(results) => {
            let mut texts = Vec::new();
            for p in [Some(&doc.src), doc.appendix.as_ref()].into_iter().flatten() {
                if let (Ok(full), Ok(text)) = (std::fs::canonicalize(p), state.cache.read_md_arc(p)) {
                    texts.push((full, text.replace("\r\n", "\n")));
                }
            }
            state.built = Some(Built { name: (doc_name.to_string(), target.to_string()), texts });
            NativeOutcome::Answered(results)
        }
        Err(BuildRefused(why)) => {
            state.now.truncate(saved_now);
            state.touched.truncate(saved_touched);
            NativeOutcome::Refused(why)
        }
    }
}

/// `(document, output)` of a request.
fn quick_name(req: &Value) -> Option<(String, String)> {
    let word = |k: &str| req.get(k).and_then(Value::as_str).map(str::to_string);
    Some((word("doc")?, word("to")?))
}

/// `(from, to, pages)` of a request's `near`, from 1.
fn near_of(req: &Value) -> Option<(usize, usize, usize)> {
    let near = req.get("near")?;
    let n = |k: &str| near.get(k).and_then(Value::as_u64).map(|n| n as usize);
    let (from, to, pages) = (n("from")?, n("to")?, n("pages")?);
    (from >= 1 && from <= to && to <= pages).then_some((from, to, pages))
}

/// Where pages go: the request, what the viewer has already (`known`, a `seq`), and what was sent last.
struct Viewer {
    out: Arc<Mutex<Stdout>>,
    rid: Value,
    near: (usize, usize, usize),
    known: u64,
    sent: Arc<Mutex<Option<crate::quick::Sent>>>,
}

impl Viewer {
    fn show(&self, pdf: Vec<u8>, pages: Vec<typst_layout::Page>) {
        let (from, _, count) = self.near;
        let mut said = crate::quick::news(&mut self.sent.lock().unwrap(), self.known, from - 1, pdf, pages);
        said.as_object_mut().unwrap().extend([
            ("event".to_string(), json!("pages")),
            ("id".to_string(), self.rid.clone()),
            ("from".to_string(), json!(from)),
            ("pages".to_string(), json!(count)),
        ]);
        send_json(&self.out, &said);
    }
}

/// `{"near": {"from": 12, "to": 13, "pages": 67}, "known": 5}`: these pages (from 1) first, in an event before the answer:
/// `{"event": "pages", "id", "from", "pages", "seq", "size", "packed": <a PDF of them, deflated, base64>}`; for a viewer that has
/// the one with seq 5, `packed` is what that did not have, with `base`, `parts` and `bands` (`quick::news`).
fn first_pages(viewer: Option<Viewer>) -> Option<typeset::First> {
    let viewer = viewer?;
    Some(typeset::First {
        from: viewer.near.0,
        to: viewer.near.1,
        pages: viewer.near.2,
        send: Box::new(move |pdf, pages| viewer.show(pdf, pages)),
    })
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = c.iter().fold(0u32, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - c.len()));
        for k in 0..4 {
            out.push(if k <= c.len() { SIGNS[(n >> (18 - 6 * k)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Where in `text` its UTF-16 unit `at` begins.
fn utf16_at(text: &str, at: usize) -> Option<usize> {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= at {
            return (units == at).then_some(i);
        }
        units += c.len_utf16();
    }
    (units == at).then_some(text.len())
}

/// Run something small on one processor: Typst shares its work out, and those asleep since the last key take longer to wake than
/// it takes to do.
fn alone<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    static ONE: LazyLock<Option<rayon::ThreadPool>> =
        LazyLock::new(|| rayon::ThreadPoolBuilder::new().num_threads(1).build().ok());
    match ONE.as_ref() {
        Some(pool) => pool.install(work),
        None => work(),
    }
}

fn unsaved_texts(req: &Value) -> Vec<(PathBuf, String)> {
    let Some(texts) = req.get("texts").and_then(Value::as_object) else {
        return Vec::new();
    };
    texts
        .iter()
        .filter_map(|(p, t)| Some((std::fs::canonicalize(p).ok()?, t.as_str()?.to_string())))
        .collect()
}

/// Run `octavo preview-server`.
pub fn serve(config_path: Option<PathBuf>) -> ExitCode {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let (tx, rx) = mpsc::channel::<InboxMsg>();
    // requests read and not begun yet
    let waiting = Arc::new(AtomicUsize::new(0));
    let arrived = Arc::clone(&waiting);

    let reader_out = Arc::clone(&out);
    thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(trimmed) {
                Ok(val) => {
                    arrived.fetch_add(1, Ordering::Relaxed);
                    if tx.send(InboxMsg::Request(val)).is_err() {
                        return;
                    }
                }
                Err(_) => {
                    let snippet: String = trimmed.chars().take(200).collect();
                    send_json(
                        &reader_out,
                        &json!({"ok": false, "error": format!("not JSON: {snippet}")}),
                    );
                }
            }
        }
        let _ = tx.send(InboxMsg::Quit);
    });

    let fonts = Arc::new(typeset::fonts());
    let mut state = PreviewState::new(fonts);
    let mut last_busy = Instant::now();

    loop {
        let msg = match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(m) => m,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !state.resting
                    && state.idle.is_empty()
                    && last_busy.elapsed() >= Duration::from_secs(REST_SECS)
                {
                    state.rest();
                }
                if !state.idle.is_empty()
                    && last_busy.elapsed() >= Duration::from_secs_f64(IDLE_SECS)
                {
                    let (_, job) = state.idle.remove(0);
                    let _ = after_typeset(
                        &mut state,
                        &job.info,
                        &job.compile_path,
                        Some(&job.final_pdf),
                        true,
                        job.offline,
                        &job.today,
                        None,
                    );
                    state.finish();
                    last_busy = Instant::now();
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };

        let InboxMsg::Request(req) = msg else { break };
        waiting.fetch_sub(1, Ordering::Relaxed);
        let someone = || waiting.load(Ordering::Relaxed) > 0;
        if req.get("quit").is_some_and(py_truthy) {
            break;
        }

        let timing = std::env::var_os("OCTAVO_PREVIEW_TIMES").is_some();
        let req_start = timing.then(Instant::now);
        let rid = req.get("id").cloned().unwrap_or(Value::Null);
        let viewer = near_of(&req).map(|near| Viewer {
            out: Arc::clone(&out),
            rid: rid.clone(),
            near,
            known: req.get("known").and_then(Value::as_u64).unwrap_or(0),
            sent: Arc::clone(&state.sent),
        });
        // {"quick": true, "texts" or "edit", "near"}: the pages in view alone, if only words changed; says at once whether they were made
        if req.get("quick").is_some_and(py_truthy) {
            let typed = req.get("edit").is_some() || req.get("texts").and_then(Value::as_object).is_some_and(|t| !t.is_empty());
            let held = state.hold(&req);
            // no text: these pages came into view; get ready, and send them as they are, for the next to differ from
            let pages = if typed {
                if held { alone(|| state.pages_now(&req)) } else { None }
            } else {
                state.prepare(&req, &someone);
                state.pages_as_they_are(&req)
            };
            let made = pages.and_then(|p| Some((alone(|| crate::quick::made_of(&p))?, p))).zip(viewer);
            let mut said = json!({"id": rid, "quick": made.is_some()});
            if !held {
                said["held"] = json!(false);
            }
            if let Some(((pdf, pages), viewer)) = made {
                viewer.show(pdf, pages);
            }
            send_json(&out, &said);
            if let Some(t) = req_start {
                eprintln!("octavo quick times: {:.2} ms, made {}", t.elapsed().as_secs_f64() * 1000.0, said["quick"]);
            }
            state.prepare(&req, &someone);
            last_busy = Instant::now();
            continue;
        }
        state.hold(&req);
        state.touched.clear();
        state.built = None;

        // the text of the editor before it is saved: {"texts": {path: text}}
        let texts = unsaved_texts(&req);
        let draft = !texts.is_empty();
        build::set_unsaved(texts);
        typeset::set_first(first_pages(viewer));
        // {"yields": true}: stops for a newer request ("dropped": true in the answer)
        if req.get("yields").is_some_and(py_truthy) {
            let waiting = Arc::clone(&waiting);
            typeset::set_waiting(Some(Box::new(move || waiting.load(Ordering::Relaxed) > 0)));
        }
        let outcome = try_native(&mut state, config_path.as_deref(), &req);
        let dropped = typeset::gave_way();
        typeset::set_waiting(None);
        match outcome {
            _ if dropped => {
                state.now.clear();
                state.touched.clear();
                state.last.clear();
                send_json(&out, &json!({"id": rid, "ok": false, "results": [], "draft": false, "dropped": true}));
            }
            NativeOutcome::Answered(mut results) => {
                // {"settled": true}: the screen has these words already (`quick`), so slides are cut again before the
                // answer, not shown uncut for a moment
                let settled = req.get("settled").is_some_and(py_truthy);
                let mut key = None;
                if settled && let Some(lines) = state.settle(&mut key) {
                    for r in results.iter_mut().filter(|r| r.compiled.is_some()) {
                        r.lines = lines.clone();
                    }
                }
                let t_before_send = timing.then(Instant::now);
                let mut said = json!({"id": rid});
                if draft {
                    said["draft"] = json!(true);
                }
                said.as_object_mut().unwrap().extend(answer(&results).as_object().unwrap().clone());
                send_json(&out, &said);
                if let (Some(rs), Some(bs)) = (req_start, t_before_send) {
                    let now = Instant::now();
                    eprintln!(
                        "octavo serve times: total {:.2} ms (send {:.2} ms)",
                        (now - rs).as_secs_f64() * 1000.0,
                        (now - bs).as_secs_f64() * 1000.0,
                    );
                }
                if !settled && let Some(lines) = state.settle(&mut key) {
                    for compiled in results.iter().filter_map(|r| r.compiled.as_ref()) {
                        send_json(
                            &out,
                            &json!({
                                "event": "updated",
                                "id": rid,
                                "compiled": compiled.to_string_lossy(),
                                "lines": lines,
                            }),
                        );
                    }
                }
                state.finish();
                state.remember(&results, key);
                state.prepare(&req, &someone);
            }
            NativeOutcome::Error(err) => {
                send_json(
                    &out,
                    &json!({"id": rid, "ok": false, "results": [], "error": err}),
                );
            }
            // half-written text: the editor asks again once it is saved
            NativeOutcome::Refused(_) if draft => {
                send_json(&out, &json!({"id": rid, "ok": false, "results": [], "draft": false}));
            }
            NativeOutcome::Refused(why) => {
                let err = refused::why("preview", why);
                send_json(&out, &json!({"id": rid, "ok": false, "results": [], "error": err}));
            }
        }

        last_busy = Instant::now();
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_args_matches_with_config() {
        assert_eq!(parse_args(&v(&[])), Some(None));
        assert_eq!(
            parse_args(&v(&["--config", "octavo.toml"])),
            Some(Some(PathBuf::from("octavo.toml")))
        );
        assert_eq!(
            parse_args(&v(&["-c", "dir"])),
            Some(Some(PathBuf::from("dir")))
        );
        assert_eq!(
            parse_args(&v(&["--config=sub/octavo.toml"])),
            Some(Some(PathBuf::from("sub/octavo.toml")))
        );
        assert_eq!(
            parse_args(&v(&["-cdir"])),
            Some(Some(PathBuf::from("dir")))
        );
        assert_eq!(parse_args(&v(&["--config"])), None);
        assert_eq!(parse_args(&v(&["--help"])), None);
        assert_eq!(parse_args(&v(&["extra"])), None);
    }

    #[test]
    fn compile_failure_prioritizes_errors_and_strips_font_warnings() {
        let with_err = "warning: unknown font family\nerror: bad var\n  ┌─ a.typ:1:1\nwarning: tail\n";
        assert_eq!(compile_failure(with_err, 25), "error: bad var\n  ┌─ a.typ:1:1");

        let only_warn = "warning: unknown font family: Hiragino\nline 1\nline 2\n";
        assert_eq!(compile_failure(only_warn, 25), "line 1\nline 2");
    }

    #[test]
    fn notes_json_matches_python_spacing() {
        assert_eq!(
            format_notes_json(Some(12), &[1, 3, 7]),
            "{\"count\": 12, \"pages\": [1, 3, 7]}\n"
        );
        assert_eq!(
            format_notes_json(None, &[]),
            "{\"count\": null, \"pages\": []}\n"
        );
    }

    #[test]
    fn py_suffix_matches_pathlib() {
        assert_eq!(py_suffix("foo.typ"), ".typ");
        assert_eq!(py_suffix("foo.notes.json"), ".json");
        assert_eq!(py_suffix(".hidden"), "");
        assert_eq!(py_suffix(".hidden.json"), ".json");
        assert_eq!(py_suffix("noext"), "");
    }

    #[test]
    fn empty_unmarked_and_clear_old_sessions() {
        let dir = std::env::temp_dir().join(format!("octavo-sess-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("docs/lec")).unwrap();
        fs::create_dir_all(dir.join("build/slides")).unwrap();
        fs::write(
            dir.join("octavo.toml"),
            "lang = \"en\"\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/lec/lec.md"),
            "---\ntitle: Lec\noutputs: [pdf, slides]\n---\n\n\
             # Session One {#s1}\n\nHello {.on-slides}\n\n\
             # Session Two {#s2}\n\n<!-- only comment -->\n\n\
             # Session Three {#s3}\n\nNo mark here.\n",
        )
        .unwrap();

        let cfg = config::load(Some(&dir.join("octavo.toml"))).unwrap();
        let doc = cfg.document("lec").unwrap();
        let empty = empty_sessions(&doc);
        assert_eq!(empty, HashSet::from(["s2".to_string()]));
        let unmarked = unmarked_sessions(&doc, "on-slides");
        assert_eq!(unmarked, HashSet::from(["s2".to_string(), "s3".to_string()]));

        // Simulate old & current files in build/slides
        let sdir = dir.join("build/slides");
        fs::write(sdir.join("lec-slides-s1.pdf"), b"%PDF").unwrap();
        fs::write(sdir.join("lec-slides-s1-references.pdf"), b"%PDF").unwrap();
        fs::write(sdir.join("lec-slides-old.pdf"), b"%PDF").unwrap();
        fs::write(sdir.join("lec-old.notes.json"), b"{}").unwrap();
        fs::write(sdir.join("lec-s1.notes.json"), b"{}").unwrap();
        fs::write(sdir.join("lec-slides-s1.octavo-cuts.json"), b"{}").unwrap();

        let gone = clear_old_sessions(&cfg, &doc, "typst-slides", &["lec-s1".to_string()]);
        assert_eq!(gone, vec!["lec-old.notes.json", "lec-slides-old.pdf"]);
        assert!(sdir.join("lec-slides-s1.pdf").is_file());
        assert!(sdir.join("lec-slides-s1-references.pdf").is_file());
        assert!(sdir.join("lec-s1.notes.json").is_file());
        assert!(sdir.join("lec-slides-s1.octavo-cuts.json").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn in_process_typeset_notes_and_inline_appendix() {
        let dir = std::env::temp_dir().join(format!("octavo-inproc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("docs/deck")).unwrap();
        fs::create_dir_all(dir.join("docs/note")).unwrap();
        fs::write(
            dir.join("octavo.toml"),
            "lang = \"en\"\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/deck/deck.md"),
            "---\ntitle: Talk\noutputs: [slides, script]\n---\n\n\
             # First\n\nSlide text.\n\n::: notes\nSpeaker note here.\n:::\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/note/note.md"),
            "---\ntitle: Handout\noutputs: [pdf]\n---\n\n\
             # Intro\n\nMain body.\n\n# Extra {.appendix}\n\nAppendix body.\n",
        )
        .unwrap();

        let cfg = config::load(Some(&dir.join("octavo.toml"))).unwrap();
        let mut store = FontStore::new();
        store.extend(crate::fontget::embedded());
        let mut state = PreviewState::new(Arc::new(store));

        // 1. Speaker script (typst-notes): builds slides + writes notes.json + compiles script
        let deck_doc = cfg.document("deck").unwrap();
        let res = run_one_target(&mut state, &cfg, &deck_doc, "typst-notes", "2026-01-01").unwrap();
        assert_eq!(res.len(), 1);
        assert!(res[0].ok, "report: {:?}", res[0].report);
        assert!(res[0].compiled.as_ref().is_some_and(|p| p.is_file()));
        assert!(dir.join("build/script/deck.notes.json").is_file());
        assert!(dir.join("build/slides/deck.pdf").is_file());

        // 2. Handout with inline appendix: preview.pdf first, then split_appendix writes pdf + appendix.pdf
        state.now.clear();
        let note_doc = cfg.document("note").unwrap();
        let res = run_one_target(&mut state, &cfg, &note_doc, "typst", "2026-01-01").unwrap();
        assert_eq!(res.len(), 1);
        assert!(res[0].ok, "report: {:?}", res[0].report);
        let compiled = res[0].compiled.as_ref().unwrap();
        assert!(compiled.ends_with("note.preview.pdf"));
        assert!(compiled.is_file());
        for (_, job) in std::mem::take(&mut state.now) {
            let _ = after_typeset(
                &mut state,
                &job.info,
                &job.compile_path,
                Some(&job.final_pdf),
                true,
                job.offline,
                &job.today,
                None,
            );
        }
        assert!(dir.join("build/pdf/note.pdf").is_file());
        assert!(dir.join("build/pdf/note-appendix.pdf").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compile_failure_as_python() {
        use crate::prepare::cases::{check, s};
        check("build.compile_failure", |r| {
            let limit = r["args"]
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(25) as usize;
            serde_json::json!(compile_failure(s(r, "output"), limit))
        });
    }
}
