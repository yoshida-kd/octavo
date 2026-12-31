//! The build of a document as Typst, and through pandoc as LaTeX or Word.

use super::*;

pub(super) fn build_failed(report: Vec<String>) -> PreparedBuild {
    PreparedBuild {
        ok: false,
        outputs: Vec::new(),
        report,
        info: None,
        latex: None,
        needs: Vec::new(),
    }
}

/// Run a Typst build (without typesetting) wholly in Rust, writing the same files Python's
/// `octavo/build.py::_build_one` writes before `if do_compile:`.
#[allow(clippy::too_many_arguments)]
pub fn build_typst(
    config_path: &Path,
    doc_name: &str,
    target: &str,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    offline: bool,
    today: &str,
) -> Result<BuildResult, BuildRefused> {
    let backend_name = config::backend_of(target).ok_or(BuildRefused("unknown target"))?;
    if !RUST_BACKENDS.contains(&backend_name) {
        return Err(BuildRefused("non-Typst backend"));
    }
    let _backend = config::backend_attrs(backend_name).ok_or(BuildRefused("unknown backend"))?;
    let base_cfg = config::load(Some(config_path))
        .map_err(|_| BuildRefused("config::load refused"))?;
    let doc = base_cfg
        .document(doc_name)
        .map_err(|_| BuildRefused("document not found in config"))?;
    let prep = build_typst_doc(
        &base_cfg,
        &doc,
        backend_name,
        appendix,
        anonymous,
        citations,
        offline,
        today,
        false,
        None,
    )?;
    Ok(BuildResult {
        ok: prep.ok,
        outputs: prep.outputs,
        report: prep.report,
    })
}

/// Where pandoc looks for pictures.
pub(super) fn resource_path(ctx: &Ctx<'_>) -> [String; 2] {
    let figures = ctx.cfg.values.get("figure_dir").and_then(Value::as_str).unwrap_or("");
    let sep = if cfg!(windows) { ";" } else { ":" };
    let dirs = format!("{}{sep}{}{sep}{figures}", ctx.out_dir.display(), ctx.cfg.root.display());
    ["--resource-path".to_string(), dirs]
}

/// An output named as before the decks had a mark in their names is removed: it would confuse.
pub(super) fn remove_old_names(ctx: &Ctx<'_>, out_stem: &str) {
    if ctx.standalone() && out_stem != ctx.doc_name {
        for ext in [ctx.backend.ext.as_str(), ".pdf"] {
            let legacy = ctx.out_dir.join(format!("{}{ext}", ctx.doc_name));
            if legacy.is_file() {
                let _ = fs::remove_file(&legacy);
            }
        }
    }
}

/// The abstract's citation arguments: no reference list there.
pub(super) fn abstract_citations(
    ctx: &Ctx<'_>,
    use_citeproc: bool,
    lua_filter: Option<&Path>,
    doc_src_text: Option<&str>,
) -> Result<Result<Vec<String>, String>, BuildRefused> {
    if !use_citeproc {
        return Ok(Ok(Vec::new()));
    }
    let cfg = ctx.cfg;
    let plain = templates::find_template("citations/citeproc.lua", Some(&cfg.root))
        .ok_or(BuildRefused("missing citations/citeproc.lua template"))?;
    let mut args = match mdconvert::citeproc_args(
        Path::new(cfg.values.get("bib_file").and_then(Value::as_str).unwrap_or("")),
        ctx.csl.as_deref(),
        cfg.values.get("csl_locale").and_then(Value::as_str),
        None,
        cfg.values.get("link_citations").is_some_and(py_truthy),
        true,
        lua_filter,
        None,
        Some(plain.as_path()),
    ) {
        Ok(a) => a,
        Err(e) => return Ok(Err(e)),
    };
    if lua_filter.is_some() {
        args.extend(templates::ja_form_meta_args(cfg).map_err(|_| BuildRefused("ja_form_meta_args failed"))?);
    }
    args.extend(citation_name_args(cfg, ctx.doc, ctx.backend, ctx, &[], doc_src_text)?);
    Ok(Ok(args))
}

/// A paper's words and characters, counted with the values in place.
pub(super) fn length_report(ctx: &mut Ctx<'_>, src: &Path) -> Result<(), BuildRefused> {
    if ctx.doc.profile != "paper" || ctx.appendix {
        return Ok(());
    }
    let raw_src = read_md(src).map_err(|_| BuildRefused("unreadable manuscript for length"))?;
    let val_cfg = values_cfg(ctx.cfg).map_err(|_| BuildRefused("invalid values_cfg"))?;
    let (subbed, _) = prep_values::substitute(&raw_src, &ctx.values, &val_cfg, None);
    let counted = md::drop_math_macros(&md::drop_references(&subbed));
    let (excl, incl) = md::word_count(&counted);
    let chars = md::char_count(&counted);
    ctx.say(tr_tagged(
        "length",
        "words (without/with tables): {excl} / {incl}   characters (without spaces): {chars}",
        &[
            ("excl", json!(comma_usize(excl))),
            ("incl", json!(comma_usize(incl))),
            ("chars", json!(comma_usize(chars))),
        ],
    ));
    Ok(())
}

