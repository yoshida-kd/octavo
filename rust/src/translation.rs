//! `octavo translation`: a manuscript and its version in another language, section by section
//!. The record `docs/<name>/translation.json` is the one the Python CLI writes.
//! Octavo translates nothing.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::cli_json::{hex_sha256, py_json_dumps_indent, read_text_universal, tr};
use crate::argparse;
use crate::cmdkit::{Said, chars, document, pad, refuse, say};
use crate::config::{Config, Document};
use crate::prepare::preprocess::{is_py_ws, py_strip};
use crate::prepare::{crossref, md, values};
use crate::pyre::PY_WORD;
use crate::writing::Res;

const FRONT_KEYS: [&str; 3] = ["title", "subtitle", "abstract"];
static LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("#([{PY_WORD}:.-]+)")).unwrap());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Synced,
    Unsynced,
    MainChanged,
    OtherChanged,
    BothChanged,
    OnlyMain,
    OnlyOther,
}

impl State {
    pub(crate) fn name(self) -> &'static str {
        match self {
            State::Synced => "synced",
            State::Unsynced => "unsynced",
            State::MainChanged => "main-changed",
            State::OtherChanged => "other-changed",
            State::BothChanged => "both-changed",
            State::OnlyMain => "only-main",
            State::OnlyOther => "only-other",
        }
    }

    pub(crate) fn text(self, lang: &str) -> &'static str {
        let en = match self {
            State::Synced => "matched",
            State::Unsynced => "never matched",
            State::MainChanged => "the main manuscript changed",
            State::OtherChanged => "this language changed",
            State::BothChanged => "both changed",
            State::OnlyMain => "only in the main manuscript",
            State::OnlyOther => "only in this language",
        };
        tr(en, lang)
    }
}

/// A heading with its text, down to the next heading.
#[derive(Debug, Clone)]
pub(crate) struct Section {
    pub key: String,
    pub title: String,
    pub line: usize,
    pub text: String,
    appendix: bool,
}

impl Section {
    fn digest(&self) -> String {
        // a lock is no change to the text
        let unlocked = self.text.split('\n').filter(|l| !md::is_lock(l)).collect::<Vec<_>>().join("\n");
        let lines: Vec<&str> =
            py_strip(&unlocked).split('\n').map(|ln| ln.trim_end_matches(is_py_ws)).collect();
        hex_sha256(lines.join("\n").as_bytes())[..16].to_string()
    }
}

/// The manuscript's sections. A section's key is its label, or where it stands under its parent.
pub(crate) fn sections(text: &str, appendix: bool, lang: &str) -> Res<Vec<Section>> {
    let (meta, body) = md::split_front_matter(text);
    let prefix = if appendix { "appendix:" } else { "" };
    let head_lines = text[..text.len() - body.len()].matches('\n').count();
    let mut out = Vec::new();
    let mut front = Vec::new();
    for k in FRONT_KEYS {
        match meta.get(k) {
            Some(Value::String(s)) if !s.is_empty() => front.push(format!("{k}: {s}")),
            None | Some(Value::Null | Value::String(_)) => {}
            Some(_) => return Err(format!("a list for `{k}` in a manuscript's front matter")),
        }
    }
    if !front.is_empty() && !appendix {
        out.push(Section {
            key: "_front".to_string(),
            title: tr("title and abstract", lang).to_string(),
            line: 1,
            text: front.join("\n"),
            appendix,
        });
    }
    let body = md::drop_references(&body);
    let lines: Vec<&str> = body.split('\n').collect();
    let mut heads: Vec<(usize, usize, String, String)> = Vec::new();
    let mut fence: Option<String> = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(f) = md::FENCE_LINE.captures(line) {
            fence = match fence {
                Some(open) if open == f[1] => None,
                Some(open) => Some(open),
                None => Some(f[1].to_string()),
            };
        } else if fence.is_none()
            && let Some(h) = crossref::HEADING.captures(line)
        {
            let title = py_strip(py_strip(&h["title"]).trim_end_matches('#')).to_string();
            let attr = h.name("attr").map_or(String::new(), |a| a.as_str().to_string());
            heads.push((i, h["hash"].len(), title, attr));
        }
    }
    let first = heads.first().map_or(lines.len(), |h| h.0);
    let before = lines[..first].join("\n");
    if !py_strip(&md::blank_locks(&before)).is_empty() {
        out.push(Section {
            key: format!("{prefix}_preamble"),
            title: tr("before the first heading", lang).to_string(),
            line: head_lines + 1,
            text: py_strip(&before).to_string(),
            appendix,
        });
    }
    let mut above: Vec<(usize, String)> = Vec::new();
    let mut unlabelled: HashMap<(String, usize), usize> = HashMap::new();
    for (n, (i, depth, title, attr)) in heads.iter().enumerate() {
        while above.last().is_some_and(|(d, _)| d >= depth) {
            above.pop();
        }
        let parent = above.last().map_or("", |(_, k)| k).to_string();
        let key = match LABEL.captures(attr) {
            Some(m) => format!("{prefix}{}", &m[1]),
            None => {
                let c = unlabelled.entry((parent.clone(), *depth)).or_insert(0);
                *c += 1;
                if parent.is_empty() { format!("{prefix}h{depth}.{c}") } else { format!("{parent}/h{depth}.{c}") }
            }
        };
        above.push((*depth, key.clone()));
        let end = heads.get(n + 1).map_or(lines.len(), |h| h.0);
        out.push(Section {
            key,
            title: title.clone(),
            line: head_lines + i + 1,
            text: lines[*i..end].join("\n"),
            appendix,
        });
    }
    Ok(out)
}

