//! What is checked once an output is written: files that are missing, bold and italics that did not work.

use super::*;

pub(super) const FIG_EXT_TRY: &[&str] = &[".pdf", ".png", ".jpg", ".jpeg", ".svg", ".eps"];

pub(super) fn ref_resolves(out_dir: &Path, r: &str) -> bool {
    if r.starts_with('/') || r.starts_with("data:") || r.contains("://") {
        return true;
    }
    let p = out_dir.join(r);
    if p.extension().is_some() {
        return p.exists();
    }
    FIG_EXT_TRY
        .iter()
        .any(|ext| p.with_extension(&ext[1..]).exists())
}

pub(super) fn asset_mark(p: &Path) -> String {
    let word = if p.exists() {
        tr_text("OK", &[])
    } else {
        tr_text("MISSING", &[])
    };
    format!("  {word}   ")
}

pub(super) fn check_assets(ctx: &mut Ctx<'_>, tables: Vec<String>, figures: Vec<String>, refs: Vec<String>) {
    let table_dir = PathBuf::from(
        ctx.cfg
            .values
            .get("table_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let figure_dir = PathBuf::from(
        ctx.cfg
            .values
            .get("figure_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let fig_ext = figure_ext(ctx.backend, ctx.cfg);
    let table_ext = ctx.backend.table_ext.as_str();

    let mut miss = 0usize;

    let uniq_tables: BTreeSet<String> = tables.into_iter().collect();
    for name in uniq_tables {
        let p = table_dir.join(format!("{name}{table_ext}"));
        if !p.exists() {
            miss += 1;
        }
        let parent = p
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let fname = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ctx.say(format!("{}{parent}/{fname}", asset_mark(&p)));
    }

    let uniq_figures: BTreeSet<String> = figures.into_iter().collect();
    for f in uniq_figures {
        let stem = Path::new(&f)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let p = figure_dir.join(format!("{stem}{fig_ext}"));
        if !p.exists()
            && refs.iter().any(|r| {
                Path::new(r).file_name() == Path::new(&f).file_name()
                    && ref_resolves(&ctx.out_dir, r)
            })
        {
            continue;
        }
        if !p.exists() {
            miss += 1;
        }
        let parent = p
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let fname = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ctx.say(format!("{}{parent}/{fname}", asset_mark(&p)));
    }

    if miss > 0 {
        ctx.say(tr_tagged(
            "assets",
            "{n} missing — typesetting will fail as it is",
            &[("n", json!(miss))],
        ));
    }

    let broken: BTreeSet<String> = refs
        .into_iter()
        .filter(|r| !ref_resolves(&ctx.out_dir, r))
        .collect();
    let dir_name = ctx
        .out_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    for r in &broken {
        ctx.say(format!(
            "  {}",
            tr_text(
                "unresolved {ref} — not reachable from the output ({dir}/)",
                &[("ref", json!(r)), ("dir", json!(dir_name))],
            )
        ));
    }
    if !broken.is_empty() {
        ctx.say(tr_tagged(
            "assets",
            "{n} {n|reference points|references point} nowhere — typesetting will fail as it is",
            &[("n", json!(broken.len()))],
        ));
    }
}

pub(super) fn is_word_or_hyphen(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_' || c == '-'
    } else {
        let mut buf = [0u8; 4];
        WORD_CHAR_RE.is_match(c.encode_utf8(&mut buf))
    }
}

pub(super) fn count_cjk_uncommented(text: &str, suffix: &str) -> usize {
    let mark = if suffix == ".tex" { "%" } else { "//" };
    text.split('\n')
        .filter(|l| !l.trim_start_matches(is_py_ws).starts_with(mark) && md::has_cjk(l))
        .count()
}

pub(super) fn check_cjk(
    typ: &str,
    ctx: &mut Ctx<'_>,
    table_suffix: &str,
    hint: &str,
    template_rels: &[&str],
    mut cache: Option<&mut cache::PreviewCache>,
) -> Result<(), BuildRefused> {
    let mut text = std::borrow::Cow::Borrowed(typ);
    for &rel in template_rels {
        let tpl = match cache.as_deref_mut() {
            Some(pc) => pc.read_template(rel, &ctx.cfg.root),
            None => templates::read_template(rel, Some(&ctx.cfg.root)),
        }
        .map_err(|_| BuildRefused("missing template for check_cjk"))?;
        let trimmed = tpl.trim_end_matches(is_py_ws);
        if !trimmed.is_empty() && text.contains(trimmed) {
            text = std::borrow::Cow::Owned(text.replace(trimmed, ""));
        }
    }
    let hit_count = count_cjk_uncommented(&text, table_suffix);

    let tdir = PathBuf::from(
        ctx.cfg
            .values
            .get("table_dir")
            .and_then(Value::as_str)
            .unwrap_or(""),
    );
    let tbls = match cache {
        Some(pc) => pc.table_cjk(&tdir, table_suffix),
        None => {
            let mut tbls = Vec::new();
            if tdir.is_dir()
                && let Ok(entries) = fs::read_dir(&tdir)
            {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file()
                        && let Some(name) = p.file_name().and_then(|n| n.to_str())
                        && name.ends_with(table_suffix)
                        && let Ok(bytes) = fs::read(&p)
                    {
                        let content = String::from_utf8_lossy(&bytes);
                        let norm = if content.contains('\r') {
                            std::borrow::Cow::Owned(
                                content.replace("\r\n", "\n").replace('\r', "\n"),
                            )
                        } else {
                            content
                        };
                        if count_cjk_uncommented(&norm, table_suffix) > 0 {
                            tbls.push(name.to_string());
                        }
                    }
                }
            }
            tbls.sort();
            tbls
        }
    };

    if hit_count > 0 || !tbls.is_empty() {
        ctx.say(tr_tagged(
            "CJK",
            "{lines} {lines|line|lines} of text / {files} table {files|file|files} — {hint}",
            &[
                ("lines", json!(hit_count)),
                ("files", json!(tbls.len())),
                ("hint", json!(hint)),
            ],
        ));
    }
    Ok(())
}

pub(super) fn backend_check(
    typ: &str,
    ctx: &mut Ctx<'_>,
    cache: Option<&mut cache::PreviewCache>,
) -> Result<(), BuildRefused> {
    match ctx.backend.name.as_str() {
        "typst" => {
            let mut tables: Vec<String> = Vec::new();
            let mut figures: Vec<String> = Vec::new();
            let mut refs: Vec<String> = Vec::new();
            if typ.contains("image(\"") {
                for c in TYPST_IMAGE_FIG_RE.captures_iter(typ) {
                    figures.push(c[1].to_string());
                }
                for c in TYPST_IMAGE_REF_RE.captures_iter(typ) {
                    refs.push(c[1].to_string());
                }
            }
            if typ.contains("include \"") {
                for c in TYPST_INCLUDE_RAW_RE.captures_iter(typ) {
                    let m = c.get(0).unwrap();
                    if typ[..m.start()].chars().next_back().is_some_and(is_word_or_hyphen) {
                        continue;
                    }
                    let path = &c[1];
                    refs.push(path.to_string());
                    if let Some(tc) = TYPST_INCLUDE_TBL_TAIL_RE.captures(path) {
                        tables.push(tc[1].to_string());
                    }
                }
            }
            check_assets(ctx, tables, figures, refs);
            let mut tpls: Vec<&str> = Vec::new();
            if ctx.standalone() {
                tpls.push("typst/crossref.typ");
                if ctx.is_handout() {
                    tpls.push("handout/handout.typ");
                }
            }
            check_cjk(
                typ,
                ctx,
                ".typ",
                &tr_text(
                    "main.typ must set a CJK font (check it is installed with: octavo doctor)",
                    &[],
                ),
                &tpls,
                cache,
            )?;
        }
        "typst-slides" | "typst-slides-handout" => {
            let mut figures: Vec<String> = Vec::new();
            let mut refs: Vec<String> = Vec::new();
            if typ.contains("image(\"") {
                for c in TYPST_IMAGE_FIG_RE.captures_iter(typ) {
                    figures.push(c[1].to_string());
                }
                for c in TYPST_IMAGE_REF_RE.captures_iter(typ) {
                    refs.push(c[1].to_string());
                }
            }
            check_assets(ctx, Vec::new(), figures, refs);
            check_cjk(
                typ,
                ctx,
                ".typ",
                &tr_text(
                    "the CJK font in slides_font must be installed (check with: octavo doctor)",
                    &[],
                ),
                &["slides/typst-slides.typ", "typst/crossref.typ"],
                cache,
            )?;
            let level: usize = SLIDE_LEVEL_RE
                .captures(typ)
                .and_then(|c| c[1].parse().ok())
                .unwrap_or(1);
            let slides = typ
                .split('\n')
                .filter(|l| deck::heading_level(l) == Some(level))
                .count();
            ctx.say(tr_tagged(
                "slides",
                "{n} {n|slide|slides} (title and section slides not counted)",
                &[("n", json!(slides))],
            ));
        }
        "typst-notes" => {
            check_cjk(
                typ,
                ctx,
                ".typ",
                &tr_text(
                    "the CJK font in slides_font must be installed (check with: octavo doctor)",
                    &[],
                ),
                &["slides/typst-notes.typ", "typst/crossref.typ"],
                cache,
            )?;
        }
        "typst-poster" => {
            let mut tables: Vec<String> = Vec::new();
            let mut figures: Vec<String> = Vec::new();
            let mut refs: Vec<String> = Vec::new();
            if typ.contains("image(\"") {
                for c in TYPST_POSTER_FIG_RE.captures_iter(typ) {
                    figures.push(c[1].to_string());
                }
                for c in TYPST_IMAGE_REF_RE.captures_iter(typ) {
                    refs.push(c[1].to_string());
                }
            }
            if typ.contains("include \"") {
                for c in TYPST_INCLUDE_RAW_RE.captures_iter(typ) {
                    let m = c.get(0).unwrap();
                    if typ[..m.start()].chars().next_back().is_some_and(is_word_or_hyphen) {
                        continue;
                    }
                    let path = &c[1];
                    if let Some(tc) = TYPST_INCLUDE_TBL_TAIL_RE.captures(path) {
                        tables.push(tc[1].to_string());
                    }
                }
            }
            check_assets(ctx, tables, figures, refs);
            check_cjk(
                typ,
                ctx,
                ".typ",
                &tr_text(
                    "the CJK font in poster_font must be installed (check with: octavo doctor)",
                    &[],
                ),
                &["poster/typst-poster.typ", "typst/crossref.typ"],
                cache,
            )?;
        }
        _ => {}
    }
    Ok(())
}
