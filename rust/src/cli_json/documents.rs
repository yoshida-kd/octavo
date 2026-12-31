//! `octavo documents --json`.

use super::*;

pub(super) fn run_documents_text(config_arg: Option<&Path>, cwd: Option<&Path>, lang: &str) -> Result<(String, u8), &'static str> {
    use crate::cmdkit::pad;
    let cfg = load_config(config_arg, cwd)?;
    let rows = document_rows(&cfg)?;
    if rows.is_empty() {
        let none = tr("no documents registered. Add one with e.g. octavo new paper <name>", lang);
        return Ok((format!("{none}\n"), 0));
    }
    let mut out = String::new();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    for (r, d) in rows.iter().zip(&cfg.documents) {
        let mark = if r["exists"] == true { String::new() } else { format!(" {}", tr("(no manuscript)", lang)) };
        let _ = writeln!(out, "  {} {} {}{mark}", pad(&d.name, 20), pad(&d.outputs().join(", "), 22), text(&r["rel"]));
        if let Some(appendix) = &d.appendix {
            let _ = writeln!(out, "  {} {}: {}", pad("", 20), tr("appendix", lang), cfg.rel(appendix));
        }
        for part in r["parts"].as_array().into_iter().flatten() {
            let lines = slot_map(&[("a", part["start_line"].clone()), ("b", part["end_line"].clone())]);
            let lines = tr_slots("(lines {a}-{b})", lang, &lines);
            let _ = writeln!(out, "  {} {} {} {lines}", pad("", 22), pad(&text(&part["name"]), 18), text(&part["title"]));
        }
    }
    Ok((out, 0))
}

pub(super) fn document_rows(cfg: &Config) -> Result<Vec<Value>, &'static str> {
    let mut rows: Vec<Value> = Vec::with_capacity(cfg.documents.len());

    for d in &cfg.documents {
        let view = cfg
            .for_document(d)
            .map_err(|_| "config::for_document refused")?;
        let exists = d.src.is_file();
        let mut handouts = false;
        let mut parts: Vec<Value> = Vec::new();
        // Per backend, the line ranges its PDF leaves out (the preview does not search them).
        let mut hidden = Map::new();
        if exists {
            let text = read_text_universal(&d.src)?;
            for name in config::backend_names() {
                let b = config::backend_attrs(name).ok_or("config: unknown backend")?;
                let keep = crate::build::keep_for(b, &d.profile, false);
                let keep: HashSet<&str> = keep.iter().map(String::as_str).collect();
                let spans = md::hidden_spans(&text, &keep, b.keeps_notes)
                    .into_iter()
                    .map(|(a, z)| serde_json::json!([a, z]))
                    .collect();
                hidden.insert(name.to_string(), Value::Array(spans));
            }
        }


        if d.sessions && exists {
            let text = read_text_universal(&d.src)?;
            handouts = d.profile == "handout" && md::has_session_markers(&text);
            for (key, title, start, end) in md::section_spans(&text) {
                let mut part = Map::new();
                part.insert("name".into(), Value::String(format!("{}-{key}", d.name)));
                part.insert("key".into(), Value::String(key));
                part.insert("title".into(), Value::String(title));
                part.insert("start_line".into(), Value::Number((start as u64).into()));
                part.insert("end_line".into(), Value::Number((end as u64).into()));
                parts.push(Value::Object(part));
            }
        }

        let mut row = Map::new();
        row.insert("name".into(), Value::String(d.name.clone()));
        row.insert("src".into(), Value::String(path_str(&d.src)));
        row.insert("rel".into(), Value::String(cfg.rel(&d.src)));
        row.insert(
            "appendix".into(),
            d.appendix
                .as_ref()
                .map_or(Value::Null, |p| Value::String(path_str(p))),
        );
        row.insert("profile".into(), Value::String(d.profile.clone()));
        row.insert(
            "targets".into(),
            Value::Array(d.targets.iter().cloned().map(Value::String).collect()),
        );
        row.insert(
            "outputs".into(),
            Value::Array(d.outputs().into_iter().map(Value::String).collect()),
        );
        row.insert("sessions".into(), Value::Bool(d.sessions));
        row.insert(
            "layout".into(),
            Value::String(if d.profile == "paper" { "own" } else { "builtin" }.into()),
        );
        row.insert("split_slides".into(), Value::Bool(d.sessions));
        row.insert("exists".into(), Value::Bool(exists));
        row.insert("parts".into(), Value::Array(parts));
        row.insert("handouts".into(), Value::Bool(handouts));
        row.insert(
            "translation_of".into(),
            d.translation_of
                .as_ref()
                .map_or(Value::Null, |s| Value::String(s.clone())),
        );
        row.insert(
            "lang".into(),
            view.values.get("lang").cloned().unwrap_or(Value::Null),
        );
        row.insert("hidden".into(), Value::Object(hidden));
        rows.push(Value::Object(row));
    }
    Ok(rows)
}

pub(super) fn run_documents(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let rows = document_rows(&cfg)?;
    let mut top = Map::new();
    top.insert("root".into(), Value::String(path_str(&cfg.root)));
    top.insert(
        "config".into(),
        cfg.source
            .as_ref()
            .map_or(Value::Null, |p| Value::String(path_str(p))),
    );
    top.insert("documents".into(), Value::Array(rows));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}
