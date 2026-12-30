//! `octavo typst-server`: Typst kept running, for the preview.
//!
//! The preview (`octavo preview-server`, Python for now) writes the `.typ` files and asks this
//! process to typeset them, one JSON line per request on standard input, one JSON line per answer
//! on standard output:
//!
//! ```text
//! {"id": 1, "root": "/abs/root", "main": "/abs/out/x.typ", "pdf": "/abs/out/x.pdf",
//!  "inputs": {"octavo-part": "appendix"}, "cwd": "/abs/out"}
//!   -> {"id": 1, "ok": true, "changed": true, "output": "<diagnostics>", "pages": 66, "seconds": 0.07}
//! {"rest": true}  -> forget everything (memory back); the next request starts afresh
//! {"quit": true}, or the end of input -> stop
//! ```
//!
//! It is `typst compile --root <root> [--input k=v] <main> <pdf>` with the same fonts (TYPST_FONT_PATHS,
//! the system's, Typst's own), packages (the local data and cache folders) and diagnostics as the
//! Typst CLI of the same version, but it keeps what it has read and laid out, so a small change is
//! typeset again in a fraction of the time. If none of the files the last run read has changed and
//! the PDF is there, it does nothing and says `"changed": false`.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use serde::{Deserialize, Serialize};
use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Dict, Duration, IntoValue};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_kit::datetime::Time;
use typst_kit::diagnostics::{DiagnosticFormat, DiagnosticWorld, termcolor};
use typst_kit::files::{FsRoot, SystemFiles};
use typst_kit::fonts::FontStore;
use typst_kit::packages::{FsPackages, SystemPackages, UniversePackages};
use typst_layout::PagedDocument;

/// Worlds kept at once (one per document and part being previewed).
const MAX_WORLDS: usize = 4;

#[derive(Deserialize, Debug, Default)]
pub struct Request {
    #[serde(default)]
    pub id: serde_json::Value,
    #[serde(default)]
    pub root: PathBuf,
    #[serde(default)]
    pub main: PathBuf,
    /// Where the PDF goes; none = only laid out (to read marks from).
    #[serde(default)]
    pub pdf: Option<PathBuf>,
    #[serde(default)]
    pub inputs: HashMap<String, String>,
    /// Paths in the diagnostics are written relative to this (the CLI's working folder).
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    /// Typeset even if nothing changed.
    #[serde(default)]
    pub force: bool,
    /// Labels whose `metadata` to report: each as `{"value": …, "page": n}`, in the document's
    /// order (`typst eval 'query(<label>).map(it => (value: it.value, page: it.location().page()))'`).
    #[serde(default)]
    pub marks: Vec<String>,
    /// Report where each manuscript line marked by `syncmarks::insert` went (`lines`).
    #[serde(default)]
    pub lines: bool,
    /// With `lines`: the manuscript's headings (`syncmarks::headings`), to be given their places too.
    #[serde(default)]
    pub headings: Vec<(usize, String)>,
    /// Pages written to PDFs of their own (`typst compile --pages`), after `pdf`.
    #[serde(default)]
    pub exports: Vec<Export>,
    /// Pixels per inch when `pdf` names a `.png` (`typst compile --format png --ppi N`).
    #[serde(default)]
    pub ppi: Option<f32>,
    /// Split the slides of a deck that run over (`slidecuts.rs`) instead of typesetting.
    #[serde(default)]
    pub cuts: Option<crate::slidecuts::CutRequest>,
    /// Put the remembered cuts into a deck's text not written yet (`slidecuts.rs`).
    #[serde(default)]
    pub precut: Option<crate::slidecuts::PrecutRequest>,
    /// Another command's request answered here, as `octavo <run>` would answer it on stdin
    /// (`prepare`, `deck`): the resident process saves a start and the regexes' compilation.
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub request: Option<serde_json::Value>,
    #[serde(default)]
    pub rest: bool,
    #[serde(default)]
    pub quit: bool,
}

/// Pages `from`..=`to` (counted from 1) of the document, written to `pdf`.
#[derive(Deserialize, Debug, Clone)]
pub struct Export {
    #[serde(default)]
    pub from: usize,
    #[serde(default)]
    pub to: usize,
    pub pdf: PathBuf,
    /// Several page ranges instead of `from`..=`to` (`typst compile --pages 1-2,12-19`).
    #[serde(default)]
    pub ranges: Vec<(usize, usize)>,
}