/// What a translation leaves as it is: references, labels, citations and the names of values.
fn facts(text: &str, kinds: &[String]) -> [BTreeSet<String>; 4] {
    let (masked, _) = values::mask_code(text);
    let short: Vec<&str> = kinds.iter().map(String::as_str).collect();
    let labels = crossref::build_label_re(kinds);
    let without_headings: Vec<&str> =
        masked.split('\n').filter(|ln| !crossref::HEADING.is_match(ln)).collect();
    [
        crossref::labels_referred_to(&masked, &short),
        labels
            .captures_iter(&without_headings.join("\n"))
            .filter_map(Result::ok)
            .filter_map(|m| m.name("label").map(|l| l.as_str().to_string()))
            .collect(),
        md::cited_keys(text, Some(&short)),
        values::PLACEHOLDER.captures_iter(&masked).map(|m| m["name"].to_string()).collect(),
    ]
}
const FACTS: [(&str, &str); 4] =
    [("refs", "references"), ("labels", "labels"), ("cites", "citations"), ("values", "values")];

/// What only one of the two sides has, by the place in `FACTS`.
type Differs = Vec<(usize, Vec<String>, Vec<String>)>;

pub(crate) struct Row {
    pub key: String,
    pub state: State,
    pub main: Option<Section>,
    pub other: Option<Section>,
    pub differs: Differs,
}

/// (main, other) for every manuscript in another language.
pub(crate) fn pairs(cfg: &Config) -> Vec<(&Document, &Document)> {
    let named = |name: &str| cfg.documents.iter().find(|d| d.name == name);
    cfg.documents.iter().filter_map(|d| Some((named(d.translation_of.as_deref()?)?, d))).collect()
}

fn find_pair(cfg: &Config, name: &str, want: Option<&str>, lang: &str) -> Res<Result<(Document, Document), String>> {
    let doc = match document(cfg, name, lang) {
        Ok(d) => d,
        Err(message) => return Ok(Err(message)),
    };
    if let Some(main) = &doc.translation_of {
        let main = cfg.documents.iter().find(|d| d.name == *main).ok_or("a main manuscript that is not there")?;
        return Ok(Ok((main.clone(), doc)));
    }
    let others: Vec<&Document> = cfg
        .documents
        .iter()
        .filter(|d| d.translation_of.as_ref() == Some(&doc.name) && want.is_none_or(|w| d.lang.as_deref() == Some(w)))
        .collect();
    Ok(match others.as_slice() {
        [one] => Ok((doc, (*one).clone())),
        [] => {
            let kind = if doc.profile == "paper" { "paper" } else { "slides" };
            let to = if doc_lang(cfg, &doc)? == "ja" { "en" } else { "ja" };
            Err(say(
                "{name} has no manuscript in another language (add one with: octavo new {kind} {name} --lang {lang})",
                lang,
                [("name", doc.name.into()), ("kind", kind.into()), ("lang", to.into())],
            ))
        }
        _ => Err(say(
            "{name} has manuscripts in several languages; say which with --lang",
            lang,
            [("name", doc.name.into())],
        )),
    })
}

