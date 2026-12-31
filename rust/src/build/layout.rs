//! What goes around the text: the layout file, citations' settings, fonts, the head of a deck.

use super::*;

pub(super) fn sync_layout(cfg: &Config, doc: &Document, ctx: &mut Ctx<'_>) -> std::io::Result<()> {
    let name = ctx.backend.main_name.as_str();
    if ctx.standalone() || name.is_empty() {
        return Ok(());
    }
    let parent = doc.src.parent().unwrap_or_else(|| Path::new(""));
    let mut src = parent.join(name);
    if doc.translation_of.is_some()
        && let Some(ref lang) = doc.lang
        && !lang.is_empty()
    {
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let own = match src.extension().and_then(|e| e.to_str()) {
            Some(ext) => src.with_file_name(format!("{stem}.{lang}.{ext}")),
            None => src.with_file_name(format!("{stem}.{lang}")),
        };
        if own.is_file() {
            src = own;
        }
    }
    let dest = ctx.out_dir.join(name);
    if !src.is_file() {
        let cmd = format!(
            "octavo new paper {}{}",
            doc.name,
            if name.ends_with(".tex") { " --tex" } else { "" }
        );
        ctx.say(tr_tagged(
            "layout",
            "no {file} beside the manuscript — add it with: {cmd}",
            &[("file", json!(cfg.rel(&src))), ("cmd", json!(cmd))],
        ));
        return Ok(());
    }
    let bytes = fs::read(&src)?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let text = if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text
    };
    put_text(&dest, &text)?;
    ctx.say(format!("{} {}", tag("layout"), cfg.rel(&src)));
    Ok(())
}

pub(super) fn slide_bib_mode(cfg: &Config, doc: &Document) -> String {
    if let Some(sb) = cfg.values.get("slides_bibliography")
        && let Some(m) = config::slide_bib(sb)
    {
        return m;
    }
    let talk = doc.profile == "slides" || (doc.derived && !doc.sessions);
    if talk {
        "off".to_string()
    } else {
        "slide".to_string()
    }
}

pub(super) fn citation_filter(cfg: &Config) -> Result<Option<PathBuf>, BuildRefused> {
    let by_lang = cfg
        .values
        .get("citations_by_language")
        .is_some_and(py_truthy);
    let locale = cfg
        .values
        .get("csl_locale")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !by_lang || !locale.starts_with("ja") {
        return Ok(None);
    }
    let path = templates::find_template("citations/japanese.lua", Some(&cfg.root))
        .ok_or(BuildRefused("missing citations/japanese.lua template"))?;
    Ok(Some(path))
}

pub(super) fn citation_cache(
    root: &Path,
    out_path: &Path,
    lua_filter: Option<&Path>,
) -> Result<mdconvert::CiteCache, BuildRefused> {
    let around = templates::find_template("citations/citecache.lua", Some(root))
        .ok_or(BuildRefused("missing citations/citecache.lua template"))?;
    let plain = templates::find_template("citations/citeproc.lua", Some(root))
        .ok_or(BuildRefused("missing citations/citeproc.lua template"))?;
    let mut h = mdconvert::Sha1::new();
    h.update(crate::VERSION.as_bytes());
    let around_bytes =
        fs::read(&around).map_err(|_| BuildRefused("unreadable citecache.lua"))?;
    h.update(&around_bytes);
    let inner = lua_filter.unwrap_or(&plain);
    let inner_bytes = fs::read(inner).map_err(|_| BuildRefused("unreadable cite filter"))?;
    h.update(&inner_bytes);
    let stem = out_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cache_path = out_path.with_file_name(format!(".{stem}.octavo-cites.json"));
    let resolved = py_resolve(&cache_path).map_err(|_| BuildRefused("resolve cite cache path"))?;
    Ok(mdconvert::CiteCache {
        path: resolved,
        around,
        plain,
        salt: h.hexdigest(),
    })
}

/// `octavo/build.py::citation_name_args`.
pub(super) fn citation_name_args(
    cfg: &Config,
    doc: &Document,
    backend: &BackendAttrs,
    ctx: &Ctx<'_>,
    cited: &[String],
    doc_src_text: Option<&str>,
) -> Result<Vec<String>, BuildRefused> {
    let mode = cfg
        .values
        .get("hyphenated_initials")
        .and_then(Value::as_str)
        .unwrap_or("first");
    let mut args = vec![
        "-M".to_string(),
        format!("octavo-hyphen-initials={mode}"),
    ];
    let mut other: Vec<String> = cfg
        .values
        .get("hyphenated_initials_by_entry")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter(|(_, v)| v.as_str() != Some(mode))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    other.sort();
    if !other.is_empty() {
        args.push("-M".to_string());
        args.push(format!("octavo-hyphen-initials-except={}", other.join(",")));
    }
    if !cited.is_empty() && fixes_numbers(doc, backend) {
        let owned;
        let raw = match doc_src_text {
            Some(s) => s,
            None => {
                owned = read_md(&doc.src)
                    .map_err(|_| BuildRefused("unreadable doc.src for cite context"))?;
                owned.as_str()
            }
        };
        let whole = match md::front_matter_end(raw) {
            Some(end) => &raw[end..],
            None => raw,
        };
        let mut keep: std::collections::HashSet<&str> =
            ["print", "doc", "typst", "pdf", doc.profile.as_str()]
                .into_iter()
                .collect();
        if ctx.anonymous {
            keep.insert("anonymous");
        }
        let filtered =
            md::filter_divs(&md::drop_references(whole), &keep, false, None, None, None);
        let envs = ctx
            .envs()
            .map_err(|_| BuildRefused("invalid theorem_envs"))?;
        let kinds_owned = crossref::kinds_of(Some(&envs));
        let kind_refs: Vec<&str> = kinds_owned.iter().map(String::as_str).collect();
        let printed = md::cited_keys(&filtered, Some(&kind_refs));
        let cited_set: BTreeSet<&str> = cited.iter().map(String::as_str).collect();
        if printed.iter().any(|k| !cited_set.contains(k.as_str())) {
            let all: Vec<&str> = printed.iter().map(String::as_str).collect();
            args.push("-M".to_string());
            args.push(format!("octavo-cite-context={}", all.join(",")));
        }
    }
    Ok(args)
}

