//! `octavo extract`: a lecture handout cut into one PDF per session, by pages, so that page numbers and the
//! numbers of figures stay those of the whole; the sections of the appendix too. Ported from `octavo/extract.py` and
//! `octavo/cli.py::cmd_extract`. The whole is laid out once (`typeset.rs`); the marks of the sessions are
//! read from it and every cut taken from it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{Value, json};

use crate::build::command::{Args, build_docs};
use crate::build::{self, tr_tagged};
use crate::argparse;
use crate::cli_json::{self, py_json_dumps, tr, tr_pairs};
use crate::confedit;
use crate::config::{Config, Document, py_resolve};
use crate::handmade;
use crate::i18n;
use crate::prepare::preprocess::{py_strip, py_truthy};
use crate::preview::{self, PreviewState};
use crate::typeset::{self, Export, Marks, Request};

/// What was cut (`extract.run`).
struct Made {
    pdf: PathBuf,
    table: PathBuf,
    handouts: Vec<(String, PathBuf)>,
    sessions: Value,
    report: Vec<String>,
}

enum Stop {
    /// `ExtractError`: the message
    Say(String),
    Python(String),
}

type Ranges = Vec<(i64, i64)>;

/// `12-19,21`: page numbers as printed.
fn parse_pages(spec: &str) -> Option<Ranges> {
    static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s*(\d+)\s*(?:-\s*(\d+))?\s*\z").unwrap());
    spec.split(',')
        .map(|part| {
            let m = PART.captures(part)?;
            let a: i64 = m[1].parse().ok()?;
            Some((a, m.get(2).map_or(Some(a), |b| b.as_str().parse().ok())?))
        })
        .collect()
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let lang = i18n::language();
    let a = argparse::given(args)?.filled()?;
    let [name] = a.positional.as_slice() else {
        return Err("arguments the command does not take".into());
    };
    let quiet = a.has("--json");
    let cfg = cli_json::load_config(a.config(), None)?;
    let doc = match confedit::document(&cfg, name, lang) {
        Ok(doc) => doc,
        Err(why) => {
            eprintln!("{why}");
            return Ok(ExitCode::from(1));
        }
    };
    cfg.for_document(&doc).map_err(|_| "config::for_document refused")?;
    let fonts = Arc::new(typeset::fonts());
    if !handmade::run_and_say(&cfg, &fonts, quiet, lang) {
        return Ok(ExitCode::from(1));
    }
    let (doc, own) = whole(&cfg, doc);
    let mut sessions: Vec<String> = a
        .value("--session")
        .map(|s| s.split(',').map(|k| py_strip(k).to_string()).filter(|k| !k.is_empty()).collect())
        .unwrap_or_default();
    if let Some(key) = own {
        sessions = vec![key];
    }
    let mut state = PreviewState::new(fonts);
    let opts = Opts { sessions, pages: a.value("--pages"), cover: a.has("--cover"), offline: a.has("--offline"), lang };
    let made = match cut(&cfg, &doc, &mut state, &opts) {
        Ok(made) => made,
        Err(Stop::Python(why)) => return Err(why),
        Err(Stop::Say(why)) => {
            if quiet {
                println!("{}", py_json_dumps(&json!({"ok": false, "error": why})));
            } else {
                eprintln!("{why}");
            }
            return Ok(ExitCode::from(1));
        }
    };
    if quiet {
        let list: Vec<Value> =
            made.handouts.iter().map(|(k, p)| json!({"key": k, "pdf": p.to_string_lossy()})).collect();
        println!(
            "{}",
            py_json_dumps(&json!({
                "ok": true, "pdf": made.pdf.to_string_lossy(), "table": made.table.to_string_lossy(),
                "made": list, "sessions": made.sessions,
            }))
        );
        return Ok(ExitCode::SUCCESS);
    }
    println!("{}", handmade::rule(&format!("{name} -> {}", tr("handouts per session", lang))));
    for line in &made.report {
        println!("  {line}");
    }
    let n = cli_json::slot_map(&[("n", json!(made.handouts.len()))]);
    println!("\n{}", cli_json::tr_slots("made {n} {n|file|files}", lang, &n));
    Ok(ExitCode::SUCCESS)
}