pub type Marks = serde_json::Map<String, serde_json::Value>;

#[derive(Serialize, Debug)]
pub struct Answer {
    pub id: serde_json::Value,
    pub ok: bool,
    pub changed: bool,
    pub output: String,
    pub pages: usize,
    pub seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marks: Option<Marks>,
    /// `[[line, page, y], …]` (`syncmarks::positions`), when asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<serde_json::Value>,
}

/// A downloader that does not download: packages come from the local folders only (the Typst CLI
/// puts what it downloads there; `octavo build` runs it).
struct NoDownloads;

impl typst_kit::downloader::Downloader for NoDownloads {
    fn stream(
        &self,
        _key: &dyn std::any::Any,
        url: &str,
    ) -> std::io::Result<(Option<usize>, Box<dyn std::io::Read>)> {
        Err(std::io::Error::other(format!(
            "the preview does not download Typst packages ({url}); `octavo build` once fetches it"
        )))
    }
}

/// What one file looked like when it was read: to tell whether it changed since.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Stamp {
    modified: Option<SystemTime>,
    len: Option<u64>,
}

impl Stamp {
    fn of(path: &Path) -> Self {
        match std::fs::metadata(path) {
            Ok(m) => Stamp { modified: m.modified().ok(), len: Some(m.len()) },
            Err(_) => Stamp { modified: None, len: None },
        }
    }
}

/// One file: what was read, while the file on disk is as `stamp` says.
struct Slot {
    path: Option<PathBuf>,
    stamp: Stamp,
    /// Parsed source and raw bytes, if read since the file last changed.
    source: Option<FileResult<Source>>,
    bytes: Option<FileResult<Bytes>>,
    /// The last parsed source, kept to be edited in place when the file changes (Typst then
    /// lays out again only what the edit touches).
    stale: Option<Source>,
}

/// One document being previewed.
pub struct Doc {
    main: FileId,
    cwd: PathBuf,
    library: LazyHash<Library>,
    fonts: Arc<FontStore>,
    files: SystemFiles,
    time: Time,
    slots: Mutex<HashMap<FileId, Slot>>,
    /// The last run's answer (ok, diagnostics) and, if it succeeded, the document laid out.
    last: Option<(bool, String)>,
    laid: Option<PagedDocument>,
    /// PDFs written from `laid` (a request for another PDF of the same document writes it
    /// without laying out again).
    written: std::collections::HashSet<PathBuf>,
    used: Instant,
    /// Text laid out in place of the main file's (a deck measured before it is written).
    overlay: Mutex<Option<String>>,
}

fn library(inputs: &HashMap<String, String>) -> LazyHash<Library> {
    let mut dict = Dict::new();
    let mut keys: Vec<_> = inputs.keys().collect();
    keys.sort();
    for k in keys {
        dict.insert(k.as_str().into(), inputs[k].as_str().into_value());
    }
    LazyHash::new(Library::builder().with_inputs(dict).build())
}

impl Doc {
    pub fn new(req: &Request, fonts: Arc<FontStore>) -> Result<Self, String> {
        let rel = req.main.strip_prefix(&req.root).map_err(|_| {
            format!("{} is not inside the root {}", req.main.display(), req.root.display())
        })?;
        let rel = rel.to_string_lossy().replace('\\', "/");
        let vpath = VirtualPath::new(&rel).map_err(|e| format!("{rel}: {e:?}"))?;
        let packages = SystemPackages::from_parts(
            FsPackages::system_data(),
            FsPackages::system_cache(),
            UniversePackages::new(NoDownloads),
        );
        Ok(Doc {
            main: RootedPath::new(VirtualRoot::Project, vpath).intern(),
            cwd: req.cwd.clone().unwrap_or_else(|| req.main.parent().unwrap_or(&req.root).into()),
            library: library(&req.inputs),
            fonts,
            files: SystemFiles::new(FsRoot::new(req.root.clone()), packages),
            time: Time::system(),
            slots: Mutex::new(HashMap::new()),
            last: None,
            laid: None,
            written: Default::default(),
            used: Instant::now(),
            overlay: Mutex::new(None),
        })
    }

    /// Has any file the last run read changed (or appeared, or gone)?
    fn changed(&self) -> bool {
        let slots = self.slots.lock().unwrap();
        slots.is_empty()
            || slots.values().any(|s| s.path.as_ref().is_some_and(|p| Stamp::of(p) != s.stamp))
    }