pub(super) fn typst_numbers_sections(ctx: &Ctx<'_>) -> Result<bool, Refused> {
    if let Some(v) = ctx.cfg.values.get("number_sections")
        && !v.is_null()
    {
        return Ok(py_truthy(v));
    }
    Ok(profile_defaults(&ctx.profile)?.number_sections)
}

pub(super) const FONT_SERIF: (&str, &[&str]) = (
    "Libertinus Serif",
    &[
        "BIZ UDMincho",
        "Noto Serif CJK JP",
        "Hiragino Mincho ProN",
        "Yu Mincho",
        "Yu Gothic",
    ],
);
pub(super) const FONT_SANS: (&str, &[&str]) = (
    "Inter",
    &[
        "BIZ UDGothic",
        "Noto Sans CJK JP",
        "Hiragino Kaku Gothic ProN",
        "Yu Gothic",
    ],
);

pub(crate) const FONTS: &[(&str, &[&str])] = &[FONT_SERIF, FONT_SANS];

pub(crate) fn font_expr(lang: &str, kind: &str) -> String {
    let (latin, cjk) = if kind == "serif" { FONT_SERIF } else { FONT_SANS };
    let first = if lang == "ja" {
        format!("(name: \"{latin}\", covers: \"latin-in-cjk\")")
    } else {
        format!("\"{latin}\"")
    };
    let tail: String = cjk.iter().map(|n| format!("\"{n}\", ")).collect();
    format!("({first}, {tail})")
}