/// The lecture a session's name (`lecture-w1`) belongs to, and the session's key.
fn whole(cfg: &Config, doc: Document) -> (Document, Option<String>) {
    let lecture = doc.part.as_ref().and_then(|key| doc.name.strip_suffix(&format!("-{key}")));
    match lecture.and_then(|name| cfg.documents.iter().find(|d| d.name == name)) {
        Some(d) => (d.clone(), doc.part),
        None => (doc, None),
    }
}

/// Every session of `doc`, for `build --sessions`: the report, or what went wrong. `Err`: Python's.
pub(crate) fn cut_all(
    cfg: &Config,
    doc: &Document,
    fonts: &Arc<typst_kit::fonts::FontStore>,
    offline: bool,
    lang: &'static str,
) -> Result<Result<Vec<String>, String>, String> {
    let (doc, own) = whole(cfg, doc.clone());
    let opts = Opts { sessions: own.into_iter().collect(), pages: None, cover: false, offline, lang };
    match cut(cfg, &doc, &mut PreviewState::new(fonts.clone()), &opts) {
        Ok(made) => Ok(Ok(made.report)),
        Err(Stop::Say(why)) => Ok(Err(why)),
        Err(Stop::Python(why)) => Err(why),
    }
}

struct Opts<'a> {
    sessions: Vec<String>,
    pages: Option<&'a str>,
    cover: bool,
    offline: bool,
    lang: &'a str,
}

fn typst_failed(output: &str, lang: &str) -> Stop {
    Stop::Say(format!("{}\n{}", tr("typst failed:", lang), preview::compile_failure(output, 15)))
}

