//! Content-keyed caches kept in `PreviewState` across preview requests.
//!
//! Every cache entry is validated against exact file contents (bytes) and inputs — never mtime
//! alone — so any edit to `octavo.toml`, `.bib`, `.csl`, `.lua`, templates, `values/*.json`,
//! `appendix.md`, `main.typ`, `assets/tables/*.typ`, or the manuscript invalidates immediately.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use crate::bib;
use crate::build::{BuildRefused, mdconvert, templates};
use crate::config::{self, Config, Document, Refused, py_resolve};
use crate::prepare::md;
use crate::prepare::preprocess::is_py_ws;
use crate::prepare::values as prep_values;
use crate::prepare::Msg;
use crate::values;

/// Leading YAML front-matter slice (`---\n...\n---\n`) or `""` if absent.
pub(crate) fn front_matter_slice(text: &str) -> &str {
    match md::front_matter_end(text) {
        Some(end) => &text[..end],
        None => "",
    }
}

fn dir_entries_snapshot(dir: &Path) -> Vec<(String, bool)> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, bool)> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let is_dir = e.file_type().ok().is_some_and(|t| t.is_dir());
            Some((name, is_dir))
        })
        .collect();
    out.sort();
    out
}

struct CachedDocSig {
    src: PathBuf,
    appendix_exists: Option<(PathBuf, bool)>,
    main_typ_exists: Option<(PathBuf, bool)>,
    main_tex_exists: Option<(PathBuf, bool)>,
    front_matter: String,
    /// When `None`, `sessions` was determined by config/front-matter; when `Some(v)`,
    /// `sessions` was auto-detected from body markers and must be re-checked.
    auto_sessions: Option<bool>,
}

struct CachedConfig {
    toml_path: PathBuf,
    toml_bytes: Vec<u8>,
    ja_forms_override: bool,
    watched_dirs: Vec<(PathBuf, Vec<(String, bool)>)>,
    doc_sigs: Vec<CachedDocSig>,
    cfg: Config,
    rev: u64,
}

struct CachedForDoc {
    cfg_gen: u64,
    doc_name: String,
    front_matter: String,
    main_front_matter: Option<String>,
    cfg: Config,
}

struct CachedTypos {
    front_matter: String,
    typos: Vec<(String, String)>,
}

struct CachedBib {
    path: PathBuf,
    bytes: Vec<u8>,
    entries: Arc<bib::Entries>,
    sorted_keys: Arc<Vec<String>>,
}

struct CachedValues {
    dir: PathBuf,
    files: Vec<(String, Vec<u8>)>,
    values: BTreeMap<String, prep_values::Value>,
    warns: Vec<Msg>,
    placeholders: Vec<String>,
}

struct CachedTemplate {
    bytes: Vec<u8>,
    text: String,
}

struct CachedCiteSalt {
    around: PathBuf,
    around_bytes: Vec<u8>,
    inner: PathBuf,
    inner_bytes: Vec<u8>,
    salt: String,
}

struct CachedJaForms {
    root: PathBuf,
    json_bytes: Vec<u8>,
    form_name: String,
    extra: Value,
    args: Vec<String>,
}

struct CachedTableCjk {
    dir: PathBuf,
    suffix: String,
    files: Vec<(String, Vec<u8>)>,
    cjk_files: Vec<String>,
}

pub(crate) struct CachedCitePieces {
    pub doc: String,
    pub args: Vec<String>,
    pub files: Vec<(PathBuf, Vec<u8>)>,
    pub store_bytes: Vec<u8>,
    pub pieces: Vec<String>,
}

/// Content-keyed caches shared across builds within one `octavo preview-server` process.
#[derive(Default)]
pub(crate) struct PreviewCache {
    /// Files already read during the current request (only populated while `in_request` is true).
    in_request: bool,
    request_files: HashMap<PathBuf, Arc<String>>,
    config: Option<CachedConfig>,
    next_cfg_gen: u64,
    for_doc: HashMap<PathBuf, CachedForDoc>,
    typos: HashMap<PathBuf, CachedTypos>,
    bib: Option<CachedBib>,
    values: Option<CachedValues>,
    templates: HashMap<(String, PathBuf), CachedTemplate>,
    cite_salt: Option<CachedCiteSalt>,
    ja_forms: Option<CachedJaForms>,
    table_cjk: Option<CachedTableCjk>,
    pub(crate) cite_pieces: HashMap<PathBuf, CachedCitePieces>,
}

