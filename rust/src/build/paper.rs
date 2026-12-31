//! A paper's own parts: counts, the title block, cross-references.

use super::*;

pub(super) fn paper_counts(cfg: &Config, doc: &Document, ctx: &Ctx<'_>) -> Result<Vec<(&'static str, usize)>, BuildRefused> {
    let whole = read_md(&doc.src).map_err(|_| BuildRefused("unreadable paper source"))?;
    let (_, raw) = md::split_front_matter(&whole);
    let val_cfg = values_cfg(cfg).map_err(|_| BuildRefused("invalid values_cfg"))?;
    let (subbed, _) = prep_values::substitute(&raw, &ctx.values, &val_cfg, None);
    let raw = md::drop_math_macros(&subbed);
    let (abstract_text, mut body) = md::split_abstract(&md::drop_references(&raw));
    if !doc.derived {
        body = md::strip_title_block(&body);
    }
    let bare = md::drop_footnotes(&body);
    let envs = ctx
        .envs()
        .map_err(|_| BuildRefused("invalid theorem_envs"))?;
    let items = crossref::number(&body, &ctx.numbering_mode(), false, None, None, 1, Some(&envs)).items;
    let figs = items.iter().filter(|i| i.kind == "fig").count();
    let tbls = items.iter().filter(|i| i.kind == "tbl").count();
    Ok(vec![
        ("chars", md::char_count(&bare)),
        ("chars-notes", md::char_count(&body)),
        ("words", md::word_count(&bare).0),
        ("words-notes", md::word_count(&body).0),
        (
            "abstract-chars",
            if abstract_text.is_empty() {
                0
            } else {
                md::char_count(&abstract_text)
            },
        ),
        (
            "abstract-words",
            if abstract_text.is_empty() {
                0
            } else {
                md::word_count(&abstract_text).0
            },
        ),
        ("figures", figs),
        ("tables", tbls),
    ])
}

pub(super) fn paper_meta(ctx: &Ctx<'_>) -> String {
    let counts = match &ctx.counts {
        Some(c) if !c.is_empty() => {
            let parts: Vec<String> = c.iter().map(|(k, v)| format!("{k}: {v}")).collect();
            format!("({})", parts.join(", "))
        }
        _ => "none".to_string(),
    };
    let drop: HashSet<&str> = if ctx.anonymous {
        ctx.cfg
            .values
            .get("anonymous_drop_meta")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    } else {
        HashSet::new()
    };

    let field = |keys: &[&str]| -> String {
        for &k in keys {
            if drop.contains(k) {
                continue;
            }
            let Some(v) = ctx.meta.get(k) else {
                continue;
            };
            match v {
                Value::Array(arr) => {
                    let kept: Vec<String> = arr
                        .iter()
                        .map(py_str)
                        .filter(|s| !py_strip(s).is_empty())
                        .collect();
                    if !kept.is_empty() {
                        let inner: String = kept
                            .iter()
                            .map(|x| format!("[{}], ", content_escape(x)))
                            .collect();
                        return format!("({inner})");
                    }
                }
                Value::Null => {}
                Value::String(s) if s.is_empty() => {}
                other => return format!("[{}]", content_escape(&py_str(other))),
            }
        }
        "none".to_string()
    };

    let email = if drop.contains("email") {
        "none".to_string()
    } else {
        match ctx.meta.get("email") {
            Some(v) if py_truthy(v) => typst_string(&py_str(v)),
            _ => "none".to_string(),
        }
    };

    let lang = ctx.lang();
    let apx_sep = if ctx
        .cfg
        .values
        .get("appendix_separate")
        .is_some_and(py_truthy)
    {
        "true"
    } else {
        "false"
    };
    let anon = if ctx.anonymous { "true" } else { "false" };

    format!(
        "#let octavo-paper = (\n  lang: \"{lang}\",\n  title: {},\n  subtitle: {},\n  author: {},\n  affiliation: {},\n  email: {email},\n  date: {},\n  anonymous: {anon},\n  serif: {},\n  sans: {},\n  counts: {counts},\n  appendix-separate: {apx_sep},\n)\n",
        field(&["title"]),
        field(&["subtitle"]),
        field(&["author"]),
        field(&["institute", "affiliation"]),
        field(&["date"]),
        font_expr(lang, "serif"),
        font_expr(lang, "sans"),
    )
}

pub(super) fn paper_crossref_args(ctx: &Ctx<'_>) -> Result<String, BuildRefused> {
    let within = if ctx.numbering_mode() == "section" {
        "true"
    } else {
        "false"
    };
    let slides = if ctx.backend.is_slides {
        "true"
    } else {
        "false"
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
    let kinds_str: String = kinds.iter().map(|k| format!("\"{k}\", ")).collect();

    let mut fkeys: Vec<&String> = ctx.fixed_numbers.keys().collect();
    fkeys.sort();
    let fixed_str: String = fkeys
        .iter()
        .map(|k| format!("\"{k}\": \"{}\", ", py_str(&ctx.fixed_numbers[*k])))
        .collect();
    let fixed_body = if fixed_str.is_empty() {
        ":".to_string()
    } else {
        fixed_str
    };
    Ok(format!(
        "lang: \"{}\", within: {within}, section: auto, count-unnumbered: {slides}, offset: {}, preset: {}, theorem-kinds: ({kinds_str}), fixed: ({fixed_body})",
        ctx.lang(),
        ctx.first_section() - 1,
        ctx.crossref_preset,
    ))
}