    /// The slot of a file; what was read is dropped if the file changed on disk.
    fn slot<'a>(&self, slots: &'a mut HashMap<FileId, Slot>, id: FileId) -> &'a mut Slot {
        let path = self.files.resolve(id).ok();
        let stamp = path.as_deref().map_or(Stamp { modified: None, len: None }, Stamp::of);
        let slot = slots.entry(id).or_insert_with(|| Slot {
            path: None,
            stamp: Stamp { modified: None, len: None },
            source: None,
            bytes: None,
            stale: None,
        });
        if slot.path != path || slot.stamp != stamp {
            slot.path = path;
            slot.stamp = stamp;
            slot.source = None;
            slot.bytes = None;
        }
        slot
    }

    fn load(&self, id: FileId) -> FileResult<Bytes> {
        let path = self.files.resolve(id)?;
        let f = |e| FileError::from_io(e, &path);
        if std::fs::metadata(&path).map_err(f)?.is_dir() {
            return Err(FileError::IsDirectory);
        }
        std::fs::read(&path).map(Bytes::new).map_err(f)
    }

    pub fn compile(&mut self, req: &Request) -> Answer {
        let start = Instant::now();
        self.used = start;
        // a PDF gone from disk (or never written) is written again from the layout kept
        if let Some(pdf) = &req.pdf
            && !pdf.is_file()
        {
            self.written.remove(pdf);
        }
        let fresh = req.force || self.last.is_none() || self.changed();
        if fresh {
            self.lay_out(req);
        }
        let (mut ok, mut output) = self.last.clone().unwrap_or_default();
        let mut marks = None;
        let mut lines = None;
        if let (Some(doc), Some(pdf)) = (&self.laid, &req.pdf)
            && !self.written.contains(pdf)
        {
            match write_out(doc, pdf, req.ppi) {
                Ok(()) => {
                    self.written.insert(pdf.clone());
                }
                Err(e) => {
                    ok = false;
                    output += &e;
                }
            }
        }
        if let Some(doc) = &self.laid {
            if !req.marks.is_empty() {
                marks = Some(marks_of(doc, &req.marks));
            }
            if req.lines {
                let t = Instant::now();
                let mut found = crate::syncmarks::positions(&*self, doc);
                crate::syncmarks::place_headings(doc, &req.headings, &mut found);
                if std::env::var_os("OCTAVO_PREVIEW_TIMES").is_some() {
                    eprintln!("octavo typeset times: lines {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
                }
                lines = Some(serde_json::json!(
                    found
                        .iter()
                        .map(|&(l, p, y)| serde_json::json!([l, p, (y * 10000.0).round() / 10000.0]))
                        .collect::<Vec<_>>()
                ));
            }
            for e in &req.exports {
                // the file now holds some pages only
                self.written.remove(&e.pdf);
                if let Err(e) = export(doc, e) {
                    ok = false;
                    output += &e;
                }
            }
        }
        Answer {
            id: req.id.clone(),
            ok,
            changed: fresh,
            output,
            pages: self.laid.as_ref().map_or(0, |d| d.pages().len()),
            seconds: start.elapsed().as_secs_f64(),
            marks,
            lines,
        }
    }

    /// The last layout, if it is what the files say.
    pub fn laid(&self) -> Option<&PagedDocument> {
        self.laid.as_ref()
    }

    /// Lay `text` out in place of the main file (nothing written) and read the marks of
    /// `labels`; None if it does not typeset. What is on disk is laid out again next time.
    pub fn measure(&mut self, req: &Request, text: &str, labels: &[&str]) -> Option<Marks> {
        *self.overlay.lock().unwrap() = Some(text.to_string());
        let probe = Request {
            root: req.root.clone(),
            main: req.main.clone(),
            inputs: req.inputs.clone(),
            force: true,
            marks: labels.iter().map(|l| l.to_string()).collect(),
            ..Default::default()
        };
        let a = self.compile(&probe);
        *self.overlay.lock().unwrap() = None;
        self.last = None;
        self.laid = None;
        if let Some(slot) = self.slots.lock().unwrap().get_mut(&self.main) {
            slot.source = None;
        }
        if a.ok { a.marks } else { None }
    }

    /// Lay the document out again and write `req.pdf`; the answer goes in `last`.
    fn lay_out(&mut self, req: &Request) {
        self.time.reset();
        let last = self.laid.take();
        self.written.clear();
        let timing = std::env::var_os("OCTAVO_PREVIEW_TIMES").is_some();
        let t0 = Instant::now();
        // not while a deck is measured (slidecuts.rs)
        let shown = req.pdf.is_some();
        let kept = last.clone();
        let result = crate::relayout::compile(&*self, last, &|doc, last| if shown { send_first(doc, Some(last)) }, &|| shown && give_way());
        let t1 = Instant::now();
        // the next key was pressed: what is on the screen stays, and what was read is laid out next time
        let Some(result) = result.filter(|_| !(shown && give_way())) else {
            self.laid = kept;
            self.last = None;
            GAVE_WAY.store(true, Ordering::Relaxed);
            return;
        };
        let mut diags: Vec<SourceDiagnostic> = Vec::new();
        let mut tail = String::new();
        match result.output {
            Ok(doc) => match &req.pdf {
                None => self.laid = Some(doc),
                Some(pdf) => match first_then_bytes(&doc, pdf, req.ppi) {
                    Ok(bytes) => match write_timed(timing, t0, t1, pdf, &bytes) {
                        Ok(()) => {
                            self.written.insert(pdf.clone());
                            self.laid = Some(doc);
                        }
                        Err(e) => tail = format!("error: could not write {}: {e}\n", pdf.display()),
                    },
                    // shown as the CLI shows them (with the place in the source)
                    Err(OutError::Diags(errors)) => diags.extend(errors.iter().cloned()),
                    Err(OutError::Text(e)) => tail = e,
                },
            },
            Err(errors) => diags.extend(errors.iter().cloned()),
        }
        // the CLI prints errors first, then warnings
        diags.extend(result.warnings.iter().cloned());
        let text = render(self, &diags) + &tail;
        comemo::evict(10);
        self.last = Some((self.laid.is_some(), text));
    }
}