fn doc_lang(cfg: &Config, doc: &Document) -> Res<String> {
    let view = cfg.for_document(doc).map_err(|_| "config::for_document refused")?;
    Ok(view.values.get("lang").and_then(Value::as_str).unwrap_or("").to_string())
}

fn record_path(main: &Document) -> PathBuf {
    main.src.with_file_name("translation.json")
}

fn load_record(main: &Document) -> Map<String, Value> {
    std::fs::read(record_path(main))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .and_then(|v: Value| v.as_object().cloned())
        .unwrap_or_default()
}

fn sections_of(doc: &Document, lang: &str) -> Res<Vec<Section>> {
    let mut out = Vec::new();
    if doc.src.is_file() {
        out = sections(&read_text_universal(&doc.src)?, false, lang)?;
    }
    if let Some(a) = doc.appendix.as_deref().filter(|a| a.is_file()) {
        out.extend(sections(&read_text_universal(a)?, true, lang)?);
    }
    Ok(out)
}

/// Section by section, in the main manuscript's order; those only the other has come last.
pub(crate) fn status(cfg: &Config, main: &Document, other: &Document, lang: &str) -> Res<Vec<Row>> {
    let envs = crossref::theorem_envs(
        cfg.values.get("theorem_envs").and_then(Value::as_object),
        cfg.values.get("lang").and_then(Value::as_str).unwrap_or("ja"),
    )
    .ok_or("theorem_envs this octavo does not read")?;
    let kinds = crossref::kinds_of(Some(&envs));
    let (ms, os) = (sections_of(main, lang)?, sections_of(other, lang)?);
    let by_key: HashMap<&str, &Section> = os.iter().map(|s| (s.key.as_str(), s)).collect();
    let record = load_record(main);
    let record = match record.get(other.lang.as_deref().unwrap_or("")) {
        None => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return Err("a translation.json of another shape".to_string()),
    };
    let mut rows = Vec::new();
    for s in &ms {
        let Some(&o) = by_key.get(s.key.as_str()) else {
            rows.push(Row {
                key: s.key.clone(),
                state: State::OnlyMain,
                main: Some(s.clone()),
                other: None,
                differs: Vec::new(),
            });
            continue;
        };
        let state = match record.get(&s.key).and_then(Value::as_object) {
            None => State::Unsynced,
            Some(r) => {
                let changed = |side: &str, s: &Section| r.get(side).and_then(Value::as_str) != Some(&s.digest());
                match (changed("main", s), changed("other", o)) {
                    (true, true) => State::BothChanged,
                    (true, false) => State::MainChanged,
                    (false, true) => State::OtherChanged,
                    (false, false) => State::Synced,
                }
            }
        };
        let differs = facts(&s.text, &kinds)
            .iter()
            .zip(&facts(&o.text, &kinds))
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, (a, b))| (i, a.difference(b).cloned().collect(), b.difference(a).cloned().collect()))
            .collect();
        rows.push(Row { key: s.key.clone(), state, main: Some(s.clone()), other: Some(o.clone()), differs });
    }
    let known: BTreeSet<&str> = ms.iter().map(|s| s.key.as_str()).collect();
    rows.extend(os.iter().filter(|o| !known.contains(o.key.as_str())).map(|o| Row {
        key: o.key.clone(),
        state: State::OnlyOther,
        main: None,
        other: Some(o.clone()),
        differs: Vec::new(),
    }));
    Ok(rows)
}

/// The keys in order, at every depth (`sort_keys=True`).
pub(crate) fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// A record as Octavo keeps it in git: keys sorted, one to a line.
pub(crate) fn write_record(path: &Path, v: &Value) -> std::io::Result<()> {
    std::fs::write(path, py_json_dumps_indent(&sorted(v)) + "\n")
}

