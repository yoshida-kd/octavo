//! `octavo values`.

use super::*;

pub(crate) fn has_unported_str_value(v: &Value) -> bool {
    match v {
        Value::Object(_) => true,
        Value::Array(items) => items
            .iter()
            .any(|x| matches!(x, Value::Object(_) | Value::Array(_))),
        _ => false,
    }
}

pub(crate) fn render_values_warning(msg: &val_loader::Msg, lang: &str) -> String {
    let prefix = format!("{}{} ", tr("[values]", lang), tr("[warning]", lang));
    format!("{prefix}{}", tr_slots(&msg.text, lang, &msg.slots))
}

/// What `octavo values` works out from the values files and the manuscripts. Shared by the
/// `--json` output and the text output (`run_values_text`).
pub(super) struct ValuesReport {
    pub(super) values_dir: String,
    /// `(name, rendered text, source file, note)` in the order the values files give them.
    pub(super) values: Vec<(String, String, String, String)>,
    /// Warnings from loading the values files, already in the display language.
    pub(super) warnings: Vec<String>,
    /// Name -> the labels (document names, `name(appendix)`) of the places that use it.
    pub(super) referenced: Map<String, Value>,
    pub(super) missing: Vec<String>,
    pub(super) unused: Vec<String>,
    pub(super) orphans: Vec<String>,
    pub(super) placeholder: Vec<String>,
    /// How many `*.json` files the values folder has (`valmod.files`).
    pub(super) files: usize,
}

/// Labels of the places a name is used in (`refs.get(k, [])` in Python).
pub(super) fn referenced_labels(refs: &Map<String, Value>, name: &str) -> Vec<String> {
    match refs.get(name) {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn values_report(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<ValuesReport, &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let values_dir_str = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or("missing values_dir")?;
    let values_dir = Path::new(values_dir_str);
    let value_float_format = cfg
        .values
        .get("value_float_format")
        .and_then(Value::as_str)
        .ok_or("non-string value_float_format")?
        .to_string();
    let value_thousands_sep = cfg
        .values
        .get("value_thousands_sep")
        .is_some_and(py_truthy);

    let loaded = val_loader::load_ordered_strict(values_dir)
        .map_err(|()| "unreadable or invalid values JSON")?;
    let vals = loaded.values;
    let warn_msgs = loaded.warnings;

    for (_, v) in &vals {
        if has_unported_str_value(&v.value) {
            return Err("complex JSON value in values file");
        }
    }

    let val_cfg = prep_values::Config {
        values_dir: values_dir.to_path_buf(),
        value_thousands_sep,
        value_float_format,
    };

    let mut refs: Map<String, Value> = Map::new();
    for (name, src, is_appendix) in cfg.sources() {
        let label = if is_appendix {
            format!("{name}({})", tr("appendix", lang))
        } else {
            name
        };
        let text = read_text_universal(&src)?;
        for k in prep_values::referenced(&text) {
            let entry = refs.entry(k).or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(list) = entry {
                list.push(Value::String(label.clone()));
            }
        }
    }

    let val_names: HashSet<&str> = vals.iter().map(|(k, _)| k.as_str()).collect();
    let mut missing: Vec<String> = refs
        .keys()
        .filter(|k| !val_names.contains(k.as_str()))
        .cloned()
        .collect();
    missing.sort();

    let mut unused: Vec<String> = vals
        .iter()
        .filter(|(k, _)| !refs.contains_key(k))
        .map(|(k, _)| k.clone())
        .collect();
    unused.sort();

    let orphans = orphan_results(&cfg, values_dir)?;
    let placeholder = val_loader::placeholder_files(values_dir);
    let files = val_loader::files(values_dir).len();
    let warnings: Vec<String> = warn_msgs
        .iter()
        .map(|m| render_values_warning(m, lang))
        .collect();

    let values = vals
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                prep_values::render(v, "", &val_cfg),
                v.source.clone(),
                v.note.clone(),
            )
        })
        .collect();

    Ok(ValuesReport {
        values_dir: values_dir_str.to_string(),
        values,
        warnings,
        referenced: refs,
        missing,
        unused,
        orphans,
        placeholder,
        files,
    })
}