/// The pages on the screen, wanted before the whole PDF is made (the preview server's `near`): a long handout takes
/// longer to write and to send than to lay out. For the next document laid out for a PDF, once; only if it still has
/// those pages.
pub struct First {
    pub from: usize,
    pub to: usize,
    pub pages: usize,
    pub send: SendPages,
}

type SendPages = Box<dyn Fn(Vec<u8>, Vec<typst_layout::Page>) + Send>;

static FIRST: Mutex<Option<First>> = Mutex::new(None);

pub fn set_first(first: Option<First>) {
    *FIRST.lock().unwrap() = first;
}

/// Is something newer waiting, so that a whole layout is to stop? Asked only once the pages in view were sent (or none
/// were wanted): someone who never pauses still sees every step.
pub type Waiting = Box<dyn Fn() -> bool + Send>;

static WAITING: Mutex<Option<Waiting>> = Mutex::new(None);
static GAVE_WAY: AtomicBool = AtomicBool::new(false);

pub fn set_waiting(waiting: Option<Waiting>) {
    GAVE_WAY.store(false, Ordering::Relaxed);
    *WAITING.lock().unwrap() = waiting;
}

/// Did the last request stop for a newer one?
pub fn gave_way() -> bool {
    GAVE_WAY.load(Ordering::Relaxed)
}

fn give_way() -> bool {
    FIRST.lock().unwrap().is_none() && WAITING.lock().unwrap().as_ref().is_some_and(|w| w())
}

/// `asked`: the layout its numbers come from, if it is not the final one; not sent while something on those pages has none.
fn send_first(doc: &PagedDocument, asked: Option<&PagedDocument>) {
    let mut held = FIRST.lock().unwrap();
    let Some(f) = held.take_if(|f| {
        let mut seen = doc.pages().iter().take(f.to).skip(f.from.saturating_sub(1));
        doc.pages().len() >= f.to && asked.is_none_or(|last| seen.all(|p| crate::quick::known(&p.frame, last)))
    }) else { return };
    drop(held);
    let (Some(from), Some(to)) = (NonZeroUsize::new(f.from), NonZeroUsize::new(f.to.min(f.pages))) else { return };
    if from > to {
        return;
    }
    let options = typst_pdf::PdfOptions {
        timestamp: now(),
        page_ranges: Some(typst::layout::PageRanges::new(vec![Some(from)..=Some(to)])),
        tagged: false,
        ..Default::default()
    };
    if let Ok(bytes) = typst_pdf::pdf(doc, &options) {
        (f.send)(crate::quick::loose(&bytes).unwrap_or(bytes), doc.pages()[from.get() - 1..to.get()].to_vec());
    }
}