/// Record the sections (`keys`, or all in both) as matched as they are now. The inner `Err` is a message.
fn mark(cfg: &Config, main: &Document, other: &Document, keys: &[String], lang: &str) -> Res<Result<usize, String>> {
    let rows = status(cfg, main, other, lang)?;
    // where a key comes twice, the later one counts
    let both: HashMap<&str, (&Section, &Section)> = rows
        .iter()
        .filter_map(|r| Some((r.key.as_str(), (r.main.as_ref()?, r.other.as_ref()?))))
        .collect();
    let bad: Vec<&str> = keys.iter().map(String::as_str).filter(|k| !both.contains_key(k)).collect();
    if !bad.is_empty() {
        return Ok(Err(say("no section in both manuscripts: {keys}", lang, [("keys", bad.join(", ").into())])));
    }
    let chosen: Vec<&str> =
        if keys.is_empty() { both.keys().copied().collect() } else { keys.iter().map(String::as_str).collect() };
    let mut record = load_record(main);
    let mine = record.entry(other.lang.clone().unwrap_or_default()).or_insert_with(|| json!({}));
    let mine = mine.as_object_mut().ok_or("a translation.json of another shape")?;
    for k in &chosen {
        let (m, o) = both[k];
        mine.insert((*k).to_string(), json!({"main": m.digest(), "other": o.digest()}));
    }
    mine.retain(|k, _| rows.iter().any(|r| r.key == *k));
    write_record(&record_path(main), &record.into()).map_err(|e| format!("translation.json: {e}"))?;
    Ok(Ok(chosen.len()))
}

pub(crate) fn differs_text(differs: &Differs, lang: &str) -> Vec<String> {
    differs
        .iter()
        .map(|(i, a, b)| {
            let mut bits = Vec::new();
            for (en, items) in
                [("only in the main manuscript: {items}", a), ("only in this language: {items}", b)]
            {
                if !items.is_empty() {
                    bits.push(say(en, lang, [("items", items.join(", ").into())]));
                }
            }
            format!("{}: {}", tr(FACTS[*i].1, lang), bits.join("; "))
        })
        .collect()
}

/// What is needed to bring one section in line, for whoever translates it.
fn material(cfg: &Config, main: &Document, other: &Document, key: &str, lang: &str) -> Res<Result<String, String>> {
    let rows = status(cfg, main, other, lang)?;
    let Some(r) = rows.iter().rev().find(|r| r.key == key) else {
        return Ok(Err(say(
            "no section called {key} (octavo translation {doc} lists them)",
            lang,
            [("key", key.into()), ("doc", main.name.clone().into())],
        )));
    };
    let (mlang, olang) = (doc_lang(cfg, main)?, doc_lang(cfg, other)?);
    let mut out = vec![
        say("# Section {key}: {state}", lang, [("key", key.into()), ("state", r.state.text(lang).into())]),
        String::new(),
        say(
            "The main manuscript ({main_lang}) and the one in {other_lang} should say the same thing. Translate or adjust the side that is behind; keep every label, reference (@fig-…), citation and {{value}} exactly as it is; do not translate them.",
            lang,
            [("main_lang", mlang.into()), ("other_lang", olang.clone().into())],
        ),
        String::new(),
    ];
    let there = say("Manuscript in {lang}", lang, [("lang", olang.into())]);
    for (title, s, d) in [(tr("Main manuscript", lang), &r.main, main), (&there, &r.other, other)] {
        let at = s.as_ref().map_or(String::new(), |s| format!(":{}", s.line));
        out.push(format!("## {title} — {}{at}", cfg.rel(source_of(s.as_ref(), d))));
        out.push(String::new());
        out.push(s.as_ref().map_or(tr("(not written yet)", lang), |s| py_strip(&s.text)).to_string());
        out.push(String::new());
    }
    if !r.differs.is_empty() {
        out.push(tr("## What differs", lang).to_string());
        out.push(String::new());
        out.extend(differs_text(&r.differs, lang).iter().map(|x| format!("- {x}")));
        out.push(String::new());
    }
    let terms = cfg.root.join("notes").join("writing").join("terms.csv");
    if terms.is_file() {
        out.push(say("## Terms ({file})", lang, [("file", "notes/writing/terms.csv".into())]));
        out.push(String::new());
        out.push(py_strip(&read_text_universal(&terms)?).to_string());
        out.push(String::new());
    }
    out.push(say(
        "When the two agree, record it with: octavo translation {doc} --mark {key}",
        lang,
        [("doc", other.name.clone().into()), ("key", key.into())],
    ));
    Ok(Ok(out.join("\n") + "\n"))
}

