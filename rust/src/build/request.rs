//! What the text work (`prepare/`) is asked for a manuscript, and what is taken from its answer.

use super::*;

pub(super) fn merge_crossrefs(dst: &mut Vec<(String, Item)>, src: Vec<(String, Item)>) {
    for (k, it) in src {
        match dst.iter_mut().find(|(ek, _)| *ek == k) {
            Some(entry) => entry.1 = it,
            None => dst.push((k, it)),
        }
    }
}

pub(super) fn sibling_crossrefs(ctx: &mut Ctx<'_>) -> Result<(), Refused> {
    let val_cfg = values_cfg(ctx.cfg)?;
    let keep_owned = ctx.keep_classes();
    let keep: HashSet<&str> = keep_owned.iter().map(String::as_str).collect();
    let abstract_opt = ctx.profile_opt("abstract")?;

    let prepared = |path: &Path, is_appendix: bool| -> Result<String, Refused> {
        let text = read_md(path)?;
        let (_, mut body) = md::split_front_matter(&text);
        body = md::drop_math_macros(&md::drop_references(&body));
        if abstract_opt && !is_appendix {
            body = md::split_abstract(&body).1;
        }
        if ctx.doc.profile == "paper" && !ctx.doc.derived && !is_appendix {
            body = md::strip_title_block(&body);
        }
        let src_dir = path.parent().unwrap_or_else(|| Path::new(""));
        body = md::rebase_links(&body, src_dir, &ctx.out_dir);
        let (body, _) = prep_values::substitute(&body, &ctx.values, &val_cfg, None);
        Ok(md::filter_divs(
            &body,
            &keep,
            ctx.backend.keeps_notes,
            None,
            None,
            None,
        ))
    };

    let mode = ctx.numbering_mode();
    let envs = ctx.envs()?;
    let first = ctx.first_section();

    if let Some(ref part) = ctx.doc.part
        && !ctx.appendix
    {
        let whole = read_md(&ctx.doc.src)?;
        let (before, own) = md::session_start_sections(&whole, part);
        if own {
            ctx.crossref_preset = before as i64;
        } else if before > 0 {
            ctx.crossref_section = Some(before as i64 + first - 1);
        }
        let text = prepared(&ctx.doc.src, false)?;
        ctx.crossrefs =
            crossref::number(&text, &mode, false, None, None, first, Some(&envs)).labels_ordered();
        ctx.theorem_blocks = theorems::collect(&[(text, false)], &envs, &mode, first);
        return Ok(());
    }

    let main_src = if ctx.appendix {
        ctx.doc.appendix.as_deref().ok_or(Refused)?
    } else {
        ctx.doc.src.as_path()
    };
    let mut sources = vec![(prepared(main_src, ctx.appendix)?, ctx.appendix)];
    let other = if ctx.appendix {
        Some(ctx.doc.src.as_path())
    } else {
        ctx.doc.appendix.as_deref()
    };
    if ctx.doc.profile == "paper"
        && let Some(other_path) = other
        && other_path.is_file()
    {
        let text = prepared(other_path, !ctx.appendix)?;
        sources.push((text.clone(), !ctx.appendix));
        sources.sort_by_key(|(_, is_apx)| *is_apx);
        let items = crossref::number(&text, &mode, !ctx.appendix, None, None, 1, Some(&envs))
            .labels_ordered();
        let layout = layout_text(ctx.doc, ctx.backend);
        if includes_appendix(&layout, ctx.backend) && !appendix_apart(ctx.cfg, ctx.doc, ctx.backend) {
            for (k, _) in &items {
                ctx.crossref_local.insert(k.clone());
            }
        }
        ctx.crossrefs = items;
    }
    ctx.theorem_blocks = theorems::collect(&sources, &envs, &mode, first);
    Ok(())
}

pub(super) fn handout_numbers(ctx: &Ctx<'_>, envs: &[(String, Env)]) -> Result<Vec<(String, Item)>, Refused> {
    let whole = read_md(&ctx.doc.src)?;
    let (_, body) = md::split_front_matter(&whole);
    let body = md::drop_math_macros(&md::drop_references(&body));
    let body = crossref::autolabel(&body, Some(envs));
    let mut keep: HashSet<&str> = ["print", "doc", "typst", "pdf", ctx.doc.profile.as_str()].into();
    if ctx.anonymous {
        keep.insert("anonymous");
    }
    let body = md::filter_divs(&body, &keep, false, None, None, None);
    let cn = ctx
        .cfg
        .values
        .get("crossref_numbering")
        .and_then(Value::as_str);
    let mode = config::numbering(cn, &ctx.doc.profile);
    Ok(
        crossref::number(&body, &mode, false, None, None, ctx.first_section(), Some(envs))
            .labels_ordered(),
    )
}