fn first_then_bytes(doc: &PagedDocument, path: &Path, ppi: Option<f32>) -> Result<Vec<u8>, OutError> {
    send_first(doc, None);
    out_bytes(doc, path, ppi)
}

/// The whole document as a PDF.
fn write_out(doc: &PagedDocument, path: &Path, ppi: Option<f32>) -> Result<(), String> {
    let bytes = out_bytes(doc, path, ppi).map_err(|e| match e {
        OutError::Diags(errs) => pdf_errors(&errs),
        OutError::Text(t) => t,
    })?;
    write_whole(path, &bytes).map_err(|e| format!("error: could not write {}: {e}\n", path.display()))
}

enum OutError {
    Diags(typst::ecow::EcoVec<SourceDiagnostic>),
    Text(String),
}

/// The file's bytes: a PDF, or for a `.png` the one page as the CLI renders it
/// (`--format png --ppi N`, 144 by default).
fn out_bytes(doc: &PagedDocument, path: &Path, ppi: Option<f32>) -> Result<Vec<u8>, OutError> {
    let png = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if !png {
        return pdf_bytes(doc, path).map_err(OutError::Diags);
    }
    if doc.pages().len() != 1 {
        return Err(OutError::Text(
            "error: cannot export multiple images without a page number template ({p}, {0p})\n"
                .to_string(),
        ));
    }
    let opts = typst_render::RenderOptions { pixel_per_pt: (f64::from(ppi.unwrap_or(144.0)) / 72.0).into(), ..Default::default() };
    typst_render::render(&doc.pages()[0], &opts)
        .encode_png()
        .map_err(|e| OutError::Text(format!("error: could not encode the PNG: {e}\n")))
}

fn pdf_bytes(doc: &PagedDocument, path: &Path) -> typst::diag::SourceResult<Vec<u8>> {
    // `<name>.preview.pdf` is only ever looked at in the preview, which has no use for the tags (the structure read
    // aloud): without them a long handout is 40% smaller to send. What people get keeps them.
    let tagged = !path.to_string_lossy().ends_with(".preview.pdf");
    typst_pdf::pdf(doc, &typst_pdf::PdfOptions { timestamp: now(), tagged, ..Default::default() })
}

fn pdf_errors(errs: &[SourceDiagnostic]) -> String {
    errs.iter().map(|d| format!("error: {}\n", d.message)).collect()
}

/// The `metadata` labelled with each label, in the document's order: value and page.
fn marks_of(doc: &PagedDocument, labels: &[String]) -> Marks {
    use typst::foundations::{Label, Selector};
    use typst::introspection::{Introspector, MetadataElem};
    use typst::utils::PicoStr;
    let mut out = Marks::new();
    for name in labels {
        let values: Vec<serde_json::Value> = match Label::new(PicoStr::intern(name)) {
            Some(label) => doc
                .introspector()
                .query(&Selector::Label(label))
                .iter()
                .filter_map(|c| {
                    let m = c.to_packed::<MetadataElem>()?;
                    let page = c.location().and_then(|l| doc.introspector().page(l));
                    Some(serde_json::json!({
                        "value": serde_json::to_value(&m.value).ok()?,
                        "page": page.map(|p| p.get()),
                    }))
                })
                .collect(),
            None => Vec::new(),
        };
        out.insert(name.clone(), serde_json::Value::Array(values));
    }
    out
}

/// Some pages of the document, as a PDF of their own (the CLI's `--pages from-to`).
fn export(doc: &PagedDocument, e: &Export) -> Result<(), String> {
    use typst::layout::PageRanges;
    let spans = if e.ranges.is_empty() { vec![(e.from, e.to)] } else { e.ranges.clone() };
    let ranges = spans.iter().map(|&(a, b)| NonZeroUsize::new(a)..=NonZeroUsize::new(b)).collect();
    let options = typst_pdf::PdfOptions {
        timestamp: now(),
        page_ranges: Some(PageRanges::new(ranges)),
        // as the CLI: a tagged PDF cannot be cut by pages
        tagged: false,
        ..Default::default()
    };
    let bytes = typst_pdf::pdf(doc, &options)
        .map_err(|errs| pdf_errors(&errs))?;
    write_whole(&e.pdf, &bytes).map_err(|err| format!("error: could not write {}: {err}\n", e.pdf.display()))
}