fn source_of<'a>(s: Option<&Section>, d: &'a Document) -> &'a Path {
    match &d.appendix {
        Some(a) if s.is_some_and(|s| s.appendix) => a,
        _ => &d.src,
    }
}

/// What `octavo check` says of the manuscripts in another language: (document, line).
pub(crate) fn collect(cfg: &Config, lang: &str) -> Res<Vec<(String, String)>> {
    let mut out = Vec::new();
    for (main, other) in pairs(cfg) {
        let rows = status(cfg, main, other, lang)?;
        let mut stale = Vec::new();
        for r in &rows {
            if let (None, Some(s)) | (Some(s), None) = (&r.main, &r.other) {
                out.push((other.name.clone(), format!("{} ({}): {}", r.key, s.title, r.state.text(lang))));
            } else if !r.differs.is_empty() {
                out.push((other.name.clone(), format!("{}: {}", r.key, differs_text(&r.differs, lang).join("; "))));
            }
            if matches!(r.state, State::MainChanged | State::OtherChanged | State::BothChanged) {
                stale.push(r.key.as_str());
            }
        }
        if !stale.is_empty() {
            let slots = [("keys", stale.join(", ").into())];
            out.push((other.name.clone(), say("changed since they were last matched: {keys}", lang, slots)));
        }
    }
    Ok(out)
}

/// `octavo translation [NAME] [--lang L] [--mark [KEY …] | --print KEY] [--json]`.
pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let args = argparse::given(args)?;
    let want = args.many("--lang").and_then(|v| v.last()).map(String::as_str);
    if args.positional.len() > 1 || want.is_some_and(|w| w != "ja" && w != "en") {
        return Err("arguments this octavo does not read".to_string());
    }
    let lang = crate::i18n::language();
    let cfg = args.load_config()?;
    let mut said = Said::default();
    let Some(name) = args.positional.first() else {
        return overview(&cfg, args.has("--json"), said, lang);
    };
    let (main, other) = match find_pair(&cfg, name, want, lang)? {
        Ok(found) => found,
        Err(message) => return Ok(refuse(message, 1)),
    };
    let record = cfg.rel(&record_path(&main));
    if let Some(key) = args.one("--print") {
        return Ok(match material(&cfg, &main, &other, key, lang)? {
            Err(message) => refuse(message, 1),
            Ok(text) => {
                said.out = text;
                said.done(0)
            }
        });
    }
    if let Some(keys) = args.many("--mark") {
        return Ok(match mark(&cfg, &main, &other, keys, lang)? {
            Err(message) => refuse(message, 1),
            Ok(n) => {
                said.line(say(
                    "recorded {n} {n|section|sections} as matched in {file}",
                    lang,
                    [("n", n.into()), ("file", record.into())],
                ));
                said.done(0)
            }
        });
    }
    let rows = status(&cfg, &main, &other, lang)?;
    if args.has("--json") {
        let side = |s: &Option<Section>, d: &Document| match s {
            None => Value::Null,
            Some(s) => json!({"title": s.title, "line": s.line, "file": cfg.rel(source_of(Some(s), d))}),
        };
        let sections: Vec<Value> = rows
            .iter()
            .map(|r| {
                let differs: Map<String, Value> = r
                    .differs
                    .iter()
                    .map(|(i, a, b)| (FACTS[*i].0.to_string(), json!({"main_only": a, "other_only": b})))
                    .collect();
                json!({
                    "key": r.key, "state": r.state.name(), "main": side(&r.main, &main),
                    "other": side(&r.other, &other), "differs": differs,
                })
            })
            .collect();
        said.json(&json!({
            "main": main.name, "other": other.name, "lang": other.lang, "record": record, "sections": sections,
        }));
        return Ok(said.done(0));
    }
    said.line(format!("{} <-> {}", main.name, other.name));
    let width = rows.iter().map(|r| chars(&r.key)).max().unwrap_or(0);
    for r in &rows {
        let title = r.main.as_ref().or(r.other.as_ref()).map_or("", |s| &s.title);
        said.line(format!("  {}  {}  {title}", pad(&r.key, width), pad(r.state.text(lang), 30)));
        for line in differs_text(&r.differs, lang) {
            said.line(format!("{}{line}", " ".repeat(width + 4)));
        }
    }
    if rows.iter().any(|r| r.state != State::Synced) {
        said.line(format!(
            "\n{}",
            say(
                "octavo translation {doc} --print <key> gives what is needed to bring a section in line; --mark <key> records it as matched",
                lang,
                [("doc", other.name.into())]
            )
        ));
    }
    Ok(said.done(0))
}

