//! `octavo priorwork`: what came from Priorwork (`literature/priorwork/`), ported from
//! `octavo/handoff.py` and `cli.py::cmd_priorwork`. The shapes of the files are a contract with
//! Priorwork (`tests/handoff*.json`, `tests/request.json`).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::cli_json::{load_config, py_json_dumps, read_text_universal, slot_map, tr, tr_pairs, tr_slots};
use crate::config::{self, Config};
use crate::prepare::preprocess::{py_strip, py_truthy};
use crate::pytext::{self, JsonError, Opt, chosen, flag, get_or, shown, str_of, text_of, valued};
use crate::{bib, i18n, sharedenv};

const OPTS: &[Opt] = &[
    valued(&["--config", "-c"]),
    valued(&["--workspace"]),
    chosen(&["--kind"], &["start", "use-surveys", "other"]),
    valued(&["--manuscript"]),
    valued(&["--text"]),
    flag(&["--dry-run"]),
    flag(&["--json"]),
];
const ACTIONS: &[&str] = &["list", "resolve", "link", "cards", "ask", "requests"];

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let given = pytext::parse(&args[1..], OPTS, 2)?;
    let action = given.positionals.first().map_or("list", String::as_str);
    if !ACTIONS.contains(&action) {
        return Err(format!("action {action}"));
    }
    let survey = given.positionals.get(1).map_or("", String::as_str);
    let (as_json, dry) = (given.has("--json"), given.has("--dry-run"));
    let lang = i18n::language();
    let cfg = load_config(given.config().as_deref(), None)?;
    let rows = read(&cfg, lang)?;
    let code = match action {
        "list" => list(&cfg, &rows, as_json, lang),
        "cards" => {
            println!("{}", py_json_dumps(&json!({"cards": cards(&cfg)?})));
            0
        }
        "ask" | "requests" => {
            let env = std::env::var("OCTAVO_PRIORWORK_WORKSPACE").ok();
            let ws = given.get("--workspace").filter(|w| !w.is_empty()).map(str::to_string).or(env);
            let ws = ws.filter(|w| !w.is_empty()).map(|w| pytext::path(&w));
            match ws.filter(|w| w.join(".priorwork").is_dir()) {
                None => {
                    let msg = tr(
                        "no Priorwork workspace: give --workspace (a folder with .priorwork/ in it) or set OCTAVO_PRIORWORK_WORKSPACE",
                        lang,
                    );
                    if as_json {
                        println!("{}", py_json_dumps(&json!({"ok": false, "error": msg})));
                    } else {
                        eprintln!("{msg}");
                    }
                    1
                }
                Some(ws) if action == "requests" => requests(&cfg, &ws, as_json, lang)?,
                Some(ws) => {
                    let kind = given.get("--kind").unwrap_or("other");
                    ask(&cfg, &ws, kind, given.get("--text"), given.get("--manuscript"), as_json, lang)?
                }
            }
        }
        "resolve" => resolve(&cfg, as_json, dry, lang)?,
        _ => link(&cfg, &rows, survey, as_json, dry, lang)?,
    };
    Ok(ExitCode::from(code))
}

// ---------------------------------------------------------------- the marks in the text