/// Build the `octavo deck` request JSON (`octavo/prepare.py::deck_request`, extended for posters).
pub(super) fn build_deck_request(
    ctx: &Ctx<'_>,
    text: &str,
    poster_layout: Option<&poster::PosterLayout>,
    poster_logos: &[String],
    poster_qr: Option<&str>,
    mut cache: Option<&mut cache::PreviewCache>,
) -> Result<Value, BuildRefused> {
    let cfg = ctx.cfg;
    let backend = ctx.backend;
    let read_tpl = |rel: &str, c: &mut Option<&mut cache::PreviewCache>| -> Result<String, Refused> {
        match c.as_deref_mut() {
            Some(pc) => pc.read_template(rel, &cfg.root),
            None => templates::read_template(rel, Some(&cfg.root)),
        }
    };
    let layout = if backend.name == "typst-poster" {
        Value::String(
            read_tpl("poster/typst-poster.typ", &mut cache)
                .map_err(|_| BuildRefused("missing poster layout template"))?,
        )
    } else if backend.is_slides {
        let rel = if backend.name == "typst-notes" {
            "slides/typst-notes.typ"
        } else {
            "slides/typst-slides.typ"
        };
        Value::String(
            read_tpl(rel, &mut cache)
                .map_err(|_| BuildRefused("missing slide layout template"))?,
        )
    } else if ctx.is_handout() {
        Value::String(
            read_tpl("handout/handout.typ", &mut cache)
                .map_err(|_| BuildRefused("missing handout layout template"))?,
        )
    } else {
        Value::Null
    };
    let crossref_tpl = read_tpl("typst/crossref.typ", &mut cache)
        .map_err(|_| BuildRefused("missing typst/crossref.typ template"))?;

    let opt_str = |k: &str| -> Value {
        match cfg.values.get(k) {
            Some(v) if py_truthy(v) => Value::String(py_str(v)),
            _ => Value::Null,
        }
    };
    let opt_raw = |k: &str| -> Value {
        match cfg.values.get(k) {
            Some(v) if py_truthy(v) => v.clone(),
            _ => Value::Null,
        }
    };

    let mut meta = Map::new();
    let meta_keys: &[&str] = if backend.name == "typst-poster" {
        &[
            "title",
            "subtitle",
            "author",
            "institute",
            "affiliation",
            "event",
            "date",
            "qr_label",
        ]
    } else {
        &["title", "subtitle", "author", "institute", "date"]
    };
    for &k in meta_keys {
        if let Some(v) = ctx.meta.get(k) {
            meta.insert(k.to_string(), v.clone());
        }
    }
    let entries: Vec<String> = match &ctx.sorted_entries {
        Some(k) => (**k).clone(),
        None => {
            let mut k: Vec<String> = ctx.entries.keys().cloned().collect();
            k.sort();
            k
        }
    };

    let envs = ctx
        .envs()
        .map_err(|_| BuildRefused("invalid theorem_envs"))?;
    let mut kinds: Vec<String> = envs
        .iter()
        .filter_map(|(_, e)| e.counter.clone())
        .filter(|c| !c.is_empty())
        .collect();
    kinds.sort();
    kinds.dedup();

    let mut fixed_sorted = Map::new();
    let mut fkeys: Vec<&String> = ctx.fixed_numbers.keys().collect();
    fkeys.sort();
    for k in fkeys {
        fixed_sorted.insert(k.clone(), ctx.fixed_numbers[k].clone());
    }

    let numbers_sections = typst_numbers_sections(ctx)
        .map_err(|_| BuildRefused("invalid profile for numbers_sections"))?;
    let toc = ctx
        .profile_opt("toc")
        .map_err(|_| BuildRefused("invalid profile for toc"))?;

    let poster_val = match poster_layout {
        Some(pl) => json!({
            "width": pl.paper.0,
            "height": pl.paper.1,
            "columns": pl.grid.0,
            "rows": pl.rows,
            "logos": poster_logos,
            "qr": poster_qr.map(typst_string).unwrap_or_else(|| "none".to_string()),
        }),
        None => Value::Null,
    };

    Ok(json!({
        "text": text,
        "backend": {
            "name": backend.name,
            "is_slides": backend.is_slides,
            "native_citations": !uses_citeproc(cfg),
        },
        "cfg": {
            "anonymous_drop_meta": cfg.values.get("anonymous_drop_meta").and_then(Value::as_array).cloned().unwrap_or_default(),
            "slides_numbering": opt_str("slides_numbering"),
            "slides_accent": opt_str("slides_accent"),
            "slides_aspect": cfg.values.get("slides_aspect").map(py_str).unwrap_or_default(),
            "slides_section_slides": cfg.values.get("slides_section_slides").is_some_and(py_truthy),
            "slides_running_header": cfg.values.get("slides_running_header").is_some_and(py_truthy),
            "slides_font": opt_raw("slides_font"),
            "poster_font": opt_raw("poster_font"),
            "font": opt_raw("font"),
            "fontsize": cfg.values.get("fontsize").map(py_str).unwrap_or_default(),
            "toc_depth": cfg.values.get("toc_depth").and_then(Value::as_i64).unwrap_or(2),
            "pagebreak": opt_raw("pagebreak"),
        },
        "poster": poster_val,
        "ctx": {
            "lang": ctx.lang(),
            "meta": meta,
            "anonymous": ctx.anonymous,
            "is_handout": ctx.is_handout(),
            "standalone": ctx.standalone(),
            "has_sessions": ctx.has_sessions,
            "toc": toc,
            "numbers_sections": numbers_sections,
            "math_macros": ctx.math_macros,
            "entries": entries,
            "slide_level": ctx.slide_level,
            "shift_headings": ctx.shift_headings,
            "crossref_section": ctx.crossref_section,
            "crossref_preset": ctx.crossref_preset,
            "numbering_mode": ctx.numbering_mode(),
            "first_section": ctx.first_section(),
            "theorem_kinds": kinds,
            "fixed_numbers": fixed_sorted,
        },
        "fonts": {
            "sans": [FONT_SANS.0, FONT_SANS.1],
        },
        "templates": {
            "layout": layout,
            "crossref": crossref_tpl,
        },
    }))
}

/// Apply `preprocess` answer to `ctx`, returning `(body, abstract)`.
pub(super) fn apply_preprocess_answer(
    ctx: &mut Ctx<'_>,
    ans: &Value,
) -> Result<(String, String), BuildRefused> {
    let c = &ans["ctx"];
    ctx.meta = c["meta"].as_object().cloned().unwrap_or_default();
    ctx.has_sessions = c["has_sessions"].as_bool().unwrap_or(false);
    let mut crossrefs = Vec::new();
    if let Some(map) = c["crossrefs"].as_object() {
        for (k, v) in map {
            let item: Item =
                serde_json::from_value(v.clone()).map_err(|_| BuildRefused("bad crossref item"))?;
            crossrefs.push((k.clone(), item));
        }
    }
    ctx.crossrefs = crossrefs;
    ctx.crossref_local = c["crossref_local"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    ctx.shift_headings = c["shift_headings"].as_i64().unwrap_or(-1);
    ctx.has_inline_appendix = c["has_inline_appendix"].as_bool().unwrap_or(false);
    ctx.speaker_notes = c["speaker_notes"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    for line in render_msg_array(&ans["report"]) {
        ctx.say(line);
    }
    let body = ans["body"]
        .as_str()
        .map(str::to_string)
        .ok_or(BuildRefused("missing preprocess body"))?;
    let abs = ans["abstract"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_default();
    Ok((body, abs))
}