/// The PDF written as a whole: to a file beside it, then renamed, so a viewer never reads half.
/// `write_whole`, first saying (with OCTAVO_PREVIEW_TIMES) how long the layout and the PDF took.
fn write_timed(timing: bool, t0: Instant, t1: Instant, pdf: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if timing {
        eprintln!(
            "octavo typeset times: layout {:.1} ms, pdf {:.1} ms",
            (t1 - t0).as_secs_f64() * 1000.0,
            t1.elapsed().as_secs_f64() * 1000.0
        );
    }
    write_whole(pdf, bytes)
}

fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("pdf.octavo-tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// The creation time written in the PDF, as the CLI does (local time, or SOURCE_DATE_EPOCH).
fn now() -> Option<typst_pdf::Timestamp> {
    use chrono::{Datelike, Timelike};
    if let Some(ts) = std::env::var("SOURCE_DATE_EPOCH").ok().and_then(|v| v.parse::<i64>().ok()) {
        let t = chrono::DateTime::from_timestamp(ts, 0)?;
        let d = Datetime::from_ymd_hms(t.year(), t.month() as u8, t.day() as u8,
                                       t.hour() as u8, t.minute() as u8, t.second() as u8)?;
        return Some(typst_pdf::Timestamp::new_utc(d));
    }
    let t = chrono::Local::now();
    let d = Datetime::from_ymd_hms(t.year(), t.month() as u8, t.day() as u8,
                                   t.hour() as u8, t.minute() as u8, t.second() as u8)?;
    typst_pdf::Timestamp::new_local(d, t.offset().local_minus_utc() / 60)
}

/// Diagnostics as the Typst CLI prints them (without colour).
fn render(world: &Doc, diags: &[SourceDiagnostic]) -> String {
    if diags.is_empty() {
        return String::new();
    }
    let mut out = termcolor::NoColor::new(Vec::new());
    let _ = typst_kit::diagnostics::emit(&mut out, world, diags, DiagnosticFormat::Human);
    String::from_utf8_lossy(&out.into_inner()).into_owned()
}

impl World for Doc {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }
    fn main(&self) -> FileId {
        self.main
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        let mut slots = self.slots.lock().unwrap();
        let slot = self.slot(&mut slots, id);
        if id == self.main
            && let Some(text) = self.overlay.lock().unwrap().as_ref()
        {
            // edited in place, so Typst lays out again only what changed between measurements
            let src = match slot.stale.take() {
                Some(mut src) => {
                    if src.text() != text {
                        src.replace(text);
                    }
                    src
                }
                None => Source::new(id, text.clone()),
            };
            slot.stale = Some(src.clone());
            return Ok(src);
        }
        if let Some(r) = &slot.source {
            return r.clone();
        }
        let r = self.text(id).map(|text| match slot.stale.take() {
            Some(mut src) => {
                if src.text() != text {
                    src.replace(&text);
                }
                src
            }
            None => Source::new(id, text),
        });
        if let Ok(src) = &r {
            slot.stale = Some(src.clone());
        }
        slot.source = Some(r.clone());
        r
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let mut slots = self.slots.lock().unwrap();
        let slot = self.slot(&mut slots, id);
        if let Some(b) = &slot.bytes {
            return b.clone();
        }
        let b = self.load(id);
        slot.bytes = Some(b.clone());
        b
    }
    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }
    fn today(&self, offset: Option<Duration>) -> Option<Datetime> {
        self.time.today(offset)
    }
}

impl Doc {
    /// A source file's text (a UTF-8 byte-order mark dropped, as the CLI does).
    fn text(&self, id: FileId) -> FileResult<String> {
        let bytes = self.load(id)?;
        let s = std::str::from_utf8(&bytes).map_err(|_| FileError::InvalidUtf8)?;
        Ok(s.strip_prefix('\u{feff}').unwrap_or(s).to_string())
    }
}

impl DiagnosticWorld for Doc {
    fn name(&self, id: FileId) -> String {
        match self.files.resolve(id) {
            Ok(path) => relative(&path, &self.cwd).unwrap_or(path).to_string_lossy().into_owned(),
            Err(_) => format!("{:?}", id.vpath()),
        }
    }
}

