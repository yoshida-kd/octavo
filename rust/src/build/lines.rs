//! Where a line of the Typst file is in the manuscript, worked out when Typst fails.

use super::*;

/// Compute and write `<out_path>.octavo-lines.json` after Typst typesetting fails, reusing the
/// session/citation/template state moved into `info.linemap` so `preprocess::session`, citeproc,
/// and template loading never run a second time. Removes any stale sidecar if mapping fails.
pub(crate) fn write_line_map_from_info(info: &mut CompileInfo) {
    let Some(mut st) = info.linemap.take() else {
        return;
    };
    let is_slides = config::backend_attrs(info.backend_name).is_some_and(|b| b.is_slides);

    let computed = (|| -> Option<(PathBuf, String, Vec<crate::linemap::LineEntry>)> {
        let mut raw = read_md(&st.src).ok()?;
        if st.line_marks && !info.appendix {
            raw = crate::syncmarks::insert(&raw);
        }
        if st.fixes_numbers && !info.appendix {
            raw = crossref::autolabel(&raw, st.envs.as_deref());
        }
        let mut marked_raw = if let Some(ref part) = info.doc.part
            && !info.appendix
        {
            let range = md::section_spans(&raw)
                .into_iter()
                .find(|(k, _, _, _)| k == part)
                .map(|(_, _, lo, hi)| (lo, hi));
            let marked = crate::linemap::insert_marks_in_range(&raw, true, is_slides, range)?;
            md::section_part(&marked, part)?
        } else {
            crate::linemap::insert_marks(&raw, false, is_slides)?
        };
        let src_dir = st.src.parent().unwrap_or_else(|| Path::new(""));
        marked_raw = md::rebase_links(&marked_raw, src_dir, &info.out_dir);

        st.prep_req["raw"] = Value::String(marked_raw);
        let prep_ans = preprocess::preprocess(&st.prep_req);
        let mut body = prep_ans["body"].as_str()?.to_string();

        if let Some(ref tail) = st.appended_refs
            && !REFS_DIV_RE.is_match(&body)
        {
            body = format!("{}{tail}", body.trim_end_matches('\n'));
        }

        if let Some(mut sr) = st.script_req {
            sr["body"] = Value::String(body);
            let ans = deck::deck(&sr);
            body = ans["text"].as_str()?.to_string();
        }
        if let Some(grid) = st.poster_grid {
            body = poster::final_markdown(&body, grid).ok()?.0;
        }

        let converted =
            mdconvert::run_with_cached_pieces(&body, &st.mdconvert_args, st.cite_pieces.as_deref())?;
        st.deck_req["text"] = Value::String(converted);
        let dans = deck::deck(&st.deck_req);
        let marked_text = dans["text"].as_str()?;

        let final_text = fs::read_to_string(&info.out_path).ok()?;
        let unmarked_precut = st.unmarked_precut_text.as_deref().unwrap_or(&final_text);
        let mut entries = crate::linemap::extract(unmarked_precut, marked_text)?;
        crate::linemap::shift_entries(&mut entries, &st.cut_ats);
        if entries.is_empty() {
            return None;
        }
        let abs_src = py_resolve(&st.src).ok()?;
        Some((abs_src, final_text, entries))
    })();

    if let Some((abs_src, final_text, entries)) = computed {
        crate::linemap::write_sidecar(&info.out_path, &abs_src, &final_text, &entries);
    } else {
        crate::linemap::remove_sidecar(&info.out_path);
    }
}

/// Write a line-map sidecar for a sibling `.typ` (`body.typ` or `appendix.typ`) when `main.typ`
/// fails to compile with an error inside that sibling file.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_line_map_for_sibling(
    base_cfg: &Config,
    doc: &Document,
    target: &str,
    appendix: bool,
    anonymous: bool,
    citations: bool,
    offline: bool,
    today: &str,
    line_marks: bool,
) {
    if let Ok(mut prep) = build_typst_doc(
        base_cfg,
        doc,
        target,
        appendix,
        anonymous,
        citations,
        offline,
        today,
        line_marks,
        None,
    ) && let Some(ref mut info) = prep.info
    {
        write_line_map_from_info(info);
    }
}