/// `@PRIORWORK:10.1/x` or `@{PRIORWORK:10.1/(x)}`.
static MARK: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"@\{PRIORWORK:([^}]*)\}|(?<![\w.@-])@PRIORWORK:([\w][\w:.#$%&+?<>~/-]*[\w])").unwrap()
});
static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?ms)^```.*?^```").unwrap());
static IS_DOI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(?:10\.\d{4,}/|10\.\d+/)").unwrap());
static DOI_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\Ahttps?://(?:dx\.)?doi\.org/").unwrap());
static KEY_SAFE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_][A-Za-z0-9_:.#$%&\-+?<>~/]*[A-Za-z0-9_]\z").unwrap());

fn is_doi(s: &str) -> bool {
    IS_DOI.is_match(s)
}

fn mark_of(m: &fancy_regex::Captures<'_>) -> String {
    let part = |i: usize| m.get(i).map(|x| x.as_str()).filter(|x| !x.is_empty());
    py_strip(part(1).or(part(2)).unwrap_or("")).to_string()
}

/// The DOIs (or name and year) of the marks in the text, code blocks left out.
fn marks(text: &str) -> Vec<String> {
    let text = FENCE.replace_all(text, "");
    MARK.captures_iter(&text).flatten().map(|m| mark_of(&m)).collect()
}

/// What Priorwork writes after `@` for a paper by its DOI.
fn placeholder(doi: &str) -> String {
    let key = format!("PRIORWORK:{}", doi.to_lowercase());
    if KEY_SAFE.is_match(&key) { key } else { format!("{{{}}}", key.replace('}', "")) }
}

/// The DOIs in the .bib, in lower case, and their keys.
fn doi_keys(cfg: &Config) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let file = cfg.values.get("bib_file").and_then(Value::as_str).unwrap_or("");
    for (key, e) in &bib::parse(Path::new(file)) {
        let doi = py_strip(e.get("doi").and_then(Value::as_str).unwrap_or("")).to_lowercase();
        let doi = DOI_URL.replace(&doi, "").into_owned();
        if !doi.is_empty() {
            out.entry(doi).or_insert_with(|| key.clone());
        }
    }
    out
}

/// The text with the marks whose DOI is in the .bib replaced by the keys, how many, and the rest.
fn replace(text: &str, keys: &HashMap<String, String>) -> (String, usize, Vec<String>) {
    let (mut done, mut left) = (0, Vec::new());
    let mut out = String::with_capacity(text.len());
    let mut sub = |part: &str, out: &mut String| {
        let new = MARK.replace_all(part, |m: &fancy_regex::Captures<'_>| {
            let mark = mark_of(m);
            match keys.get(&mark.to_lowercase()).filter(|_| is_doi(&mark)) {
                Some(key) => {
                    done += 1;
                    format!("@{key}")
                }
                None => {
                    left.push(mark);
                    m[0].to_string()
                }
            }
        });
        out.push_str(&new);
    };
    let mut at = 0;
    for f in FENCE.find_iter(text) {
        sub(&text[at..f.start()], &mut out);
        out.push_str(f.as_str());
        at = f.end();
    }
    sub(&text[at..], &mut out);
    (out, done, left)
}

/// The text with the keys `resolve` wrote turned back into the marks (to see whether a hand changed it).
fn original(text: &str, manifest: &Map<String, Value>, keys: &HashMap<String, String>) -> String {
    let mut text = text.to_string();
    for c in manifest.get("citations").and_then(Value::as_array).into_iter().flatten() {
        let Some(c) = c.as_object() else { continue };
        let doi = py_strip(text_of(c, "doi"));
        if c.get("in_bib").is_some_and(py_truthy) || doi.is_empty() {
            continue;
        }
        if let Some(key) = keys.get(&doi.to_lowercase()) {
            let re = FancyRegex::new(&format!(
                r"(?<![\w.@-])@{}(?![\w:.#$%&+?<>~/-]*[\w])",
                fancy_regex::escape(key)
            ));
            if let Ok(re) = re {
                text = re.replace_all(&text, fancy_regex::NoExpand(&format!("@{}", placeholder(doi)))).into_owned();
            }
        }
    }
    text
}

// ---------------------------------------------------------------- the inbox

fn inbox(cfg: &Config) -> PathBuf {
    cfg.root.join("literature").join("priorwork")
}

/// The files of a folder with this ending, in order; none when there is no folder.
fn files(dir: &Path, ending: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(ending)))
        .collect();
    out.sort();
    out
}