fn overview(cfg: &Config, as_json: bool, mut said: Said, lang: &str) -> Result<ExitCode, String> {
    let found = pairs(cfg);
    if as_json {
        let all: Vec<Value> = found
            .iter()
            .map(|(m, o)| json!({"main": m.name, "other": o.name, "lang": o.lang}))
            .collect();
        said.json(&json!({"pairs": all}));
        return Ok(said.done(0));
    }
    if found.is_empty() {
        said.line(tr(
            "no manuscript has a version in another language (docs/<name>/<name>.en.md or .ja.md; octavo new paper <name> --lang en adds one)",
            lang,
        ));
    }
    for (m, o) in found {
        let rows = status(cfg, m, o, lang)?;
        let behind = rows.iter().filter(|r| r.state != State::Synced).count();
        said.line(format!(
            "  {} {}",
            pad(&o.name, 24),
            say(
                "{n} of {total} {total|section|sections} to look at",
                lang,
                [("n", behind.into()), ("total", rows.len().into())]
            )
        ));
    }
    Ok(said.done(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_without_a_label_is_named_by_its_place() {
        let text = "---\ntitle: T\n---\n\nFirst.\n\n# A {#sec-a}\n\n## B\n\n## C ##\n\n# D\n\n```\n# no\n```\n\n## E\n";
        let got = sections(text, false, "en").unwrap();
        let keys: Vec<&str> = got.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["_front", "_preamble", "sec-a", "sec-a/h2.1", "sec-a/h2.2", "h1.1", "h1.1/h2.1"]);
        assert_eq!((got[2].line, got[4].title.as_str()), (7, "C"));
        assert_eq!(sections("# A\n", true, "en").unwrap()[0].key, "appendix:h1.1");
    }

    #[test]
    fn what_a_translation_keeps_is_compared() {
        let kinds = crossref::kinds_of(None);
        let [refs, labels, cites, values] =
            facts("図は@fig-aで [-@tbl-b] [@key2020] {{n:.1f}} `@fig-no`\n\n![x](x.png){#fig-c}\n# H {#sec-h}", &kinds);
        let list = |s: BTreeSet<String>| s.into_iter().collect::<Vec<_>>().join(" ");
        assert_eq!(list(refs), "fig-a tbl-b");
        assert_eq!(list(labels), "fig-c");
        assert_eq!(list(cites), "key2020");
        assert_eq!(list(values), "n");
    }

    #[test]
    fn sections_match_by_label_then_by_order() {
        let ja = "---\ntitle: 題\n---\n\n# はじめに {#sec-intro}\n\n文。\n\n## 背景\n\nA\n\n## 問い\n\nB\n";
        let en = "---\ntitle: Title\n---\n\n# Introduction {#sec-intro}\n\nText.\n\n## Background\n\nA\n\n## Question\n\nB\n";
        let keys = |text, appendix| {
            sections(text, appendix, "en")
                .unwrap()
                .into_iter()
                .map(|s| s.key)
                .collect::<Vec<_>>()
        };
        let a = keys(ja, false);
        assert_eq!(a, ["_front", "sec-intro", "sec-intro/h2.1", "sec-intro/h2.2"]);
        assert_eq!(a, keys(en, false));
        assert_eq!(keys("# A\n\nx\n", true), ["appendix:h1.1"]);
    }
}