/// The second half of a build for LaTeX, Beamer and Word: pandoc and what follows it.
#[allow(clippy::too_many_arguments)]
pub(super) fn through_pandoc(
    mut ctx: Ctx<'_>,
    body: &str,
    abstract_text: &str,
    cite_args: &[String],
    east_asian: bool,
    src: &Path,
    out_path: &Path,
    abstract_cites: impl Fn(&Ctx<'_>) -> Result<Result<Vec<String>, String>, BuildRefused>,
) -> Result<PreparedBuild, BuildRefused> {
    let stopped = |e: &dyn std::fmt::Display| Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    let backend = ctx.backend;
    let input = mdconvert::input_format(east_asian, pandoc_out::input_extras(&backend.name));
    let mut own = vec!["-f".to_string(), input];
    own.extend(pandoc_out::pandoc_args(&mut ctx)?);
    let mut args = own.clone();
    args.extend_from_slice(cite_args);
    if ctx.backend.name == "docx" {
        // what the citations needed (paths of this machine among it) must not go into the file's properties
        args.extend(["--lua-filter".to_string(), pandoc_out::clean_meta(&ctx)?]);
    }
    if ctx.shift_headings != 0 {
        args.push(format!("--shift-heading-level-by={}", ctx.shift_headings));
    }
    args.extend(resource_path(&ctx));
    remove_old_names(&ctx, &out_path.file_stem().unwrap_or_default().to_string_lossy());

    if backend.binary {
        if let Err(e) = mdconvert::pandoc_file(body, &args, out_path, &ctx.out_dir) {
            return stopped(&e);
        }
    } else {
        let text = match mdconvert::pandoc_text(body, &args, &ctx.out_dir, false) {
            Ok(t) => pandoc_out::finish(&ctx, &t),
            Err(e) => return stopped(&e),
        };
        if let Err(e) = put_text(out_path, &text) {
            return stopped(&e);
        }
        pandoc_out::check(&text, &mut ctx)?;
    }
    let mut outputs = vec![out_path.to_path_buf()];
    ctx.say(format!("{} {}", tag("wrote"), out_path.display()));
    match pandoc_out::write_parts(&ctx)? {
        Ok(parts) => outputs.extend(parts),
        Err(e) => return stopped(&e),
    }

    if backend.wants_abstract_file && !ctx.appendix && !(abstract_text.is_empty() && ctx.standalone()) {
        let p = ctx.out_dir.join(format!("abstract{}", backend.ext));
        let mut text = String::new();
        if !abstract_text.is_empty() {
            match abstract_cites(&ctx)? {
                Ok(cites) => own.extend(cites),
                Err(e) => return stopped(&e),
            }
            text = pandoc_out::abstract_text(&ctx, abstract_text, &own);
        }
        if let Err(e) = fs::write(&p, &text) {
            return stopped(&e);
        }
        if !text.is_empty() {
            ctx.say(format!("{} {}", tag("abstract"), p.display()));
        }
        outputs.push(p);
    }
    length_report(&mut ctx, src)?;
    let latex = pandoc_out::latex(&ctx, out_path);
    Ok(PreparedBuild { ok: true, outputs, report: ctx.report, info: None, latex, needs: Vec::new() })
}

/// Run a Typst build (without typesetting) for an already-resolved `Config` and `Document`,
/// returning `PreparedBuild` with `CompileInfo` for `preview.rs`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_typst_doc(
    base_cfg: &Config,
    doc: &Document,
    target: &str,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    offline: bool,
    today: &str,
    line_marks: bool,
    mut cache: Option<&mut cache::PreviewCache>,
) -> Result<PreparedBuild, BuildRefused> {
    let timing = std::env::var_os("OCTAVO_PREVIEW_TIMES").is_some();
    let t_start = timing.then(std::time::Instant::now);
    let backend_name = config::backend_of(target).ok_or(BuildRefused("unknown target"))?;
    let backend = config::backend_attrs(backend_name).ok_or(BuildRefused("unknown backend"))?;
    let by_pandoc = backend.pandoc_to != "typst";
    // Without pandoc there is nothing to say of the manuscript yet (`needs`: it can be fetched)
    let pandoc_missing = |want: &[u32], why: &str| {
        mdconvert::pandoc_require(want, why).err().map(|e| PreparedBuild {
            needs: vec!["pandoc"],
            ..build_failed(vec![format!("{} {e}", tag("stopped"))])
        })
    };
    if by_pandoc {
        let (a, b) = backend.min_pandoc;
        let what = json!(tr_text(&backend.label, &[]));
        if let Some(failed) = pandoc_missing(&[a, b], &tr_text("needed to write {what}", &[("what", what)])) {
            return Ok(failed);
        }
    }

    let src = if appendix {
        match doc.appendix.as_deref() {
            Some(p) if p.is_file() => p,
            other => {
                let shown = other
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "None".to_string());
                return Ok(build_failed(vec![tr_tagged(
                    "stopped",
                    "no manuscript at {path}",
                    &[("path", json!(shown))],
                )]));
            }
        }
    } else if doc.src.is_file() {
        doc.src.as_path()
    } else {
        return Ok(build_failed(vec![tr_tagged(
            "stopped",
            "no manuscript at {path}",
            &[("path", json!(doc.src.display().to_string()))],
        )]));
    };

    let doc_src_text = if doc.src.is_file() {
        Some(match cache.as_deref_mut() {
            Some(pc) => pc
                .read_md(&doc.src)
                .map_err(|_| BuildRefused("unreadable doc.src"))?,
            None => read_md(&doc.src).map_err(|_| BuildRefused("unreadable doc.src"))?,
        })
    } else {
        None
    };

    let cfg = match (cache.as_deref_mut(), doc_src_text.as_deref()) {
        (Some(pc), Some(txt)) => pc
            .for_document(base_cfg, doc, txt)
            .map_err(|_| BuildRefused("config::for_document refused"))?,
        _ => base_cfg
            .for_document_with_text(doc, doc_src_text.as_deref())
            .map_err(|_| BuildRefused("config::for_document refused"))?,
    };
    let out_dir = cfg
        .out_dir(backend_name, Some(doc))
        .map_err(|_| BuildRefused("out_dir failed"))?;
    // Validate poster layout settings before creating directories or writing files.
    let poster_layout = if backend.name == "typst-poster" {
        Some(poster::from_config(&cfg.values).ok_or(BuildRefused("invalid poster settings"))?)
    } else {
        None
    };
    if !out_dir.is_dir()
        && let Err(e) = fs::create_dir_all(&out_dir)
    {
        return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    }

    let t_for_doc = timing.then(std::time::Instant::now);
    let bib_path = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let (entries, sorted_entries) = match (&bib_path, cache.as_deref_mut()) {
        (Some(p), Some(pc)) => {
            let (e, k) = pc.bib(p);
            (e, Some(k))
        }
        (Some(p), None) => (Arc::new(bib::parse(p)), None),
        (None, _) => (Arc::new(bib::Entries::new()), Some(Arc::new(Vec::new()))),
    };
    let t_bib = timing.then(std::time::Instant::now);
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or(BuildRefused("missing values_dir"))?;
    let (loaded_values, val_warns, val_placeholders) = match cache.as_deref_mut() {
        Some(pc) => pc.values(Path::new(values_dir)),
        None => {
            let (v, w) = values::load(Path::new(values_dir));
            let p = values::placeholder_files(Path::new(values_dir));
            (v, w, p)
        }
    };
    let t_values = timing.then(std::time::Instant::now);

    let mut ctx = Ctx {
        cfg: &cfg,
        backend,
        doc,
        doc_name: if appendix {
            format!("{}-appendix", doc.name)
        } else {
            doc.name.clone()
        },
        out_dir: out_dir.clone(),
        profile: doc.profile.clone(),
        appendix,
        anonymous,
        citations,
        _offline: offline,
        meta: Map::new(),
        entries,
        sorted_entries,
        values: loaded_values,
        csl: None,
        report: Vec::new(),
        shift_headings: -1,
        has_sessions: false,
        has_inline_appendix: false,
        counts: None,
        appendix_apart: false,
        crossrefs: Vec::new(),
        crossref_local: BTreeSet::new(),
        crossref_section: None,
        crossref_preset: 0,
        theorem_blocks: Vec::new(),
        math_macros: Vec::new(),
        slide_level: None,
        fixed_numbers: Map::new(),
        speaker_notes: Vec::new(),
    };

    // ---- early reports ---------------------------------------------------
    if !cfg.doc_explicit.is_empty() {
        let mut pairs = Vec::new();
        for k in &cfg.doc_explicit {
            let v_str = if k == "outputs" || k == "targets" {
                doc.outputs().join(", ")
            } else {
                py_display_val(cfg.values.get(k).unwrap_or(&Value::Null))
            };
            pairs.push(format!("{k}: {v_str}"));
        }
        ctx.say(tr_tagged(
            "settings",
            "from the manuscript: {settings}",
            &[("settings", json!(pairs.join(", ")))],
        ));
    }
    let typos = match (cache.as_deref_mut(), doc_src_text.as_deref()) {
        (Some(pc), Some(txt)) => pc.doc_setting_typos(&doc.src, txt),
        (None, Some(txt)) => config::doc_setting_typos_text(txt),
        _ => config::doc_setting_typos(&doc.src),
    };
    for (wrote, key) in typos {
        ctx.say(tr_tagged(
            "settings",
            "{wrote} is not a setting and is ignored — did you mean {key}?",
            &[("wrote", json!(wrote)), ("key", json!(key))],
        ));
    }
    if anonymous {
        ctx.say(tr_tagged(
            "anonymous",
            "building with anything identifying hidden (::: {.no-anonymous} blocks and the title-block metadata)",
            &[],
        ));
    }
    for msg in val_warns {
        ctx.say(render_msg(&msg));
    }
    for f in val_placeholders {
        ctx.say(tr_tagged(
            "values][note",
            "{file} is still the starter values octavo wrote. The numbers in the text are fake (octavo analysis run makes them real)",
            &[("file", json!(f))],
        ));
    }

    if let Err(e) = sync_layout(&cfg, doc, &mut ctx) {
        return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    }
    let t_early = timing.then(std::time::Instant::now);
    // backend.prepare(ctx): no-op for typst, typst-slides, typst-slides-handout, typst-notes.

    let mut raw = if !appendix
        && let Some(ref txt) = doc_src_text
    {
        txt.clone()
    } else {
        match cache.as_deref_mut() {
            Some(pc) => pc.read_md(src).map_err(|_| BuildRefused("unreadable manuscript"))?,
            None => read_md(src).map_err(|_| BuildRefused("unreadable manuscript"))?,
        }
    };
    if line_marks && !appendix {
        // the preview's: where each line went, for following the cursor (nothing in the layout)
        raw = crate::syncmarks::insert(&raw);
    }

    let apx_text = if let Some(ref apx) = doc.appendix
        && apx.exists()
    {
        Some(match cache.as_deref_mut() {
            Some(pc) => pc.read_md(apx).map_err(|_| BuildRefused("unreadable doc.appendix"))?,
            None => read_md(apx).map_err(|_| BuildRefused("unreadable doc.appendix"))?,
        })
    } else {
        None
    };
    let mut macro_refs: Vec<&str> = Vec::new();
    if let Some(ref txt) = doc_src_text {
        macro_refs.push(txt.as_str());
    }
    if let Some(ref txt) = apx_text {
        macro_refs.push(txt.as_str());
    }
    ctx.math_macros = md::math_macros(&macro_refs);
    let t_read_md = timing.then(std::time::Instant::now);

    // ---- session stage ---------------------------------------------------
    let mut session_applied = false;
    if !appendix && backend.is_slides {
        let session_req = build_session_request(&ctx, &raw, today)
            .map_err(|_| BuildRefused("build_session_request failed"))?;
        let ans = preprocess::session(&session_req);
        if ans.get("refused") != Some(&Value::Bool(true)) {
            if ans.get("ok") == Some(&Value::Bool(false)) {
                return Ok(build_failed(render_msg_array(&ans["report"])));
            }
            raw = apply_session_answer(&mut ctx, &ans)
                .map_err(|_| BuildRefused("apply_session_answer failed"))?;
            for line in render_msg_array(&ans["report"]) {
                ctx.say(line);
            }
            session_applied = true;
        }
    }
    if !session_applied {
        let value_has_restate = raw.contains("{{")
            && ctx.values.values().any(|v| {
                v.value.as_str().is_some_and(|s| {
                    s.contains("restate") || s.contains("list-of") || s.contains("octavo-restated")
                })
            });
        let need_sibling = doc.part.is_some()
            || doc.profile == "paper"
            || raw.contains("restate")
            || raw.contains("list-of")
            || raw.contains("octavo-restated")
            || value_has_restate;
        if need_sibling {
            sibling_crossrefs(&mut ctx).map_err(|_| BuildRefused("sibling_crossrefs failed"))?;
        }
        if fixes_numbers(doc, backend) && !appendix {
            let envs = ctx
                .envs()
                .map_err(|_| BuildRefused("invalid theorem_envs"))?;
            raw = crossref::autolabel(&raw, Some(&envs));
            let handout = handout_numbers(&ctx, &envs)
                .map_err(|_| BuildRefused("handout_numbers failed"))?;
            ctx.fixed_numbers = handout
                .iter()
                .map(|(lab, it)| (lab.clone(), Value::String(it.number.clone())))
                .collect();
            merge_crossrefs(&mut ctx.crossrefs, handout);
        }
        let cfg_slide_level = cfg
            .values
            .get("slide_level")
            .and_then(Value::as_u64)
            .filter(|&n| n != 0)
            .map(|n| n as usize);
        if let Some(level) = cfg_slide_level
            && backend.is_slides
        {
            ctx.slide_level = Some(level);
        }
        if let Some(ref part) = doc.part
            && !appendix
        {
            ctx.slide_level = Some(cfg_slide_level.unwrap_or_else(|| {
                let masked = prep_values::mask_fences_only(&raw);
                md::lecture_slide_level(&masked)
            }));
            let src_name = src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Some(cut) = md::section_part(&raw, part) else {
                return Ok(build_failed(vec![tr_tagged(
                    "stopped",
                    "{file} has no session {part} (the `#` heading is gone, or its {#id} changed)",
                    &[("file", json!(src_name)), ("part", json!(part))],
                )]));
            };
            raw = cut;
            ctx.say(tr_tagged(
                "split",
                "building only session {part} of {file}",
                &[("part", json!(part)), ("file", json!(src_name))],
            ));
        }
        let src_dir = src.parent().unwrap_or_else(|| Path::new(""));
        raw = md::rebase_links(&raw, src_dir, &ctx.out_dir);
    }
    let t_session = timing.then(std::time::Instant::now);

    // ---- preprocess stage ------------------------------------------------
    let nocite_block = md::nocite_block(&raw);
    let mut prep_req =
        build_request(&ctx, &raw, today).map_err(|_| BuildRefused("build_request failed"))?;
    let t_prep_req = timing.then(std::time::Instant::now);
    let prep_ans = preprocess::preprocess(&prep_req);
    prep_req["raw"] = Value::Null;
    let (mut body, abstract_text) = apply_preprocess_answer(&mut ctx, &prep_ans)?;
    let t_prep = timing.then(std::time::Instant::now);

    // Prepare poster logos and QR SVG before any conversion or file writes so oversize QR
    // strings or malformed logo metadata refuse cleanly before touching disk.
    let mut poster_logos: Vec<String> = Vec::new();
    let mut poster_qr_file: Option<(String, String)> = None;
    if backend.name == "typst-poster" {
        let drop: HashSet<&str> = if ctx.anonymous {
            cfg.values
                .get("anonymous_drop_meta")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default()
        } else {
            HashSet::new()
        };
        let src_dir = doc.src.parent().unwrap_or(&cfg.root);
        poster_logos = poster::logo_paths(&ctx.meta, &drop, src_dir, &ctx.out_dir)?;
        poster_qr_file = poster::qr_svg(&ctx.meta, &ctx.doc_name)?;
    }

    // ---- CSL -------------------------------------------------------------
    let use_citeproc = citations
        && !(backend.name == "typst"
            && cfg.values.get("typst_citations").and_then(Value::as_str) == Some("native"));
    if !citations {
        ctx.say(tr_tagged(
            "bib",
            "--no-citations: leaving citations unresolved (for a draft)",
            &[],
        ));
    }
    let out_file_name = out_name(backend, &ctx);
    let out_path = out_dir.join(&out_file_name);
    let mut cite_args: Vec<String> = Vec::new();
    let bib_file_str = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .unwrap_or("");
    let csl_locale = cfg.values.get("csl_locale").and_then(Value::as_str);
    let link_citations = cfg
        .values
        .get("link_citations")
        .is_some_and(py_truthy);
    let lua_filter = citation_filter(&cfg)?;
    let mut bib_mode = "slide".to_string();
    let mut cites = false;
    let mut sheet_keys: Vec<String> = Vec::new();

    let mut appended_refs: Option<String> = None;
    if use_citeproc {
        if by_pandoc {
            let why = tr_text("needed for CSL citation processing (--citeproc)", &[]);
            if let Some(failed) = pandoc_missing(&[2, 11], &why) {
                return Ok(failed);
            }
            if !mdconvert::pandoc_at_least(&[2, 19, 1]) {
                return Err(BuildRefused("a pandoc without citeproc for Lua filters"));
            }
        }
        let csl_name = cfg.values.get("csl").and_then(Value::as_str);
        match templates::resolve_csl(csl_name, Some(&cfg.root), !offline) {
            Err(Refused) => {
                return Err(BuildRefused("CSL not found locally and would download"));
            }
            Ok(templates::CslOutcome::Error(msg)) => {
                return Ok(build_failed(vec![format!("{} {msg}", tag("stopped"))]));
            }
            Ok(templates::CslOutcome::Default) => {
                ctx.csl = None;
            }
            Ok(templates::CslOutcome::File(p)) => {
                ctx.csl = Some(p);
            }
        }
        bib_mode = if backend.is_slides {
            slide_bib_mode(&cfg, doc)
        } else {
            "slide".to_string()
        };
        let suppress = bib_mode == "off" || bib_mode == "sheet";
        let mut ref_title = cfg
            .values
            .get("reference_section_title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let envs = ctx
            .envs()
            .map_err(|_| BuildRefused("invalid theorem_envs"))?;
        let kinds_owned = crossref::kinds_of(Some(&envs));
        let kind_refs: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
        sheet_keys = md::cited_keys(&body, Some(&kind_refs)).into_iter().collect();
        cites = !sheet_keys.is_empty() || NOCITE_COLON_RE.is_match(&body);
        let start = preprocess::references_start(&backend.name, ctx.is_handout(), ctx.has_sessions);
        if let Some(ref rt) = ref_title
            && !suppress
            && (ctx.shift_headings < 0 || backend.places_bibliography || !start.is_empty())
            && cites
            && !REFS_DIV_RE.is_match(&body)
        {
            let hashes = "#".repeat((1 - ctx.shift_headings) as usize);
            let tail = format!("\n\n{start}{hashes} {rt} {{.unnumbered}}\n\n::: {{#refs}}\n:::\n");
            body = format!("{}{tail}", body.trim_end_matches('\n'));
            appended_refs = Some(tail);
            ref_title = None;
        }
        let cite_cache = match cache.as_deref_mut() {
            Some(pc) => pc.citation_cache(&cfg.root, &out_path, lua_filter.as_deref())?,
            None => citation_cache(&cfg.root, &out_path, lua_filter.as_deref())?,
        };
        cite_args = match mdconvert::citeproc_args(
            Path::new(bib_file_str),
            ctx.csl.as_deref(),
            csl_locale,
            ref_title.as_deref(),
            link_citations,
            suppress,
            lua_filter.as_deref(),
            Some(&cite_cache),
            None,
        ) {
            Ok(a) => a,
            Err(e) => {
                return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
            }
        };
        if lua_filter.is_some() {
            let ja_args = match cache.as_deref_mut() {
                Some(pc) => pc.ja_form_meta_args(&cfg),
                None => templates::ja_form_meta_args(&cfg),
            }
            .map_err(|_| BuildRefused("ja_form_meta_args failed"))?;
            cite_args.extend(ja_args);
        }
        cite_args.extend(citation_name_args(
            &cfg,
            doc,
            backend,
            &ctx,
            &sheet_keys,
            doc_src_text.as_deref(),
        )?);
        let bib_name = Path::new(bib_file_str)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let csl_desc = match &ctx.csl {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            None => tr_text("pandoc's default (chicago-author-date)", &[]),
        };
        let sup_tail = if suppress {
            format!(" {}", tr_text("(no bibliography list)", &[]))
        } else {
            String::new()
        };
        ctx.say(format!("{} {bib_name} + {csl_desc}{sup_tail}", tag("bib")));
    }
    let t_csl = timing.then(std::time::Instant::now);

    // ---- backend.final_markdown ------------------------------------------
    let mut script_req_saved: Option<Value> = None;
    if backend.name == "typst-notes" {
        let slides_attrs = config::backend_attrs("typst-slides")
            .ok_or(BuildRefused("missing typst-slides attrs"))?;
        let slides_stem = file_stem(slides_attrs, &ctx.doc_name, doc.part.as_deref());
        let deck_pdf = cfg
            .out_dir("typst-slides", Some(doc))
            .map_err(|_| BuildRefused("typst-slides out_dir failed"))?
            .join(format!("{slides_stem}.pdf"));
        let mut script_req = json!({
            "stage": "script",
            "body": body,
            "pages_name": format!("{}.notes.json", ctx.doc_name),
            "deck_shown": cfg.rel(&deck_pdf),
            "deck": relpath(&deck_pdf, &ctx.out_dir),
        });
        let script_ans = deck::deck(&script_req);
        script_req["body"] = Value::Null;
        for line in render_msg_array(&script_ans["report"]) {
            ctx.say(line);
        }
        body = script_ans["text"]
            .as_str()
            .map(str::to_string)
            .ok_or(BuildRefused("script stage missing text"))?;
        script_req_saved = Some(script_req);
    }
    if let Some(ref pl) = poster_layout {
        match poster::final_markdown(&body, pl.grid) {
            Ok((wrapped, cell_count)) => {
                body = wrapped;
                ctx.say(tr_tagged(
                    "poster",
                    "{n} {n|cell|cells} in a {cols}×{rows} grid",
                    &[
                        ("n", json!(cell_count)),
                        ("cols", json!(pl.grid.0)),
                        ("rows", json!(pl.grid.1)),
                    ],
                ));
            }
            Err(problem) => {
                return Ok(build_failed(vec![format!("{} {problem}", tag("stopped"))]));
            }
        }
    }

    // ---- conversion (mdconvert) ------------------------------------------
    let east_asian = cfg
        .values
        .get("east_asian_line_breaks")
        .is_some_and(py_truthy);
    if by_pandoc {
        return through_pandoc(ctx, &body, &abstract_text, &cite_args, east_asian, src, &out_path, |ctx| {
            abstract_citations(ctx, use_citeproc, lua_filter.as_deref(), doc_src_text.as_deref())
        });
    }
    let fmt = mdconvert::input_format(east_asian, &["raw_attribute"]);
    let writer = if uses_citeproc(&cfg) {
        let exts = mdconvert::typst_writer_extensions();
        if exts.contains("citations") || exts.is_empty() {
            "typst-citations"
        } else {
            "typst"
        }
    } else {
        "typst"
    };
    let base_pandoc_args = vec![
        "-f".to_string(),
        fmt.clone(),
        "-t".to_string(),
        writer.to_string(),
        "--wrap=preserve".to_string(),
        "--top-level-division=section".to_string(),
    ];
    let mut args = base_pandoc_args.clone();
    args.extend(cite_args);
    if ctx.shift_headings != 0 {
        args.push(format!("--shift-heading-level-by={}", ctx.shift_headings));
    }
    args.extend(resource_path(&ctx));

    let out_stem = out_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    remove_old_names(&ctx, &out_stem);

    let store_path = out_path.with_file_name(format!(".{out_stem}.octavo-md2typst.json"));
    let mut conv = mdconvert::run_with_pieces_cached(&body, &args, &out_dir, Some(&store_path), cache.as_deref_mut());
    // What is not read here exactly as pandoc reads it goes through pandoc whole
    let (major, minor) = backend.min_pandoc;
    let what = json!(tr_text(&backend.label, &[]));
    let why = tr_text("needed to write {what}", &[("what", what)]);
    if matches!(conv, Ok(None)) {
        if let Some(failed) = pandoc_missing(&[major, minor], &why) {
            return Ok(failed);
        }
        conv = mdconvert::pandoc_text(&body, &args, &out_dir, false).map(|t| Some(mdconvert::Converted::whole(t)));
    }
    let conv = match conv {
        Ok(Some(c)) => c,
        Ok(None) => unreachable!("pandoc answers or fails"),
        Err(e) => {
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
        }
    };
    let converted = conv.typst;
    let cite_pieces = conv.pieces;
    let t_mdconv = timing.then(std::time::Instant::now);

    // ---- rust_finish (deck stage) + prepare_source + put_text ------------
    let mut deck_req = build_deck_request(
        &ctx,
        &converted,
        poster_layout.as_ref(),
        &poster_logos,
        poster_qr_file.as_ref().map(|(n, _)| n.as_str()),
        cache.as_deref_mut(),
    )?;
    let deck_ans = deck::deck(&deck_req);
    deck_req["text"] = Value::Null;
    for line in render_msg_array(&deck_ans["report"]) {
        ctx.say(line);
    }
    let mut text = deck_ans["text"]
        .as_str()
        .map(str::to_string)
        .ok_or(BuildRefused("deck stage missing text"))?;
    let t_deck = timing.then(std::time::Instant::now);

    let root_path = typst_root_path(&cfg, &ctx.out_dir)?;
    let root_arg = relpath(&root_path, &ctx.out_dir);
    let mut precut: Option<(Vec<String>, Vec<String>)> = None;
    let mut cut_ats: Vec<usize> = Vec::new();
    let mut unmarked_precut_text: Option<String> = None;
    if backend.is_slides {
        let cont = if ctx.lang() == "ja" {
            "（続き）"
        } else {
            " (cont.)"
        };
        let resolved_out =
            py_resolve(&out_path).map_err(|_| BuildRefused("resolve out_path"))?;
        let (cut_text, mut used, done, ats) =
            slidecuts::precut_text_with_ats(&resolved_out, &root_path, cont, &text);
        used.sort();
        used.dedup();
        precut = Some((used, done));
        if !ats.is_empty() {
            unmarked_precut_text = Some(text);
            cut_ats = ats;
        }
        text = cut_text;
    }
    let t_precut = timing.then(std::time::Instant::now);

    if let Some((ref qr_name, ref qr_content)) = poster_qr_file
        && let Err(e) = put_text(&out_dir.join(qr_name), qr_content)
    {
        return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    }
    if let Err(e) = put_text(&out_path, &text) {
        return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
    }
    // Remove any stale sidecar now; a fresh sidecar is computed only if Typst typesetting fails.
    crate::linemap::remove_sidecar(&out_path);
    let t_write = timing.then(std::time::Instant::now);

    backend_check(&text, &mut ctx, cache)?;
    let t_check = timing.then(std::time::Instant::now);
    let mut outputs = vec![out_path.clone()];
    ctx.say(format!("{} {}", tag("wrote"), out_path.display()));

    // ---- paper parts -----------------------------------------------------
    if doc.profile == "paper" && !ctx.standalone() {
        ctx.counts = Some(paper_counts(&cfg, doc, &ctx)?);
        ctx.appendix_apart = appendix_apart(&cfg, doc, backend);
        if doc.appendix.is_none() && splits_appendix(&layout_text(doc, backend)) {
            let apx_file = out_dir.join(format!("appendix{}", backend.ext));
            if let Err(e) = fs::write(&apx_file, "") {
                return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
            }
            crate::linemap::remove_sidecar(&apx_file);
        }
    }

    if !ctx.standalone() {
        // flags.typ
        let flags_path = out_dir.join("flags.typ");
        let flags_text = format!(
            "// octavo build が毎回書き換える。手で直さない。\n#let anonymous = {}\n",
            if ctx.anonymous { "true" } else { "false" }
        );
        if let Err(e) = put_text(&flags_path, &flags_text) {
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
        }
        outputs.push(flags_path);

        // crossref.typ & article.typ
        let crossref_tpl = templates::read_template("typst/crossref.typ", Some(&cfg.root))
            .map_err(|_| BuildRefused("missing typst/crossref.typ"))?;
        let crossref_text = format!(
            "// octavo build が毎回書き換える。体裁を変えるなら\n// octavo template copy typst/crossref.typ\n\n{crossref_tpl}\n#let octavo-crossref = octavo-crossref-rules.with({})\n",
            paper_crossref_args(&ctx)?
        );
        let crossref_path = out_dir.join("crossref.typ");
        if let Err(e) = put_text(&crossref_path, &crossref_text) {
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
        }
        outputs.push(crossref_path);

        let article_tpl = templates::read_template("paper/article.typ", Some(&cfg.root))
            .map_err(|_| BuildRefused("missing paper/article.typ"))?;
        let article_text = format!(
            "// octavo build が毎回書き換える。体裁を変えるなら\n// octavo template copy paper/article.typ\n\n{}\n{article_tpl}",
            paper_meta(&ctx)
        );
        let article_path = out_dir.join("article.typ");
        if let Err(e) = put_text(&article_path, &article_text) {
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
        }
        outputs.push(article_path);
    }

    // ---- abstract file ---------------------------------------------------
    if abstract_text.is_empty()
        && backend.wants_abstract_file
        && !appendix
        && !ctx.standalone()
    {
        let p = out_dir.join(format!("abstract{}", backend.ext));
        if let Err(e) = fs::write(&p, "") {
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
        }
        crate::linemap::remove_sidecar(&p);
        outputs.push(p);
    }
    if !abstract_text.is_empty() && backend.wants_abstract_file && !appendix {
        let mut ab_args = base_pandoc_args;
        ab_args.extend(match abstract_citations(&ctx, use_citeproc, lua_filter.as_deref(), doc_src_text.as_deref())? {
            Ok(a) => a,
            Err(e) => return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))])),
        });
        let ab_store = out_dir.join(".abstract.octavo-md2typst.json");
        let mut converted = mdconvert::run(&abstract_text, &ab_args, &out_dir, Some(&ab_store));
        if matches!(converted, Ok(None)) {
            if let Some(failed) = pandoc_missing(&[major, minor], &why) {
                return Ok(failed);
            }
            converted = mdconvert::pandoc_text(&abstract_text, &ab_args, &out_dir, true).map(Some);
        }
        let ab_raw = match converted {
            Ok(Some(s)) => {
                let mrefs: Vec<&str> = ctx.math_macros.iter().map(String::as_str).collect();
                md::drop_output_macros(&s, &mrefs)
            }
            Ok(None) | Err(_) => abstract_text.clone(),
        };
        let ab_clean = HYPERTARGET_RE.replace_all(&ab_raw, "$1\n");
        let p = out_dir.join(format!("abstract{}", backend.ext));
        if let Err(e) = fs::write(&p, format!("{}\n", py_strip(&ab_clean))) {
            return Ok(build_failed(vec![format!("{} {e}", tag("stopped"))]));
        }
        crate::linemap::remove_sidecar(&p);
        outputs.push(p.clone());
        ctx.say(format!("{} {}", tag("abstract"), p.display()));
    }

    length_report(&mut ctx, src)?;

    let standalone = ctx.standalone();
    let is_handout = ctx.is_handout();
    let lang = ctx.lang().to_string();
    let meta_title = ctx.meta.get("title").cloned();
    let fixes = fixes_numbers(doc, backend);
    let envs_for_linemap = if fixes && !appendix {
        ctx.envs().ok()
    } else {
        None
    };
    let linemap = Some(Box::new(LineMapState {
        src: src.to_path_buf(),
        line_marks,
        fixes_numbers: fixes,
        envs: envs_for_linemap,
        prep_req,
        appended_refs,
        script_req: script_req_saved,
        poster_grid: poster_layout.as_ref().map(|p| p.grid),
        mdconvert_args: args,
        cite_pieces,
        deck_req,
        cut_ats,
        unmarked_precut_text,
    }));
    let info = CompileInfo {
        cfg: cfg.clone(),
        doc: doc.clone(),
        doc_name: ctx.doc_name,
        backend_name,
        out_dir,
        out_path,
        out_name: out_file_name,
        standalone,
        is_handout,
        appendix,
        appendix_apart: ctx.appendix_apart,
        has_inline_appendix: ctx.has_inline_appendix,
        lang,
        meta_title,
        precut,
        bib_mode,
        cites,
        use_citeproc,
        sheet_keys,
        nocite_block,
        root_arg,
        root_path,
        makes_reference_sheet: backend.makes_reference_sheet,
        speaker_notes: backend.writes_pdfpc.then_some(ctx.speaker_notes),
        linemap,
    };

    if timing {
        let ms = |a: Option<std::time::Instant>, b: Option<std::time::Instant>| -> f64 {
            match (a, b) {
                (Some(a), Some(b)) => (b - a).as_secs_f64() * 1000.0,
                _ => 0.0,
            }
        };
        let t_end = Some(std::time::Instant::now());
        eprintln!(
            "octavo build times: for_doc {:.2}, bib {:.2}, values {:.2}, early {:.2}, read_md {:.2}, session {:.2}, prep_req {:.2}, prep {:.2}, csl {:.2}, mdconv {:.2}, deck {:.2}, precut {:.2}, write {:.2}, check {:.2}, tail {:.2} (total {:.2} ms)",
            ms(t_start, t_for_doc),
            ms(t_for_doc, t_bib),
            ms(t_bib, t_values),
            ms(t_values, t_early),
            ms(t_early, t_read_md),
            ms(t_read_md, t_session),
            ms(t_session, t_prep_req),
            ms(t_prep_req, t_prep),
            ms(t_prep, t_csl),
            ms(t_csl, t_mdconv),
            ms(t_mdconv, t_deck),
            ms(t_deck, t_precut),
            ms(t_precut, t_write),
            ms(t_write, t_check),
            ms(t_check, t_end),
            ms(t_start, t_end),
        );
    }

    Ok(PreparedBuild {
        ok: true,
        outputs,
        report: ctx.report,
        info: Some(info),
        latex: None,
        needs: Vec::new(),
    })
}
