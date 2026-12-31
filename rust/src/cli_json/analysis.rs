//! `octavo analysis --json`.

use super::*;

pub(super) fn run_analysis(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let units = analysis_units(&cfg)?;
    let stamp = read_stamp(&cfg);

    let mut rows = Vec::with_capacity(units.len());
    let mut stale_count = 0usize;
    for u in &units {
        let exists = u.src.is_file();
        let stale = if exists {
            is_stale(&cfg, u, &stamp)
        } else {
            true
        };
        if stale {
            stale_count += 1;
        }
        let k = analysis_key(&cfg, &u.src);
        let rec = stamp.get(&k).and_then(Value::as_object);
        let rendered_at = rec
            .and_then(|m| m.get("rendered_at"))
            .cloned()
            .unwrap_or(Value::Null);
        let unmatched: Vec<Value> = u
            .unmatched
            .iter()
            .map(|(dep, why)| {
                let mut m = Map::new();
                m.insert("dep".into(), Value::String(dep.clone()));
                m.insert("why".into(), Value::String((*why).to_string()));
                Value::Object(m)
            })
            .collect();

        let mut row = Map::new();
        row.insert("key".into(), Value::String(k));
        row.insert("src".into(), Value::String(path_str(&u.src)));
        row.insert("exists".into(), Value::Bool(exists));
        row.insert("stale".into(), Value::Bool(stale));
        row.insert("manual".into(), Value::Bool(u.manual));
        row.insert("deps".into(), Value::Number((u.deps.len() as u64).into()));
        row.insert("unmatched".into(), Value::Array(unmatched));
        row.insert(
            "engine".into(),
            if exists {
                Value::String(qmd_engine(&u.src).to_string())
            } else {
                Value::Null
            },
        );
        row.insert("rendered_at".into(), rendered_at);
        rows.push(Value::Object(row));
    }

    let mut top = Map::new();
    top.insert(
        "quarto".into(),
        quarto_version().map_or(Value::Null, Value::String),
    );
    top.insert("units".into(), Value::Array(rows));
    top.insert("stale".into(), Value::Number((stale_count as u64).into()));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}