pub(super) fn run_values(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let r = values_report(config_arg, cwd, lang)?;

    let mut vals_obj = Map::with_capacity(r.values.len());
    for (k, text, source, note) in &r.values {
        let mut entry = Map::new();
        entry.insert("text".into(), Value::String(text.clone()));
        entry.insert("source".into(), Value::String(source.clone()));
        entry.insert("note".into(), Value::String(note.clone()));
        vals_obj.insert(k.clone(), Value::Object(entry));
    }

    let exit_code = if r.missing.is_empty() { 0 } else { 1 };

    let mut top = Map::new();
    top.insert("values_dir".into(), Value::String(r.values_dir));
    top.insert("values".into(), Value::Object(vals_obj));
    top.insert("referenced".into(), Value::Object(r.referenced));
    top.insert(
        "missing".into(),
        Value::Array(r.missing.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "unused".into(),
        Value::Array(r.unused.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "orphans".into(),
        Value::Array(r.orphans.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "placeholder".into(),
        Value::Array(r.placeholder.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "warnings".into(),
        Value::Array(r.warnings.into_iter().map(Value::String).collect()),
    );

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, exit_code))
}

/// `octavo check values` / `octavo values` without `--json`: port of `cli.py::cmd_values`'s
/// text branch (and `cmd_check` for `values`). Every line is `print`ed in Python, so each one
/// ends with a newline; the `'\n' + …` lines start with one blank line.
pub(super) fn run_values_text(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
    unused_flag: bool,
) -> Result<(String, u8), &'static str> {
    let r = values_report(config_arg, cwd, lang)?;
    let sep = if lang == "ja" { "、" } else { ", " };
    let mut out = String::new();

    for w in &r.warnings {
        let _ = writeln!(out, "{w}");
    }
    if !r.placeholder.is_empty() {
        let slots = slot_map(&[
            ("files", Value::String(r.placeholder.join(sep))),
            ("n", Value::from(r.placeholder.len())),
        ]);
        let _ = writeln!(
            out,
            "{} {}",
            tr("[placeholder]", lang),
            tr_slots(
                "{files} {n|is|are} still the starter values octavo wrote.",
                lang,
                &slots
            )
        );
        let _ = writeln!(
            out,
            "  {}\n",
            tr(
                "Building now would put fake numbers in the text -> octavo analysis run",
                lang
            )
        );
    }
    let slots = slot_map(&[
        ("n", Value::from(r.values.len())),
        ("path", Value::String(r.values_dir.clone())),
        ("files", Value::from(r.files)),
    ]);
    let _ = writeln!(
        out,
        "{}\n",
        tr_slots(
            "{n} {n|value|values} in {path} ({files} {files|file|files})",
            lang,
            &slots
        )
    );

    let mut sorted = r.values.clone();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, text, source, note) in &sorted {
        let labels = referenced_labels(&r.referenced, k);
        let where_ = if labels.is_empty() {
            "—".to_string()
        } else {
            labels.join(sep)
        };
        let note = if note.is_empty() {
            String::new()
        } else {
            format!("  « {note} »")
        };
        let _ = writeln!(
            out,
            "  {k:<24} {text:>14}   {source} -> {where_}{note}"
        );
    }

    if !r.missing.is_empty() {
        let _ = writeln!(
            out,
            "\n{}",
            tr("in the text but with no value (left as they are):", lang)
        );
        for k in &r.missing {
            let labels = referenced_labels(&r.referenced, k).join(sep);
            let _ = writeln!(out, "  {{{{{k}}}}}  {labels}");
        }
        let _ = writeln!(
            out,
            "  -> {}",
            tr(
                "run the analysis with octavo analysis run, and check the spelling of the names",
                lang
            )
        );
    }

    if unused_flag && !r.unused.is_empty() {
        let _ = writeln!(out, "\n{}", tr("values nothing uses:", lang));
        for k in &r.unused {
            let _ = writeln!(out, "  {k}");
        }
    }

    // `_say_orphans`
    if !r.orphans.is_empty() {
        let _ = writeln!(out, "\n{}", tr("value files with no matching .qmd:", lang));
        for name in &r.orphans {
            let _ = writeln!(out, "  {name}");
        }
        let _ = writeln!(
            out,
            "  -> {}",
            tr(
                "if you deleted or renamed the .qmd, delete this too (stale numbers keep reaching the text). If you wrote it by hand, leave it",
                lang
            )
        );
    }

    if r.missing.is_empty() {
        let _ = writeln!(out, "\n{}", tr("every {{…}} in the text resolves", lang));
    }

    let code = if r.missing.is_empty() { 0 } else { 1 };
    Ok((out, code))
}

pub(crate) fn slot_map(items: &[(&str, Value)]) -> Map<String, Value> {
    items
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}