/// `path` written from `base` (`../x/y.typ`), as the CLI shows paths from its working folder.
fn relative(path: &Path, base: &Path) -> Option<PathBuf> {
    let path: Vec<_> = path.components().collect();
    let base: Vec<_> = base.components().collect();
    let common = path.iter().zip(&base).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return None;
    }
    let mut out = PathBuf::new();
    for _ in common..base.len() {
        out.push("..");
    }
    for c in &path[common..] {
        out.push(c);
    }
    Some(out)
}

/// The fonts, in the CLI's order: TYPST_FONT_PATHS, the system's, those Octavo fetched, Typst's own.
pub fn fonts() -> FontStore {
    let mut store = FontStore::new();
    if let Some(paths) = std::env::var_os("TYPST_FONT_PATHS") {
        for dir in std::env::split_paths(&paths) {
            store.extend(typst_kit::fonts::scan(&dir));
        }
    }
    if std::env::var_os("TYPST_IGNORE_SYSTEM_FONTS").is_none() {
        store.extend(typst_kit::fonts::system());
    }
    // the layouts' fonts Octavo fetched (`octavo font-cache --get`); an installed copy comes first
    // (skipped when TYPST_FONT_PATHS names it already: the Python CLI passes it on to `typst`)
    let fetched = crate::fontget::dir();
    let named = std::env::var_os("TYPST_FONT_PATHS")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d == fetched));
    if fetched.is_dir() && !named {
        store.extend(typst_kit::fonts::scan(&fetched));
    }
    store.extend(crate::fontget::embedded());
    store
}

/// Font family names visible to the built-in Typst, in `FontBook::families()` order.
pub(crate) fn font_families() -> Vec<String> {
    fonts()
        .book()
        .families()
        .map(|(family, _)| family.to_string())
        .collect()
}

/// `octavo typst-fonts`: the font families Typst sees, one per line, as `typst fonts` lists them
/// (`octavo doctor` reads it when there is no Typst command).
pub fn list_fonts() -> std::process::ExitCode {
    for family in font_families() {
        println!("{family}");
    }
    std::process::ExitCode::SUCCESS
}

/// What `octavo typst-server --probe` prints: the protocol's version (the preview checks it).
pub const PROBE: &str = "octavo typst-server 1";

/// A document being previewed: root, main file, inputs.
pub type Key = (PathBuf, PathBuf, Vec<(String, String)>);

pub fn key_of(req: &Request) -> Key {
    let mut inputs: Vec<(String, String)> = req.inputs.clone().into_iter().collect();
    inputs.sort();
    (req.root.clone(), req.main.clone(), inputs)
}

/// The kept document for (root, main, inputs) of `req`, made if new (the oldest dropped past
/// MAX_WORLDS).
pub fn doc_for<'a>(docs: &'a mut HashMap<Key, Doc>, req: &Request, fonts: &Arc<FontStore>)
    -> Result<&'a mut Doc, String> {
    let key = key_of(req);
    if !docs.contains_key(&key) {
        if docs.len() >= MAX_WORLDS {
            let oldest = docs.iter().min_by_key(|(_, d)| d.used).map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                docs.remove(&k);
            }
        }
        docs.insert(key.clone(), Doc::new(req, fonts.clone())?);
    }
    Ok(docs.get_mut(&key).expect("just made"))
}

/// Compile (or reuse cached layout) in `docs`, returning the `Answer` as `typst-server` does.
pub fn compile_in(
    docs: &mut HashMap<Key, Doc>,
    req: &Request,
    fonts: &Arc<FontStore>,
) -> Answer {
    let doc = match doc_for(docs, req, fonts) {
        Ok(d) => d,
        Err(e) => {
            return Answer {
                id: req.id.clone(),
                ok: false,
                changed: false,
                output: format!("error: {e}\n"),
                pages: 0,
                seconds: 0.0,
                marks: None,
                lines: None,
            };
        }
    };
    if let Some(ref cwd) = req.cwd {
        doc.cwd = cwd.clone();
    }
    doc.compile(req)
}