/// Build the `octavo prepare` request JSON.
pub(super) fn build_request(ctx: &Ctx<'_>, raw: &str, today: &str) -> Result<Value, Refused> {
    let cfg = ctx.cfg;
    let doc = ctx.doc;
    let backend = ctx.backend;

    let front = md::parse_front_matter(raw);
    let mut meta = cfg
        .values
        .get("meta")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (k, v) in &doc.meta {
        meta.insert(k.clone(), v.clone());
    }
    for (k, v) in front {
        meta.insert(k, v);
    }
    let cfg_lang = cfg
        .values
        .get("lang")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let lang = match meta.get("lang").filter(|v| py_truthy(v)) {
        Some(v) => py_str(v).chars().take(2).collect::<String>(),
        None => cfg_lang.to_string(),
    };

    let cfg_envs = cfg.values.get("theorem_envs").and_then(Value::as_object);
    let envs = crossref::theorem_envs(cfg_envs, &lang).ok_or(Refused)?;

    let poscite_lang = cfg
        .values
        .get("poscite_lang")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&lang);
    let mut poscite = Map::new();
    for cap in POSCITE_RE.captures_iter(raw) {
        let key = cap.get(1).unwrap().as_str();
        if poscite.contains_key(key) {
            continue;
        }
        let val = match ctx.entries.get(key).and_then(Value::as_object) {
            Some(entry) => Value::String(bib::possessive(entry, poscite_lang)),
            None => Value::Null,
        };
        poscite.insert(key.to_string(), val);
    }

    // the citations inside `::: notes`, as author and year (prepare/pdfpc.rs)
    let mut cite_names = Map::new();
    if backend.writes_pdfpc && raw.contains("notes") {
        let kinds_owned = crossref::kinds_of(Some(&envs));
        let kinds: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
        for key in md::cited_keys(raw, Some(&kinds)) {
            if let Some(e) = ctx.entries.get(&key).and_then(Value::as_object) {
                let names = json!([
                    bib::narrative_authors(e, poscite_lang),
                    bib::possessive(e, poscite_lang),
                    bib::year(e)
                ]);
                cite_names.insert(key, names);
            }
        }
    }

    let select = match &backend.select_mark {
        Some((key, mark, keep_also))
            if cfg.values.get(key).and_then(Value::as_str) == Some("marked") =>
        {
            json!({
                "mark": mark,
                "keep_also": keep_also,
                "key": key,
            })
        }
        _ => Value::Null,
    };

    let figure_dir_raw = cfg
        .values
        .get("figure_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let figure_dir_path = Path::new(figure_dir_raw);
    let figure_dir_resolved = py_resolve(figure_dir_path)?;
    let table_dir_raw = cfg
        .values
        .get("table_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let table_dir_path = Path::new(table_dir_raw);
    let table_src_dir = cfg
        .values
        .get("table_src_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let out_dir_resolved = py_resolve(&ctx.out_dir)?;

    let notes_wrap = backend
        .notes_wrap
        .as_ref()
        .map(|(a, b)| json!([a, b]))
        .unwrap_or(Value::Null);

    let cfg_meta = cfg
        .values
        .get("meta")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let anonymous_drop_meta = cfg
        .values
        .get("anonymous_drop_meta")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut values_map = Map::new();
    for (k, v) in &ctx.values {
        values_map.insert(k.clone(), serde_json::to_value(v).map_err(|_| Refused)?);
    }

    let mut crossrefs_map = Map::new();
    for (k, it) in &ctx.crossrefs {
        crossrefs_map.insert(k.clone(), serde_json::to_value(it).map_err(|_| Refused)?);
    }

    let envs_json: Vec<Value> = envs
        .iter()
        .map(|(k, e)| json!([k, e]))
        .collect();

    let theorem_blocks_json: Vec<Value> = ctx
        .theorem_blocks
        .iter()
        .map(|b| serde_json::to_value(b).map_err(|_| Refused))
        .collect::<Result<_, _>>()?;

    let keep_classes: Vec<String> = ctx.keep_classes().into_iter().collect();
    let crossref_local: Vec<String> = ctx.crossref_local.iter().cloned().collect();

    Ok(json!({
        "raw": raw,
        "today": today,
        "backend": {
            "name": backend.name,
            "is_slides": backend.is_slides,
            "keeps_notes": backend.keeps_notes,
            "notes_wrap": notes_wrap,
            "notes_mark": backend.notes_mark,
            "writes_pdfpc": backend.writes_pdfpc,
            "tidy_headings": backend.tidy_headings,
            "wants_abstract_file": backend.wants_abstract_file,
            "select": select,
            "figure_box": backend.figure_box,
            "figure_ext": figure_ext(backend, cfg),
            "table_ext": backend.table_ext,
            "uses_citeproc": backend.pandoc_to != "typst" || uses_citeproc(cfg),
            "figure_captions": cfg.values.get("beamer_figure_captions").is_some_and(py_truthy),
        },
        "doc": {
            "profile": doc.profile,
            "derived": doc.derived,
            "part": doc.part,
        },
        "cfg": {
            "meta": cfg_meta,
            "lang": cfg_lang,
            "date_format": cfg.values.get("date_format").cloned().unwrap_or(Value::Null),
            "slide_deeper_headings": cfg.values.get("slide_deeper_headings").cloned().unwrap_or(Value::Null),
            "slides_numbering": cfg.values.get("slides_numbering").is_some_and(py_truthy),
            "pagebreak": cfg.values.get("pagebreak").cloned().unwrap_or(Value::Null),
            "appendix_after_references": cfg.values.get("appendix_after_references").is_some_and(py_truthy),
            "typst_citations": cfg.values.get("typst_citations").cloned().unwrap_or(Value::Null),
            "reference_section_title": cfg.values.get("reference_section_title").cloned().unwrap_or(Value::Null),
            "anonymous_drop_meta": anonymous_drop_meta,
            "values_dir": values_dir,
            "value_thousands_sep": cfg.values.get("value_thousands_sep").is_some_and(py_truthy),
            "value_float_format": cfg.values.get("value_float_format").cloned().unwrap_or(Value::Null),
            "figure_width": cfg.values.get("figure_width").cloned().unwrap_or(Value::Null),
            "root": cfg.root.to_string_lossy().into_owned(),
            "figure_dir": figure_dir_resolved.to_string_lossy().into_owned(),
            "table_dir": table_dir_raw,
            "figure_files": dir_file_names(figure_dir_path),
            "table_files": dir_file_names(table_dir_path),
            "table_src_dir": table_src_dir,
        },
        "ctx": {
            "doc_meta": doc.meta,
            "out_dir": ctx.out_dir.to_string_lossy().into_owned(),
            "out_dir_resolved": out_dir_resolved.to_string_lossy().into_owned(),
            "profile": ctx.profile,
            "appendix": ctx.appendix,
            "anonymous": ctx.anonymous,
            "citations": ctx.citations,
            "values": values_map,
            "keep_classes": keep_classes,
            "abstract": ctx.profile_opt("abstract")?,
            "standalone": ctx.standalone(),
            "is_handout": ctx.is_handout(),
            "numbering_mode": ctx.numbering_mode(),
            "first_section": ctx.first_section(),
            "section_start": ctx.section_start(),
            "section_before": ctx.section_before(),
            "crossref_section": ctx.crossref_section,
            "crossrefs": crossrefs_map,
            "crossref_local": crossref_local,
            "slide_level": ctx.slide_level,
            "math_macros": ctx.math_macros,
            "envs": envs_json,
            "theorem_blocks": theorem_blocks_json,
            "poscite": poscite,
            "cite_names": cite_names,
        },
    }))
}

/// Build the `stage: "session"` request JSON.
pub(super) fn build_session_request(ctx: &Ctx<'_>, whole: &str, today: &str) -> Result<Value, Refused> {
    let mut req = build_request(ctx, whole, today)?;
    let cfg = ctx.cfg;
    let doc = ctx.doc;
    let backend = ctx.backend;

    let cn = cfg
        .values
        .get("crossref_numbering")
        .and_then(Value::as_str);
    let cfg_slide_level = match cfg.values.get("slide_level") {
        Some(v) if py_truthy(v) => v.clone(),
        _ => Value::Null,
    };
    let src_dir = doc
        .src
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let src_name = doc
        .src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let paper_appendix = doc.part.is_none()
        && doc.profile == "paper"
        && doc.appendix.as_deref().is_some_and(Path::is_file);

    let obj = req.as_object_mut().ok_or(Refused)?;
    obj.insert("stage".to_string(), Value::String("session".to_string()));
    obj.insert(
        "session".to_string(),
        json!({
            "part": doc.part,
            "fixes_numbers": fixes_numbers(doc, backend),
            "handout_numbering": config::numbering(cn, &doc.profile),
            "cfg_slide_level": cfg_slide_level,
            "src_dir": src_dir,
            "src_name": src_name,
            "paper_appendix": paper_appendix,
        }),
    );
    Ok(req)
}

/// Apply the in-process `session` stage answer to `ctx`, returning `raw`
///.
pub(super) fn apply_session_answer(ctx: &mut Ctx<'_>, ans: &Value) -> Result<String, Refused> {
    let c = &ans["ctx"];
    ctx.slide_level = c["slide_level"].as_u64().map(|n| n as usize);
    ctx.crossref_preset = c["crossref_preset"].as_i64().unwrap_or(0);
    ctx.crossref_section = c["crossref_section"].as_i64();

    let mut crossrefs = Vec::new();
    if let Some(map) = c["crossrefs"].as_object() {
        for (k, v) in map {
            let item: Item = serde_json::from_value(v.clone()).map_err(|_| Refused)?;
            crossrefs.push((k.clone(), item));
        }
    }
    ctx.crossrefs = crossrefs;

    let mut blocks = Vec::new();
    if let Some(arr) = c["theorem_blocks"].as_array() {
        for v in arr {
            let b: Block = serde_json::from_value(v.clone()).map_err(|_| Refused)?;
            blocks.push(b);
        }
    }
    ctx.theorem_blocks = blocks;

    ctx.fixed_numbers = c["fixed_numbers"]
        .as_object()
        .cloned()
        .unwrap_or_default();

    ans["raw"].as_str().map(str::to_string).ok_or(Refused)
}

/// Produce the `octavo prepare` requests (`"session"` and/or `"preprocess"`) that Python's
/// `octavo/build.py::_build_one` sends for a Typst build.
#[allow(clippy::too_many_arguments)]
pub fn requests(
    config_path: &Path,
    doc_name: &str,
    target: &str,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    offline: bool,
    today: &str,
) -> Result<Vec<(String, Value)>, Refused> {
    let backend_name = config::backend_of(target).ok_or(Refused)?;
    if !RUST_BACKENDS.contains(&backend_name) {
        return Err(Refused);
    }
    let backend = config::backend_attrs(backend_name).ok_or(Refused)?;

    let base_cfg = config::load(Some(config_path))?;
    let doc = base_cfg.document(doc_name)?;

    let src = if appendix {
        doc.appendix.as_deref().ok_or(Refused)?
    } else {
        doc.src.as_path()
    };
    if !src.is_file() {
        return Err(Refused);
    }

    let cfg = base_cfg.for_document(&doc)?;
    let out_dir = cfg.out_dir(backend_name, Some(&doc))?;

    let bib_path = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let entries = match bib_path {
        Some(ref p) => bib::parse(p),
        None => bib::Entries::new(),
    };
    let values_dir = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or(Refused)?;
    let (loaded_values, _) = values::load(Path::new(values_dir));

    let mut raw = read_md(src)?;

    // Math macros are shared between body and appendix (collected before session splitting).
    let mut macro_texts = Vec::new();
    if doc.src.exists() {
        macro_texts.push(read_md(&doc.src)?);
    }
    if let Some(ref apx) = doc.appendix
        && apx.exists()
    {
        macro_texts.push(read_md(apx)?);
    }
    let macro_refs: Vec<&str> = macro_texts.iter().map(String::as_str).collect();
    let math_macros = md::math_macros(&macro_refs);

    let mut ctx = Ctx {
        cfg: &cfg,
        backend,
        doc: &doc,
        doc_name: if appendix {
            format!("{}-appendix", doc.name)
        } else {
            doc.name.clone()
        },
        out_dir,
        profile: doc.profile.clone(),
        appendix,
        anonymous,
        citations,
        _offline: offline,
        meta: Map::new(),
        entries: Arc::new(entries),
        sorted_entries: None,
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
        math_macros,
        slide_level: None,
        fixed_numbers: Map::new(),
        speaker_notes: Vec::new(),
    };

    let mut out: Vec<(String, Value)> = Vec::new();
    let mut session_applied = false;

    if !appendix && backend.is_slides {
        let session_req = build_session_request(&ctx, &raw, today)?;
        let ans = preprocess::session(&session_req);
        out.push(("session".to_string(), session_req));
        if ans.get("refused") != Some(&Value::Bool(true)) {
            if ans.get("ok") == Some(&Value::Bool(false)) {
                return Ok(out);
            }
            raw = apply_session_answer(&mut ctx, &ans)?;
            session_applied = true;
        }
    }

    if !session_applied {
        sibling_crossrefs(&mut ctx)?;
        if fixes_numbers(&doc, backend) && !appendix {
            let envs = ctx.envs()?;
            raw = crossref::autolabel(&raw, Some(&envs));
            let handout = handout_numbers(&ctx, &envs)?;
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
            let Some(cut) = md::section_part(&raw, part) else {
                return Ok(out);
            };
            raw = cut;
        }
        let src_dir = src.parent().unwrap_or_else(|| Path::new(""));
        raw = md::rebase_links(&raw, src_dir, &ctx.out_dir);
    }

    let prep_req = build_request(&ctx, &raw, today)?;
    out.push(("preprocess".to_string(), prep_req));
    Ok(out)
}