fn cut(cfg: &Config, doc: &Document, state: &mut PreviewState, o: &Opts) -> Result<Made, Stop> {
    let lang = o.lang;
    let say = |text: &str, slots: &[(&str, &str)]| Stop::Say(tr_pairs(text, lang, slots));
    let refused = |why: &str| Stop::Python(why.to_string());
    if doc.profile != "handout" {
        return Err(say(
            "{name} is not lecture notes (profile handout); only a lecture handout can be cut into sessions",
            &[("name", &doc.name)],
        ));
    }
    let args = Args { offline: o.offline, citations: true, ..Args::default() };
    let docs = std::slice::from_ref(doc);
    let built = build_docs(cfg, docs, Some(&["typst"]), &args, state.fonts.clone()).map_err(refused)?;
    let built = built.into_iter().next().ok_or(refused("nothing was built"))?;
    let mut report = built.report;
    if !built.ok {
        return Err(Stop::Say(report.join("\n")));
    }
    let dir = cfg.out_dir("typst", Some(doc)).map_err(|_| refused("the output folder"))?;
    let typ = dir.join(format!("{}.typ", doc.name));
    let pdf = dir.join(format!("{}.pdf", doc.name));
    let resolve = |p: &Path| py_resolve(p).map_err(|_| refused("a path"));
    let root = build::typst_root_path(cfg, &dir).map_err(|e| refused(e.0))?;
    let request = |pdf: Option<PathBuf>, marks: &[&str], exports: Vec<Export>| -> Result<Request, Stop> {
        Ok(Request {
            root: root.clone(),
            main: resolve(&typ)?,
            cwd: Some(resolve(&dir)?),
            pdf,
            marks: marks.iter().map(|m| m.to_string()).collect(),
            exports,
            ..Default::default()
        })
    };
    // the marks come with the layout of the whole, and every cut is taken from it
    let marks = ["octavo-session", "octavo-body", "octavo-end", "octavo-appendix-page", "octavo-appendix-section"];
    let whole = request(Some(resolve(&pdf)?), &marks, Vec::new())?;
    let ans = typeset::compile_in(&mut state.docs, &whole, &state.fonts);
    if !ans.ok {
        return Err(typst_failed(&ans.output, lang));
    }
    let marks = ans.marks.unwrap_or_default();
    let mut empty: Vec<String> = preview::empty_sessions(doc).into_iter().collect();
    empty.sort();
    let table = page_table(&marks, &empty).ok_or_else(|| {
        let file = format!("{}.typ", doc.name);
        say(
            "{file} has no page marks (was it written by octavo build --to typst from a lecture handout?)",
            &[("file", &file)],
        )
    })?;
    let table_path = dir.join(format!("{}.pages.json", doc.name));
    let io = |e: std::io::Error| Stop::Say(e.to_string());
    fs::write(&table_path, cli_json::py_json_dumps_indent_by(&table, 2) + "\n").map_err(io)?;
    report.push(format!("{} {}", build::tag("pages"), cfg.rel(&table_path)));

    let sessions = table["sessions"].as_array().cloned().unwrap_or_default();
    // the sessions and the sections of the appendix; of two with one key, the first
    let mut cuttable: Vec<Value> = Vec::new();
    for s in sessions.iter().chain(table["appendix"].as_array().into_iter().flatten()) {
        if !cuttable.iter().any(|c| c["key"] == s["key"]) {
            cuttable.push(s.clone());
        }
    }
    let body = table["body"].as_i64().unwrap_or(1);
    let pages_of = |s: &Value| (s["first"].as_i64().unwrap_or(1), s["last"].as_i64().unwrap_or(1));
    let by_key: HashMap<&str, &Value> = cuttable.iter().filter_map(|s| Some((s["key"].as_str()?, s))).collect();
    let src = cfg.rel(&doc.src);
    let jobs: Vec<(String, Ranges)> = if let Some(pages) = o.pages {
        let ranges = parse_pages(pages)
            .ok_or_else(|| say("--pages takes page numbers like 12-19 or 3,5 (got {got})", &[("got", pages)]))?;
        let name: String = pages.chars().filter(|c| c.is_ascii_digit() || matches!(c, ',' | '-')).collect();
        let physical = ranges.iter().map(|(a, b)| (body + a - 1, body + b - 1)).collect();
        vec![(format!("p{}", name.replace(',', "_")), physical)]
    } else if !o.sessions.is_empty() {
        let unknown: Vec<&str> =
            o.sessions.iter().map(String::as_str).filter(|k| !by_key.contains_key(k)).collect();
        if !unknown.is_empty() {
            let known: Vec<&str> = cuttable.iter().filter_map(|s| s["key"].as_str()).collect();
            let known = if known.is_empty() { tr("(none)", lang).to_string() } else { known.join(", ") };
            return Err(say(
                "no session {names} in {file} (sessions: {known})",
                &[("names", &unknown.join(", ")), ("file", &src), ("known", &known)],
            ));
        }
        vec![(o.sessions.join("+"), o.sessions.iter().map(|k| pages_of(by_key[k.as_str()])).collect())]
    } else {
        if sessions.is_empty() {
            return Err(say(
                "{file} has no session markers (::: {.session #id}), so there is nothing to cut. --pages 12-19 cuts by page number",
                &[("file", &src)],
            ));
        }
        cuttable.iter().map(|s| (s["key"].as_str().unwrap_or("").to_string(), vec![pages_of(s)])).collect()
    };

    let out_dir = cfg.values["out_dirs"]["typst"].as_str().map(Path::new).and_then(Path::parent);
    let out_dir = out_dir.unwrap_or(&cfg.root).join("handouts");
    fs::create_dir_all(&out_dir).map_err(io)?;
    for key in &empty {
        // one made when there still was something in it (or with the previous session's end) goes
        let old = out_dir.join(format!("{}-{key}.pdf", doc.name));
        if old.is_file() {
            fs::remove_file(&old).map_err(io)?;
        }
        report.push(tr_tagged("handout", "{key}: nothing in it yet, so no handout", &[("key", json!(key))]));
    }
    let mut handouts = Vec::new();
    let mut cuts = Vec::new();
    for (key, mut ranges) in jobs {
        if o.cover && body > 1 {
            ranges.insert(0, (1, body - 1));
        }
        let shown: Vec<String> =
            ranges.iter().map(|&(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") }).collect();
        let dest = out_dir.join(format!("{}-{key}.pdf", doc.name));
        cuts.push(Export {
            from: 0,
            to: 0,
            pdf: resolve(&dest)?,
            ranges: ranges.iter().map(|&(a, b)| (a.max(0) as usize, b.max(0) as usize)).collect(),
        });
        report.push(tr_tagged(
            "handout",
            "{key}: pages {pages} -> {file}",
            &[("key", json!(key)), ("pages", json!(shown.join(","))), ("file", json!(cfg.rel(&dest)))],
        ));
        handouts.push((key, dest));
    }
    let mut bad = None;
    for cut in cuts {
        let ans = typeset::compile_in(&mut state.docs, &request(None, &[], vec![cut])?, &state.fonts);
        if !ans.ok && bad.is_none() {
            bad = Some(ans.output);
        }
    }
    if let Some(output) = bad {
        return Err(typst_failed(&output, lang));
    }
    // the whole was just typeset again: an appendix with a PDF of its own is cut from it once more
    let own = cfg.for_document(doc).map_err(|_| refused("config::for_document refused"))?;
    let on = |k: &str| own.values.get(k).is_some_and(py_truthy);
    let has_appendix = marks.get("octavo-appendix-page").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    if on("appendix_separate") && on("appendix_after_references") && has_appendix {
        preview::split_appendix(state, &own, doc, true, &root, &typ, &mut report);
    }
    Ok(Made { pdf, table: table_path, handouts, sessions: table["sessions"].clone(), report })
}

/// Where each session is, by physical pages and by the numbers printed on them (`extract.page_table`).
/// A session with nothing in it has its mark on the previous one's last page: `skip`.
fn page_table(marks: &Marks, skip: &[String]) -> Option<Value> {
    let of = |label: &str| -> Vec<&Value> {
        marks.get(label).and_then(Value::as_array).into_iter().flatten().map(|m| &m["value"]).collect()
    };
    let page = |m: &Value| m["page"].as_i64().unwrap_or(1);
    let sessions: Vec<&Value> =
        of("octavo-session").into_iter().filter(|m| !skip.iter().any(|k| m["key"] == k.as_str())).collect();
    let mut last = page(of("octavo-end").last()?);
    if let Some(app) = of("octavo-appendix-page").first().map(|m| page(m))
        && 1 < app
        && app <= last
    {
        last = app - 1; // the appendix comes after the references, and may be a PDF of its own
    }
    let (body, body_shown) = match of("octavo-body").first() {
        Some(b) => (page(b), b["shown"].clone()),
        None => (1, json!("1")),
    };
    // the printed number of a last page, where numbers are Arabic
    let printed = match &body_shown {
        Value::String(s) => py_strip(s).parse::<i64>().ok(),
        v => v.as_i64(),
    };
    let rows: Vec<Value> = sessions
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let end = sessions.get(i + 1).map_or(last, |n| page(n) - 1).max(page(m));
            json!({
                "key": m["key"], "title": m["title"], "first": page(m), "last": end, "shown_first": m["shown"],
                "shown_last": printed.map(|b| (b + end - body).to_string()),
            })
        })
        .collect();
    let mut table = json!({"body": body, "last": last, "sessions": rows});
    let parts = of("octavo-appendix-section");
    if !parts.is_empty() {
        let whole = page(of("octavo-end").last()?);
        let rows = parts.iter().enumerate().map(|(i, m)| {
            let end = parts.get(i + 1).map_or(whole, |n| page(n) - 1).max(page(m));
            // printed as A-1: the number at the end goes on
            let printed = m["shown"].as_str().and_then(|s| {
                let head = s.trim_end_matches(|c: char| c.is_ascii_digit());
                let n: i64 = s[head.len()..].parse().ok()?;
                Some(format!("{head}{}", n + end - page(m)))
            });
            json!({
                "key": m["key"], "title": m["title"], "first": page(m), "last": end, "shown_first": m["shown"],
                "shown_last": printed,
            })
        });
        table["appendix"] = rows.collect();
    }
    Some(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_last_session_does_not_take_previous_page() {
        let mut marks = Marks::new();
        marks.insert(
            "octavo-session".into(),
            json!([
                {"value": {"key": "one", "title": "", "page": 3, "shown": "1"}},
                {"value": {"key": "two", "title": "", "page": 10, "shown": "8"}},
            ]),
        );
        marks.insert("octavo-body".into(), json!([{"value": {"page": 3, "shown": "1"}}]));
        marks.insert("octavo-end".into(), json!([{"value": {"page": 10, "shown": "8"}}]));
        let t = page_table(&marks, &["two".to_string()]).unwrap();
        let rows: Vec<(&str, i64, i64)> = t["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["key"].as_str().unwrap(), s["first"].as_i64().unwrap(), s["last"].as_i64().unwrap()))
            .collect();
        assert_eq!(rows, vec![("one", 3, 10)]);
    }
}