/// A setting that is a name or a list of names.
fn names(cfg: &Config, key: &str) -> Vec<String> {
    match cfg.values.get(key) {
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

/// `p.with_name(name)`; `Err` where Python stops.
fn sibling(p: &Path, name: &Value) -> Result<PathBuf, String> {
    match name.as_str() {
        Some(n) if !n.is_empty() && n != "." && !n.contains(['/', '\\']) => Ok(p.with_file_name(n)),
        _ => Err("a file name in the manifest that is not one".into()),
    }
}

/// Every manifest in the inbox, as `octavo priorwork --json` shows it.
fn read(cfg: &Config, lang: &str) -> Result<Vec<Map<String, Value>>, String> {
    let lower = |key: &str| -> Vec<String> {
        names(cfg, key).iter().map(|n| py_strip(n).to_lowercase()).collect()
    };
    let (main, linked) = (lower("zotero_collection"), lower("zotero_linked"));
    let mut keys: Option<HashMap<String, String>> = None;
    let mut out = Vec::new();
    for p in files(&inbox(cfg), ".json") {
        let mut row = Map::new();
        row.insert("json".into(), shown(&p).into());
        let m = match pytext::read_json(&p) {
            Ok(Value::Object(m)) if m.get("format").and_then(Value::as_str) == Some("priorwork-handoff") => m,
            Ok(_) => continue,
            Err(JsonError::Python(why)) => {
                row.insert("warnings".into(), json!([tr_pairs("unreadable: {why}", lang, &[("why", &why)])]));
                out.push(row);
                continue;
            }
            Err(JsonError::Unsupported) => return Err(format!("{} is not plain JSON", shown(&p))),
        };
        let mut warnings: Vec<Value> = Vec::new();
        row.insert("warnings".into(), Value::Null); // its place in the row
        let version = get_or(&m, "version", json!(0));
        let known = matches!(version, Value::Bool(_)) || version.as_i64().is_some_and(|v| v <= 1);
        if !known {
            warnings.push(
                tr_pairs(
                    "a newer format (version {v}): read only what this Octavo knows; update Octavo",
                    lang,
                    &[("v", &str_of(&version))],
                )
                .into(),
            );
        }
        let stem = crate::cli_json::py_stem(&p);
        let text_name = get_or(&m, "text", format!("{stem}.md").into());
        let text_path = sibling(&p, &Value::String(str_of(&text_name)))?;
        let cname = match m.get("zotero_collection") {
            Some(Value::Object(c)) => c.get("name").cloned().unwrap_or(Value::Null),
            _ => Value::Null,
        };
        let place = match &cname {
            Value::String(n) if !n.is_empty() => {
                let n = py_strip(n).to_lowercase();
                if main.contains(&n) {
                    "main".into()
                } else if linked.contains(&n) {
                    "linked".into()
                } else {
                    Value::Null
                }
            }
            c if py_truthy(c) => return Err("a collection name that is not text".into()),
            _ => Value::Null,
        };
        let cites: Vec<&Map<String, Value>> =
            m.get("citations").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).collect();
        row.insert("survey".into(), get_or(&m, "survey", stem.into()));
        for k in ["topic", "kind", "lang", "written_at", "priorwork"] {
            row.insert(k.into(), get_or(&m, k, "".into()));
        }
        row.insert("version".into(), version);
        row.insert("report".into(), get_or(&m, "report", "".into()));
        row.insert("text".into(), shown(&text_path).into());
        row.insert("exists".into(), text_path.is_file().into());
        row.insert("collection".into(), cname);
        row.insert("collection_in".into(), place);
        row.insert("citations".into(), cites.len().into());
        let not_in = cites.iter().filter(|c| !c.get("in_bib").is_some_and(py_truthy)).count();
        row.insert("not_in_bib".into(), not_in.into());
        let cards = match m.get("cards").filter(|c| py_truthy(c)) {
            Some(c) => shown(&sibling(&p, c)?).into(),
            None => Value::Null,
        };
        row.insert("cards".into(), cards);
        if text_path.is_file() {
            let text = read_text_universal(&text_path)?;
            let keys = keys.get_or_insert_with(|| doi_keys(cfg));
            let left = marks(&text);
            row.insert("marks".into(), left.len().into());
            let n = left.iter().filter(|d| is_doi(d) && keys.contains_key(&d.to_lowercase())).count();
            row.insert("resolvable".into(), n.into());
            let sha = text_of(&m, "sha256").to_lowercase();
            let hash = |t: &str| format!("{:x}", Sha256::digest(t.as_bytes()));
            let edited = !sha.is_empty() && sha != hash(&text) && sha != hash(&original(&text, &m, keys));
            row.insert("edited".into(), edited.into());
        } else {
            row.insert("marks".into(), 0.into());
            row.insert("resolvable".into(), 0.into());
            row.insert("edited".into(), false.into());
            let name = text_path.file_name().unwrap_or_default().to_string_lossy();
            warnings.push(tr_pairs("the text {name} is missing", lang, &[("name", &name)]).into());
        }
        row.insert("warnings".into(), Value::Array(warnings));
        out.push(row);
    }
    Ok(out)
}

fn list(cfg: &Config, rows: &[Map<String, Value>], as_json: bool, lang: &str) -> u8 {
    let dir = inbox(cfg);
    if as_json {
        let conn = json!({
            "main": names(cfg, "zotero_collection"), "linked": names(cfg, "zotero_linked"),
            "zotero_key": !sharedenv::zotero_credentials(lang).0.is_empty(), "inbox_exists": dir.is_dir(),
        });
        println!("{}", py_json_dumps(&json!({"inbox": shown(&dir), "surveys": rows, "connection": conn})));
        return 0;
    }
    if rows.is_empty() {
        println!("{}", tr_pairs("nothing from Priorwork yet ({dir})", lang, &[("dir", &cfg.rel(&dir))]));
        return 0;
    }
    for r in rows {
        let warnings: Vec<&str> =
            r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let Some(survey) = r.get("survey").map(str_of) else {
            println!("  {}: {}", cfg.rel(Path::new(text_of(r, "json"))), warnings.join("; "));
            continue;
        };
        let s = |k: &str| str_of(&r[k]);
        println!("{survey}  {}  ({}, {})", s("topic"), s("kind"), s("written_at"));
        println!("   {}", cfg.rel(Path::new(text_of(r, "text"))));
        if py_truthy(&r["edited"]) {
            println!("   {}", tr("edited by hand since Priorwork wrote it", lang));
        }
        if py_truthy(&r["marks"]) {
            println!(
                "   {}",
                tr_slots(
                    "{n} {n|paper is|papers are} not in the .bib yet ({k} can be replaced now: octavo priorwork resolve)",
                    lang,
                    &slot_map(&[("n", r["marks"].clone()), ("k", r["resolvable"].clone())])
                )
            );
        }
        if py_truthy(&r["collection"]) {
            let place = match r["collection_in"].as_str() {
                Some("main") => tr("the main collection", lang).to_string(),
                Some(_) => tr("a linked collection", lang).to_string(),
                None => tr_pairs("not linked yet: octavo priorwork link {survey}", lang, &[("survey", &survey)]),
            };
            println!(
                "   {}",
                tr_pairs("Zotero: {name} — {where}", lang, &[("name", &s("collection")), ("where", &place)])
            );
        }
        for w in warnings {
            println!("   {} {w}", tr("[note]", lang));
        }
    }
    0
}

/// The citation key in a manuscript -> its cards, in every survey that has one.
fn cards(cfg: &Config) -> Result<Map<String, Value>, String> {
    let by_doi = doi_keys(cfg);
    let mut out: Map<String, Value> = Map::new();
    for p in files(&inbox(cfg), ".cards.json") {
        let m = match pytext::read_json(&p) {
            Ok(Value::Object(m)) if m.get("format").and_then(Value::as_str) == Some("priorwork-cards") => m,
            Ok(_) | Err(JsonError::Python(_)) => continue,
            Err(JsonError::Unsupported) => return Err(format!("{} is not plain JSON", shown(&p))),
        };
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let survey = get_or(&m, "survey", name.split('.').next().unwrap_or("").into());
        for c in m.get("papers").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
            let Some(key) = c.get("key").filter(|k| py_truthy(k)) else { continue };
            let key = key.as_str().ok_or("a card's key that is not text")?;
            let card = json!({
                "survey": survey, "label": get_or(c, "label", "".into()), "title": get_or(c, "title", "".into()),
                "year": c.get("year").cloned().unwrap_or(Value::Null),
                "evidence": get_or(c, "evidence", "unchecked".into()),
                "fields": get_or(c, "fields", json!({})), "doi": get_or(c, "doi", "".into()),
            });
            let mut keys = vec![key];
            // the key it has once it is in the .bib and `resolve` has run
            if let Some(k) = by_doi.get(&py_strip(text_of(c, "doi")).to_lowercase())
                && k != key
            {
                keys.push(k);
            }
            for k in keys {
                if let Value::Array(a) = out.entry(k).or_insert_with(|| json!([])) {
                    a.push(card.clone());
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- requests to Priorwork

fn requests(cfg: &Config, ws: &Path, as_json: bool, lang: &str) -> Result<u8, String> {
    let me = shown(&config::py_resolve(&cfg.root).map_err(|_| "the project's folder")?);
    let mut got: Vec<Map<String, Value>> = Vec::new();
    for p in files(&ws.join(".priorwork").join("requests"), ".json").into_iter().rev() {
        let m = match pytext::read_json(&p) {
            Ok(Value::Object(m)) => m,
            Ok(_) | Err(JsonError::Python(_)) => continue,
            Err(JsonError::Unsupported) => return Err(format!("{} is not plain JSON", shown(&p))),
        };
        if text_of(&m, "format") != "priorwork-request" || text_of(&m, "project") != me {
            continue;
        }
        let mut row = Map::new();
        for k in ["id", "kind", "manuscript", "created_at", "status", "survey", "done_at", "note"] {
            row.insert(k.into(), m.get(k).cloned().unwrap_or(Value::Null));
        }
        row.insert("path".into(), shown(&p).into());
        got.push(row);
    }
    if as_json {
        println!("{}", py_json_dumps(&json!({"ok": true, "requests": got})));
        return Ok(0);
    }
    for q in &got {
        let state = match q["status"].as_str() {
            Some("open") => tr("received", lang).to_string(),
            Some("done") => {
                tr_pairs("done ({survey})", lang, &[("survey", &str_of(&get_or(q, "survey", "".into())))])
            }
            Some("declined") => tr_pairs("declined ({why})", lang, &[("why", &str_of(&get_or(q, "note", "".into())))]),
            _ => str_of(&q["status"]),
        };
        println!("  {}  {}  {state}", str_of(&q["id"]), str_of(&q["kind"]));
    }
    Ok(0)
}

fn ask(
    cfg: &Config,
    ws: &Path,
    kind: &str,
    text: Option<&str>,
    manuscript: Option<&str>,
    as_json: bool,
    lang: &str,
) -> Result<u8, String> {
    let project = config::py_resolve(&cfg.root).map_err(|_| "the project's folder")?;
    let manuscript = match manuscript.filter(|m| !m.is_empty()) {
        Some(m) => shown(&config::py_resolve(Path::new(m)).map_err(|_| "the manuscript's path")?).into(),
        None => Value::Null,
    };
    let text = match text {
        Some(t) => t.to_string(),
        None => pytext::stdin_text(),
    };
    if py_strip(&text).is_empty() {
        eprintln!("{}", tr("the request has no text (--text, or on stdin)", lang));
        return Ok(1);
    }
    static NOT_IN_NAMES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^A-Za-z0-9_.-]+").unwrap());
    let now = chrono::Local::now();
    let name = cfg.root.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let base = format!("{}-{}", now.format("%Y%m%dT%H%M%S"), NOT_IN_NAMES.replace_all(&name, "_"));
    let folder = ws.join(".priorwork").join("requests");
    let (mut id, mut n) = (base.clone(), 1);
    while folder.join(format!("{id}.json")).exists() {
        n += 1;
        id = format!("{base}-{n}");
    }
    let path = folder.join(format!("{id}.json"));
    let data = json!({
        "format": "priorwork-request", "version": 1, "id": id, "from": "octavo", "project": shown(&project),
        "manuscript": manuscript, "kind": kind, "text": py_strip(&text),
        "created_at": now.format("%Y-%m-%dT%H:%M:%S").to_string(), "status": "open", "survey": null,
        "done_at": null, "note": "",
    });
    let written = std::fs::create_dir_all(&folder)
        .and_then(|()| pytext::write_text(&path, &(pytext::dumps_indent(&data) + "\n")));
    if let Err(e) = written {
        eprintln!("{}", pytext::os_error(&e, &path));
        return Ok(1);
    }
    if as_json {
        println!("{}", py_json_dumps(&json!({"ok": true, "id": id, "path": shown(&path)})));
    } else {
        println!("{}", tr_pairs("sent the request to Priorwork: {path}", lang, &[("path", &shown(&path))]));
    }
    Ok(0)
}

// ---------------------------------------------------------------- resolve and link

/// Where marks are looked for: the manuscripts (with their appendices) and the texts in the inbox.
fn files_to_resolve(cfg: &Config) -> Vec<PathBuf> {
    cfg.sources().into_iter().map(|(_, src, _)| src).chain(files(&inbox(cfg), ".md")).collect()
}

/// How many marks could take their .bib key now (told after `octavo bib pull`).
pub fn resolvable(cfg: &Config) -> usize {
    let keys = doi_keys(cfg);
    files_to_resolve(cfg)
        .iter()
        .filter_map(|p| read_text_universal(p).ok())
        .map(|t| marks(&t).iter().filter(|d| is_doi(d) && keys.contains_key(&d.to_lowercase())).count())
        .sum()
}

fn resolve(cfg: &Config, as_json: bool, dry: bool, lang: &str) -> Result<u8, String> {
    let keys = doi_keys(cfg);
    let mut left: BTreeSet<String> = BTreeSet::new();
    let mut changed: Vec<(PathBuf, String, usize)> = Vec::new();
    for p in files_to_resolve(cfg) {
        let (new, done, rest) = replace(&read_text_universal(&p)?, &keys);
        left.extend(rest);
        if done > 0 {
            changed.push((p, new, done));
        }
    }
    if !dry {
        for (p, new, _) in &changed {
            if let Err(e) = pytext::write_text(p, new) {
                eprintln!("{}", pytext::os_error(&e, p));
                return Ok(1);
            }
        }
    }
    let total: usize = changed.iter().map(|(_, _, n)| n).sum();
    let left: Vec<String> = left.into_iter().collect();
    if as_json {
        let files: Vec<Value> = changed.iter().map(|(p, _, n)| json!({"path": shown(p), "replaced": n})).collect();
        let out = json!({"ok": true, "replaced": total, "dry_run": dry, "files": files, "left": left});
        println!("{}", py_json_dumps(&out));
        return Ok(0);
    }
    let count = |en: &str, n: usize| tr_slots(en, lang, &slot_map(&[("n", n.into())]));
    for (p, _, n) in &changed {
        println!("  {}: {}", cfg.rel(p), count("{n} {n|mark|marks}", *n));
    }
    println!(
        "{}{}",
        dry_note(dry, lang),
        count("replaced {n} Priorwork {n|mark|marks} with the .bib keys", total)
    );
    if !left.is_empty() {
        println!(
            "{}",
            tr_pairs(
                "not in the .bib yet ({n}): add them to Zotero and octavo bib pull: {marks}",
                lang,
                &[("n", &left.len().to_string()), ("marks", &left.join(", "))]
            )
        );
    }
    Ok(0)
}

fn dry_note(dry: bool, lang: &str) -> String {
    if dry { format!("{} ", tr("(dry run — nothing changed)", lang)) } else { String::new() }
}

/// Add the surveys' Zotero collections to `zotero_linked`.
fn link(
    cfg: &Config,
    rows: &[Map<String, Value>],
    survey: &str,
    as_json: bool,
    dry: bool,
    lang: &str,
) -> Result<u8, String> {
    let picked: Vec<&Map<String, Value>> = rows
        .iter()
        .filter(|r| r.contains_key("survey") && (survey.is_empty() || r["survey"].as_str() == Some(survey)))
        .collect();
    if !survey.is_empty() && picked.is_empty() {
        let dir = cfg.rel(&inbox(cfg));
        eprintln!("{}", tr_pairs("no survey called {name} in {dir}", lang, &[("name", survey), ("dir", &dir)]));
        return Ok(1);
    }
    let mut all: Vec<String> = match cfg.values.get("zotero_linked") {
        Some(Value::Array(_)) => {
            names(cfg, "zotero_linked").into_iter().filter(|n| !py_strip(n).is_empty()).collect()
        }
        _ => names(cfg, "zotero_linked"),
    };
    let mut added: Vec<String> = Vec::new();
    for r in picked {
        let Some(name) = r["collection"].as_str().filter(|n| !n.is_empty()) else { continue };
        if r["collection_in"].is_null() && !all.iter().any(|x| x == name) {
            all.push(name.to_string());
            added.push(name.to_string());
        }
    }
    if !added.is_empty() && !dry {
        match set_linked(cfg, &all, lang)? {
            Ok(()) => {}
            // Python stops with a traceback here
            Err(_) if as_json => return Err("octavo.toml cannot be edited".into()),
            Err(why) => {
                eprintln!("{why}");
                return Ok(1);
            }
        }
    }
    if as_json {
        println!("{}", py_json_dumps(&json!({"ok": true, "added": added, "dry_run": dry})));
    } else if added.is_empty() {
        println!("{}", tr("nothing to link: every survey's collection is already the main or a linked one", lang));
    } else {
        println!(
            "{}{}",
            dry_note(dry, lang),
            tr_pairs("linked: {names}", lang, &[("names", &added.join(", "))])
        );
    }
    Ok(0)
}

/// `confedit.set_value(…, 'zotero_linked', …)`: the inner `Err` is what the user is told.
fn set_linked(cfg: &Config, all: &[String], lang: &str) -> Result<Result<(), String>, String> {
    // Python hands the names over as JSON text read back as a Python list: a character outside the
    // BMP becomes two halves there, and the file cannot be written
    if all.iter().any(|n| n.chars().any(|c| c as u32 > 0xffff)) {
        return Err("a collection name outside the BMP".into());
    }
    let got: Vec<&str> = all.iter().map(|n| py_strip(n)).filter(|n| !n.is_empty()).collect();
    let key = "zotero_linked";
    if got.is_empty() {
        return Ok(Err(tr_pairs("{key} cannot be empty", lang, &[("key", key)])));
    }
    let value = match got[..] {
        [one] => json!(one),
        _ => json!(got),
    };
    let path = cfg.source.clone().ok_or("no settings file")?;
    let text = read_text_universal(&path)?;
    let Some(new) = crate::confedit::with_setting(&text, key, &value, lang) else {
        let why = "{key} spans several lines in octavo.toml — edit it by hand";
        return Ok(Err(tr_pairs(why, lang, &[("key", key)])));
    };
    if new == text {
        return Ok(Ok(()));
    }
    // read back as settings before the file is touched, from the same folder
    let tmp = path.with_file_name(format!(".octavo-config-{}.toml", std::process::id()));
    std::fs::write(&tmp, &new).map_err(|e| e.to_string())?;
    let read = config::load(Some(&tmp));
    let _ = std::fs::remove_file(&tmp);
    read.map_err(|_| "the edited settings are refused")?;
    pytext::write_text(&path, &new).map_err(|e| e.to_string())?;
    Ok(Ok(()))
}