pub fn serve() -> std::process::ExitCode {
    let fonts = Arc::new(fonts());
    let mut docs: HashMap<Key, Doc> = HashMap::new();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: Request = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                let a = serde_json::json!({"ok": false, "error": format!("not a request: {e}")});
                let _ = writeln!(stdout, "{a}");
                let _ = stdout.flush();
                continue;
            }
        };
        if req.quit {
            break;
        }
        if let Some(run) = &req.run {
            let mut a = crate::prepare::run(run, req.request.as_ref().unwrap_or(&serde_json::Value::Null));
            if let Some(o) = a.as_object_mut() {
                o.insert("id".into(), req.id.clone());
            }
            let _ = writeln!(stdout, "{a}");
            let _ = stdout.flush();
            continue;
        }
        if req.cuts.is_some() || req.precut.is_some() {
            let a = crate::slidecuts::answer(&req, &fonts, &mut docs);
            let _ = writeln!(stdout, "{a}");
            let _ = stdout.flush();
            continue;
        }
        if req.rest {
            docs.clear();
            comemo::evict(0);
            continue;
        }
        let doc = match doc_for(&mut docs, &req, &fonts) {
            Ok(d) => d,
            Err(e) => {
                let a = Answer { id: req.id.clone(), ok: false, changed: false,
                                 output: format!("error: {e}\n"), pages: 0, seconds: 0.0,
                                 marks: None, lines: None };
                let _ = writeln!(stdout, "{}", serde_json::to_string(&a).unwrap_or_default());
                let _ = stdout.flush();
                continue;
            }
        };
        if req.cwd.is_some() {
            doc.cwd = req.cwd.clone().unwrap_or_default();
        }
        let answer = doc.compile(&req);
        let _ = writeln!(stdout, "{}", serde_json::to_string(&answer).unwrap_or_default());
        let _ = stdout.flush();
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn embedded_fonts() -> Arc<FontStore> {
        let mut store = FontStore::new();
        store.extend(crate::fontget::embedded());
        Arc::new(store)
    }

    #[test]
    fn lays_out_once_reads_marks_and_cuts_pages() {
        let dir = std::env::temp_dir().join(format!("octavo-typeset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let main = dir.join("m.typ");
        std::fs::write(&main, "One #metadata(\"a\") <m>\n#pagebreak()\nTwo #metadata(\"b\") <m>\n\
                               #sys.inputs.at(\"x\")\n").unwrap();
        let mut req = Request {
            root: dir.clone(),
            main: main.clone(),
            pdf: Some(dir.join("m.pdf")),
            inputs: HashMap::from([("x".to_string(), "given".to_string())]),
            marks: vec!["m".into()],
            ..Default::default()
        };
        let mut doc = Doc::new(&req, embedded_fonts()).unwrap();
        let a = doc.compile(&req);
        assert!(a.ok && a.changed, "{}", a.output);
        assert_eq!(a.pages, 2);
        assert_eq!(a.marks.unwrap()["m"], serde_json::json!([{"value": "a", "page": 1},
                                                              {"value": "b", "page": 2}]));
        // nothing changed: not laid out again
        assert!(!doc.compile(&req).changed);
        // a text measured in place of the file; then the file is laid out again
        let m = doc.measure(&req, "A #metadata(\"x\") <m>\n", &["m"]).unwrap();
        assert_eq!(m["m"], serde_json::json!([{"value": "x", "page": 1}]));
        let a = doc.compile(&req);
        assert!(a.changed && a.pages == 2, "{}", a.output);
        // a cut, and another PDF of the same layout
        req.exports = vec![Export { from: 2, to: 2, pdf: dir.join("two.pdf"), ranges: vec![] }];
        req.pdf = Some(dir.join("other.pdf"));
        let a = doc.compile(&req);
        assert!(a.ok && !a.changed, "{}", a.output);
        assert!(dir.join("two.pdf").is_file() && dir.join("other.pdf").is_file());
        // an edit is seen; an error reads as the CLI's
        std::fs::write(&main, "#nosuch\n").unwrap();
        let a = doc.compile(&req);
        assert!(!a.ok && a.changed);
        assert!(a.output.starts_with("error: unknown variable: nosuch\n  ┌─ m.typ:1:1"), "{}", a.output);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paths_are_shown_from_the_working_folder() {
        assert_eq!(relative(Path::new("/p/build/pdf/x.typ"), Path::new("/p/build/pdf")),
                   Some(PathBuf::from("x.typ")));
        assert_eq!(relative(Path::new("/p/templates/a.typ"), Path::new("/p/build/pdf")),
                   Some(PathBuf::from("../../templates/a.typ")));
    }
}