fn read_md_into(
    in_request: bool,
    files: &mut HashMap<PathBuf, Arc<String>>,
    path: &Path,
) -> Result<Arc<String>, Refused> {
    if in_request
        && let Some(s) = files.get(path)
    {
        return Ok(Arc::clone(s));
    }
    let text = Arc::new(crate::build::read_md(path)?);
    if in_request {
        files.insert(path.to_path_buf(), Arc::clone(&text));
    }
    Ok(text)
}

impl PreviewCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Start per-request file read deduplication for one preview request.
    pub(crate) fn begin_request(&mut self) {
        self.request_files.clear();
        self.in_request = true;
    }

    /// End per-request file read deduplication so subsequent standalone calls always re-read disk.
    pub(crate) fn end_request(&mut self) {
        self.in_request = false;
        self.request_files.clear();
    }

    /// Drop memory caches when the server rests.
    pub(crate) fn clear(&mut self) {
        self.in_request = false;
        self.request_files.clear();
        self.config = None;
        self.for_doc.clear();
        self.typos.clear();
        self.bib = None;
        self.values = None;
        self.templates.clear();
        self.cite_salt = None;
        self.ja_forms = None;
        self.table_cjk = None;
        self.cite_pieces.clear();
    }

    /// Read a UTF-8 Markdown file once per request (universal newlines normalized).
    pub(crate) fn read_md(&mut self, path: &Path) -> Result<String, Refused> {
        read_md_into(self.in_request, &mut self.request_files, path).map(|a| (*a).clone())
    }

    /// Read a UTF-8 Markdown file once per request, returning a shared `Arc<String>`.
    pub(crate) fn read_md_arc(&mut self, path: &Path) -> Result<Arc<String>, Refused> {
        read_md_into(self.in_request, &mut self.request_files, path)
    }

    /// Look up a document by name, reusing already-read manuscript text when splitting parts.
    pub(crate) fn document(&mut self, cfg: &Config, name: &str) -> Result<Document, Refused> {
        if let Some(doc) = cfg.documents.iter().find(|d| d.name == name) {
            return Ok(doc.clone());
        }
        for d in &cfg.documents {
            if d.sessions && name.starts_with(&format!("{}-", d.name)) && d.src.is_file() {
                let text = self.read_md_arc(&d.src)?;
                for part in cfg.parts_from_text(d, &text) {
                    if part.name == name {
                        return Ok(part);
                    }
                }
            }
        }
        Err(Refused)
    }

    /// Load `Config`, reusing the cached `Config` when `octavo.toml`, watched directories,
    /// sibling files, and all documents' front matter (and auto-detected session state) are unchanged.
    pub(crate) fn load_config(&mut self, config_path: Option<&Path>) -> Result<Config, Refused> {
        let p = config::resolve(config_path)?;
        if !p.is_file() || p.extension().and_then(|e| e.to_str()) != Some("toml") {
            self.config = None;
            return Err(Refused);
        }
        let toml_bytes = fs::read(&p).map_err(|_| Refused)?;
        let root = p.parent().ok_or(Refused)?;
        let ja_override = root.join("templates/citations/japanese-forms.json").is_file();

        if let Some(ref cached) = self.config
            && cached.toml_path == p
            && cached.toml_bytes == toml_bytes
            && cached.ja_forms_override == ja_override
        {
            let dirs_ok = cached
                .watched_dirs
                .iter()
                .all(|(d, snap)| dir_entries_snapshot(d) == *snap);
            if dirs_ok {
                let mut docs_ok = true;
                for sig in &cached.doc_sigs {
                    if let Some((apx, existed)) = &sig.appendix_exists
                        && apx.is_file() != *existed
                    {
                        docs_ok = false;
                        break;
                    }
                    if let Some((mt, existed)) = &sig.main_typ_exists
                        && mt.is_file() != *existed
                    {
                        docs_ok = false;
                        break;
                    }
                    if let Some((mx, existed)) = &sig.main_tex_exists
                        && mx.is_file() != *existed
                    {
                        docs_ok = false;
                        break;
                    }
                    let Ok(text) = read_md_into(self.in_request, &mut self.request_files, &sig.src) else {
                        docs_ok = false;
                        break;
                    };
                    if front_matter_slice(&text) != sig.front_matter {
                        docs_ok = false;
                        break;
                    }
                    if let Some(was_sessions) = sig.auto_sessions {
                        let now_sessions = md::has_session_markers_raw(&text);
                        if now_sessions != was_sessions {
                            docs_ok = false;
                            break;
                        }
                    }
                }
                if docs_ok {
                    return Ok(self.config.as_ref().unwrap().cfg.clone());
                }
            }
        }

        let cfg = config::load(config_path)?;
        let mut watched_dirs: Vec<(PathBuf, Vec<(String, bool)>)> = Vec::new();
        let mut watch = |d: PathBuf| {
            if !watched_dirs.iter().any(|(existing, _)| *existing == d) {
                let snap = dir_entries_snapshot(&d);
                watched_dirs.push((d, snap));
            }
        };
        watch(cfg.root.clone());
        if let Some(spec) = cfg.values.get("documents").and_then(Value::as_object) {
            for val in spec.values() {
                if let Some(pat) = val.get("src").and_then(Value::as_str) {
                    let prefix = pat.split('*').next().unwrap_or(pat);
                    let dir = cfg.root.join(prefix.trim_end_matches('/'));
                    if dir.is_dir() {
                        watch(dir);
                    } else if let Some(parent) = dir.parent()
                        && parent.is_dir()
                    {
                        watch(parent.to_path_buf());
                    }
                }
            }
        }
        let mut doc_sigs = Vec::with_capacity(cfg.documents.len());
        for d in &cfg.documents {
            if let Some(parent) = d.src.parent() {
                watch(parent.to_path_buf());
            }
            let text = self.read_md_arc(&d.src).unwrap_or_default();
            let fm = front_matter_slice(&text).to_string();
            let own = config::doc_settings(&d.src, Some(&text)).unwrap_or_default();
            let explicit_sessions = own.get("sessions").is_some_and(|v| !v.is_null());
            let auto_sessions = if explicit_sessions {
                None
            } else {
                Some(md::has_session_markers_raw(&text))
            };
            let appendix_exists = d.appendix.as_ref().map(|apx| (apx.clone(), apx.is_file()));
            let (main_typ_exists, main_tex_exists) = match d.src.parent() {
                Some(parent) => {
                    let mt = parent.join("main.typ");
                    let mx = parent.join("main.tex");
                    (Some((mt.clone(), mt.is_file())), Some((mx.clone(), mx.is_file())))
                }
                None => (None, None),
            };
            doc_sigs.push(CachedDocSig {
                src: d.src.clone(),
                appendix_exists,
                main_typ_exists,
                main_tex_exists,
                front_matter: fm,
                auto_sessions,
            });
        }
        self.next_cfg_gen += 1;
        let rev = self.next_cfg_gen;
        self.for_doc.clear();
        self.config = Some(CachedConfig {
            toml_path: p,
            toml_bytes,
            ja_forms_override: ja_override,
            watched_dirs,
            doc_sigs,
            cfg: cfg.clone(),
            rev,
        });
        Ok(cfg)
    }

    /// Cached `Config::for_document` keyed by config generation + exact front matter.
    pub(crate) fn for_document(
        &mut self,
        base_cfg: &Config,
        doc: &Document,
        src_text: &str,
    ) -> Result<Config, Refused> {
        let cfg_gen = self.config.as_ref().map_or(0, |c| c.rev);
        let fm = front_matter_slice(src_text);
        let main_fm = if let Some(ref of_name) = doc.translation_of
            && let Some(main_doc) = base_cfg.documents.iter().find(|d| d.name == *of_name)
        {
            let main_text = self.read_md_arc(&main_doc.src).unwrap_or_default();
            Some(front_matter_slice(&main_text).to_string())
        } else {
            None
        };
        if cfg_gen > 0
            && let Some(cached) = self.for_doc.get(&doc.src)
            && cached.cfg_gen == cfg_gen
            && cached.doc_name == doc.name
            && cached.front_matter == fm
            && cached.main_front_matter == main_fm
        {
            return Ok(cached.cfg.clone());
        }
        let view = base_cfg.for_document_with_text(doc, Some(src_text))?;
        if cfg_gen > 0 {
            self.for_doc.insert(
                doc.src.clone(),
                CachedForDoc {
                    cfg_gen,
                    doc_name: doc.name.clone(),
                    front_matter: fm.to_string(),
                    main_front_matter: main_fm,
                    cfg: view.clone(),
                },
            );
        }
        Ok(view)
    }

    /// Cached `config::doc_setting_typos` keyed by exact front matter.
    pub(crate) fn doc_setting_typos(&mut self, src: &Path, src_text: &str) -> Vec<(String, String)> {
        let fm = front_matter_slice(src_text);
        if let Some(cached) = self.typos.get(src)
            && cached.front_matter == fm
        {
            return cached.typos.clone();
        }
        let typos = config::doc_setting_typos_text(src_text);
        self.typos.insert(
            src.to_path_buf(),
            CachedTypos {
                front_matter: fm.to_string(),
                typos: typos.clone(),
            },
        );
        typos
    }

    /// Content-keyed `.bib` parse returning shared `Arc`s (zero cloning on hit).
    pub(crate) fn bib(&mut self, path: &Path) -> (Arc<bib::Entries>, Arc<Vec<String>>) {
        let Ok(bytes) = fs::read(path) else {
            return (Arc::new(bib::Entries::new()), Arc::new(Vec::new()));
        };
        if let Some(ref cached) = self.bib
            && cached.path == path
            && cached.bytes == bytes
        {
            return (Arc::clone(&cached.entries), Arc::clone(&cached.sorted_keys));
        }
        let entries = Arc::new(bib::parse_bytes(&bytes, path));
        let mut keys: Vec<String> = entries.keys().cloned().collect();
        keys.sort();
        let sorted_keys = Arc::new(keys);
        self.bib = Some(CachedBib {
            path: path.to_path_buf(),
            bytes,
            entries: Arc::clone(&entries),
            sorted_keys: Arc::clone(&sorted_keys),
        });
        (entries, sorted_keys)
    }

    /// Content-keyed `values::load` + `values::placeholder_files`.
    pub(crate) fn values(
        &mut self,
        dir: &Path,
    ) -> (BTreeMap<String, prep_values::Value>, Vec<Msg>, Vec<String>) {
        let paths = values::files(dir);
        let mut files: Vec<(String, Vec<u8>)> = Vec::with_capacity(paths.len());
        for p in &paths {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let bytes = fs::read(p).unwrap_or_default();
            files.push((name, bytes));
        }
        if let Some(ref cached) = self.values
            && cached.dir == dir
            && cached.files == files
        {
            return (
                cached.values.clone(),
                cached.warns.clone(),
                cached.placeholders.clone(),
            );
        }
        let (loaded, warns) = values::load(dir);
        let placeholders = values::placeholder_files(dir);
        self.values = Some(CachedValues {
            dir: dir.to_path_buf(),
            files,
            values: loaded.clone(),
            warns: warns.clone(),
            placeholders: placeholders.clone(),
        });
        (loaded, warns, placeholders)
    }

    /// Content-keyed `templates::read_template`.
    pub(crate) fn read_template(&mut self, rel: &str, root: &Path) -> Result<String, Refused> {
        let bytes = templates::read_template_bytes(rel, Some(root)).ok_or(Refused)?;
        let key = (rel.to_string(), root.to_path_buf());
        if let Some(cached) = self.templates.get(&key)
            && cached.bytes == bytes
        {
            return Ok(cached.text.clone());
        }
        let s = String::from_utf8(bytes.clone()).map_err(|_| Refused)?;
        let text = if s.contains('\r') {
            s.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            s
        };
        self.templates.insert(
            key,
            CachedTemplate {
                bytes,
                text: text.clone(),
            },
        );
        Ok(text)
    }

    /// Content-keyed `citation_cache` (avoids re-hashing Lua filter files when unchanged).
    pub(crate) fn citation_cache(
        &mut self,
        root: &Path,
        out_path: &Path,
        lua_filter: Option<&Path>,
    ) -> Result<mdconvert::CiteCache, BuildRefused> {
        let around = templates::find_template("citations/citecache.lua", Some(root))
            .ok_or(BuildRefused("missing citations/citecache.lua template"))?;
        let plain = templates::find_template("citations/citeproc.lua", Some(root))
            .ok_or(BuildRefused("missing citations/citeproc.lua template"))?;
        let inner = lua_filter.unwrap_or(&plain);
        let around_bytes =
            fs::read(&around).map_err(|_| BuildRefused("unreadable citecache.lua"))?;
        let inner_bytes = fs::read(inner).map_err(|_| BuildRefused("unreadable cite filter"))?;

        let salt = if let Some(ref cached) = self.cite_salt
            && cached.around == around
            && cached.inner == inner
            && cached.around_bytes == around_bytes
            && cached.inner_bytes == inner_bytes
        {
            cached.salt.clone()
        } else {
            let mut h = mdconvert::Sha1::new();
            h.update(crate::VERSION.as_bytes());
            h.update(&around_bytes);
            h.update(&inner_bytes);
            let salt = h.hexdigest();
            self.cite_salt = Some(CachedCiteSalt {
                around: around.clone(),
                around_bytes,
                inner: inner.to_path_buf(),
                inner_bytes,
                salt: salt.clone(),
            });
            salt
        };

        let stem = out_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cache_path = out_path.with_file_name(format!(".{stem}.octavo-cites.json"));
        let resolved =
            py_resolve(&cache_path).map_err(|_| BuildRefused("resolve cite cache path"))?;
        Ok(mdconvert::CiteCache {
            path: resolved,
            around,
            plain,
            salt,
        })
    }

    /// Content-keyed `templates::ja_form_meta_args`.
    pub(crate) fn ja_form_meta_args(&mut self, cfg: &Config) -> Result<Vec<String>, Refused> {
        let form_name = cfg
            .values
            .get("japanese_citation_form")
            .and_then(Value::as_str)
            .ok_or(Refused)?;
        let json_bytes =
            templates::read_template_bytes("citations/japanese-forms.json", Some(&cfg.root))
                .ok_or(Refused)?;
        if let Some(ref cached) = self.ja_forms
            && cached.root == cfg.root
            && cached.form_name == form_name
            && Some(&cached.extra) == cfg.values.get("japanese_citation_forms")
            && cached.json_bytes == json_bytes
        {
            return Ok(cached.args.clone());
        }
        let args = templates::ja_form_meta_args(cfg)?;
        self.ja_forms = Some(CachedJaForms {
            root: cfg.root.clone(),
            json_bytes,
            form_name: form_name.to_string(),
            extra: cfg.values.get("japanese_citation_forms").cloned().unwrap_or(Value::Null),
            args: args.clone(),
        });
        Ok(args)
    }

    /// Content-keyed scan of `table_dir` for files with CJK characters outside comments.
    pub(crate) fn table_cjk(&mut self, tdir: &Path, table_suffix: &str) -> Vec<String> {
        if !tdir.is_dir() {
            return Vec::new();
        }
        let Ok(entries) = fs::read_dir(tdir) else {
            return Vec::new();
        };
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && let Some(name) = p.file_name().and_then(|n| n.to_str())
                && name.ends_with(table_suffix)
                && let Ok(bytes) = fs::read(&p)
            {
                files.push((name.to_string(), bytes));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));

        if let Some(ref cached) = self.table_cjk
            && cached.dir == tdir
            && cached.suffix == table_suffix
            && cached.files == files
        {
            return cached.cjk_files.clone();
        }

        let mark = if table_suffix == ".tex" { "%" } else { "//" };
        let mut tbls = Vec::new();
        for (name, bytes) in &files {
            let content = String::from_utf8_lossy(bytes);
            let norm = if content.contains('\r') {
                std::borrow::Cow::Owned(content.replace("\r\n", "\n").replace('\r', "\n"))
            } else {
                content
            };
            if norm
                .split('\n')
                .any(|l| !l.trim_start_matches(is_py_ws).starts_with(mark) && md::has_cjk(l))
            {
                tbls.push(name.clone());
            }
        }
        self.table_cjk = Some(CachedTableCjk {
            dir: tdir.to_path_buf(),
            suffix: table_suffix.to_string(),
            files,
            cjk_files: tbls.clone(),
        });
        tbls
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "octavo-cache-test-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn caches_invalidate_on_content_change() {
        let root = make_temp_dir("inv");
        let docs = root.join("docs/paper");
        let assets_val = root.join("assets/values");
        let assets_tbl = root.join("assets/tables");
        let tpls = root.join("templates/typst");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&assets_val).unwrap();
        fs::create_dir_all(&assets_tbl).unwrap();
        fs::create_dir_all(&tpls).unwrap();

        let toml_path = root.join("octavo.toml");
        fs::write(
            &toml_path,
            "lang = \"en\"\n\n[documents.paper]\nsrc = \"docs/paper/paper.md\"\nprofile = \"handout\"\ntargets = [\"typst\"]\n",
        )
        .unwrap();
        let md_path = docs.join("paper.md");
        fs::write(&md_path, "---\ntitle: First\n---\n\n# A\n\nHello.\n").unwrap();
        let bib_path = root.join("refs.bib");
        fs::write(&bib_path, "@article{a2020, author={A}, title={One}, year={2020}}\n").unwrap();
        let val_path = assets_val.join("stats.json");
        fs::write(&val_path, r#"{"n": {"value": 10}}"#).unwrap();
        let tbl_path = assets_tbl.join("t1.typ");
        fs::write(&tbl_path, "// comment\nhello\n").unwrap();
        let tpl_path = tpls.join("custom.typ");
        fs::write(&tpl_path, "v1").unwrap();

        let mut cache = PreviewCache::new();

        // 1. load_config & for_document invalidate on octavo.toml and front-matter edits.
        cache.begin_request();
        let cfg1 = cache.load_config(Some(&toml_path)).unwrap();
        assert_eq!(cfg1.values["lang"].as_str(), Some("en"));
        let doc1 = cache.document(&cfg1, "paper").unwrap();
        let txt1 = cache.read_md(&md_path).unwrap();
        let view1 = cache.for_document(&cfg1, &doc1, &txt1).unwrap();
        assert_eq!(view1.values["lang"].as_str(), Some("en"));

        fs::write(
            &toml_path,
            "lang = \"ja\"\n\n[documents.paper]\nsrc = \"docs/paper/paper.md\"\nprofile = \"handout\"\ntargets = [\"typst\"]\n",
        )
        .unwrap();
        cache.begin_request();
        let cfg2 = cache.load_config(Some(&toml_path)).unwrap();
        assert_eq!(cfg2.values["lang"].as_str(), Some("ja"));

        // Front-matter setting override invalidates for_document.
        fs::write(&md_path, "---\ntitle: First\nlang: en\n---\n\n# A\n\nHello.\n").unwrap();
        cache.begin_request();
        let cfg3 = cache.load_config(Some(&toml_path)).unwrap();
        let doc3 = cache.document(&cfg3, "paper").unwrap();
        let txt3 = cache.read_md(&md_path).unwrap();
        let view3 = cache.for_document(&cfg3, &doc3, &txt3).unwrap();
        assert_eq!(view3.values["lang"].as_str(), Some("en"));

        // 2. bib cache invalidates on .bib edit.
        let (_, keys1) = cache.bib(&bib_path);
        assert_eq!(*keys1, vec!["a2020".to_string()]);
        fs::write(
            &bib_path,
            "@article{a2020, author={A}, title={One}, year={2020}}\n@article{b2021, author={B}, title={Two}, year={2021}}\n",
        )
        .unwrap();
        let (_, keys2) = cache.bib(&bib_path);
        assert_eq!(*keys2, vec!["a2020".to_string(), "b2021".to_string()]);

        // 3. values cache invalidates on values JSON edit.
        let (vals1, _, _) = cache.values(&assets_val);
        assert_eq!(vals1["n"].value, serde_json::json!(10));
        fs::write(&val_path, r#"{"n": {"value": 42}}"#).unwrap();
        let (vals2, _, _) = cache.values(&assets_val);
        assert_eq!(vals2["n"].value, serde_json::json!(42));

        // 4. template cache invalidates on template edit.
        assert_eq!(
            cache.read_template("typst/custom.typ", &root).unwrap(),
            "v1"
        );
        fs::write(&tpl_path, "v2").unwrap();
        assert_eq!(
            cache.read_template("typst/custom.typ", &root).unwrap(),
            "v2"
        );

        // 5. table_cjk cache invalidates on table edit.
        assert!(cache.table_cjk(&assets_tbl, ".typ").is_empty());
        fs::write(&tbl_path, "// comment\n日本語\n").unwrap();
        assert_eq!(cache.table_cjk(&assets_tbl, ".typ"), vec!["t1.typ".to_string()]);

        let _ = fs::remove_dir_all(&root);
    }
}
