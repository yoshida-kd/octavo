//! `octavo bib tidy`: sorting the main Zotero collection by the manuscripts' sections, ported from
//! `octavo/zotero.py` (`tidy_plan`, `tidy_apply`), `crossref.py::printed_sections` and
//! `cli.py::bib_tidy`. Only which collections an item is in is ever written, and the collections made
//! for the sorting; never an item itself.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::cli_json::{self, difflib_close_match, py_json_dumps, read_text_universal};
use crate::config::Config;
use crate::i18n;
use crate::prepare::preprocess::{is_py_ws, py_strip, py_truthy};
use crate::prepare::{crossref, md};
use crate::argparse::Given;
use crate::pytext::{self};
use crate::zotero::{self, Collection, Fail, t};

type Res<T> = Result<T, Fail>;

const PRIORWORK: &str = "PRIORWORK:";

// ---------------------------------------------------------------- the manuscripts' sections

/// A path below the main collection and the keys cited there.
type Placed = (Vec<String>, BTreeSet<String>);

struct Section {
    /// `None` for what comes before the first heading.
    title: Option<String>,
    number: Option<String>,
    keys: BTreeSet<String>,
}

/// The sections at the shallowest heading level, numbered as in the printed document, each with the
/// keys it cites. A heading the print leaves out counts for nothing: its citations go to the section before.
fn printed_sections(
    text: &str,
    kinds: &[&str],
    keep: &HashSet<&str>,
    start: i64,
    envs: &[(String, crossref::Env)],
    appendix: bool,
) -> Vec<Section> {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?P<hash>#{1,6})[ \u{3000}]+(?P<title>.*?)[ \u{3000}]*(?:\{(?P<attr>[^}]*)\})?[ \u{3000}]*$")
            .unwrap()
    });
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^<!-- octavo-head:(\d+) -->$").unwrap());
    let (_, body) = md::split_front_matter(text);
    let body = md::drop_references(&body);
    let lines: Vec<&str> = body.split('\n').collect();
    let mut heads: Vec<(usize, usize, String)> = Vec::new();
    let mut fence: Option<String> = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(f) = md::FENCE_LINE.captures(line) {
            fence = match fence {
                Some(open) if open == f[1] => None,
                Some(open) => Some(open),
                None => Some(f[1].to_string()),
            };
            continue;
        }
        if fence.is_none()
            && let Some(h) = HEADING.captures(line)
        {
            let title = py_strip(py_strip(&h["title"]).trim_end_matches('#')).to_string();
            heads.push((i, h["hash"].len(), title));
        }
    }
    let top = heads.iter().map(|h| h.1).min().unwrap_or(1);
    let cuts: Vec<(usize, String)> =
        heads.into_iter().filter(|h| h.1 == top).map(|(i, _, title)| (i, title)).collect();

    // which headings the print keeps, and their numbers: a mark goes above each before the filtering
    let marks: Vec<String> = (0..cuts.len()).map(|j| format!("<!-- octavo-head:{j} -->")).collect();
    let mut marked: Vec<&str> = lines.clone();
    for (j, (i, _)) in cuts.iter().enumerate().rev() {
        marked.insert(*i, &marks[j]);
    }
    let kept = md::filter_divs(&marked.join("\n"), keep, false, None, None, None);
    let out_lines: Vec<&str> = kept.split('\n').collect();
    let mark_at = |line: &str| MARK.captures(py_strip(line)).and_then(|m| m[1].parse::<usize>().ok());
    let mut numbers: HashMap<usize, String> = HashMap::new();
    for item in crossref::number(&kept, "section", appendix, None, None, start, Some(envs)).items {
        if item.kind != "sec" || item.level != 1 || item.line < 1 {
            continue;
        }
        if let Some(j) = mark_at(out_lines[item.line - 1]) {
            let n = match item.number.chars().next().filter(|_| item.appendix) {
                Some(letter) => format!("A{}", letter as i64 - 'A' as i64 + 1),
                None => item.number,
            };
            numbers.insert(j, n);
        }
    }
    let printed: HashSet<usize> = out_lines.iter().filter_map(|l| mark_at(l)).collect();

    let cites = |from: usize, to: usize| md::cited_keys(&lines[from..to].join("\n"), Some(kinds));
    let mut out: Vec<Section> = Vec::new();
    let mut before = cites(0, cuts.first().map_or(lines.len(), |c| c.0));
    let mut last_number = None;
    for (j, (i, title)) in cuts.iter().enumerate() {
        let keys = cites(i + 1, cuts.get(j + 1).map_or(lines.len(), |c| c.0));
        if printed.contains(&j) {
            last_number = numbers.get(&j).cloned().or(last_number);
            out.push(Section { title: Some(title.clone()), number: last_number.clone(), keys });
        } else {
            match out.last_mut() {
                Some(last) => last.keys.extend(keys),
                None => before.extend(keys),
            }
        }
    }
    if !before.is_empty() {
        out.insert(0, Section { title: None, number: None, keys: before });
    }
    out
}

fn uncited_name(lang: &str) -> &'static str {
    if lang == "ja" { "非引用文献" } else { "Not cited" }
}

/// Where the works go below the main collection: (path, keys), a section each, below the document's
/// name when there are several.
fn section_paths(documents: &[(String, Vec<Section>)], lang: &str) -> Vec<Placed> {
    let several = documents.iter().map(|d| &d.0).collect::<HashSet<_>>().len() > 1;
    let label = |number: &Option<String>| match number {
        None => "00".to_string(),
        // two digits: Zotero sorts by name
        Some(n) => match n.parse::<u64>() {
            Ok(n) => format!("{n:02}"),
            Err(_) => n.clone(),
        },
    };
    let mut out = Vec::new();
    for (doc, sections) in documents {
        let zero = sections.iter().any(|s| s.title.is_some() && label(&s.number) == "00");
        for s in sections.iter().filter(|s| !s.keys.is_empty()) {
            let name = match &s.title {
                None => format!("{} {}", if zero { "0" } else { "00" }, if lang == "ja" { "冒頭" } else { "Opening" }),
                Some(title) => format!("{} {title}", label(&s.number)),
            };
            out.push((if several { vec![doc.clone(), name] } else { vec![name] }, s.keys.clone()));
        }
    }
    out
}

/// The language of the first manuscript: the made collections are named in it.
fn main_lang(cfg: &Config) -> Result<String, String> {
    let of = |c: &Config| c.values.get("lang").and_then(Value::as_str).unwrap_or("ja").to_string();
    match cfg.documents.iter().find(|d| d.translation_of.is_none()) {
        Some(doc) => cfg.for_document(doc).map(|c| of(&c)).map_err(|_| "a document's settings".into()),
        None => Ok(of(cfg)),
    }
}

fn tidy_sections(cfg: &Config, lang: &str) -> Result<Vec<Placed>, String> {
    let table = cfg.values.get("theorem_envs").and_then(Value::as_object);
    let cfg_lang = cfg.values.get("lang").and_then(Value::as_str).unwrap_or("ja");
    let envs = crossref::theorem_envs(table, cfg_lang).ok_or("theorem_envs")?;
    let kinds = crossref::kinds_of(Some(&envs));
    let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
    let mut docs = Vec::new();
    for (name, src, appendix) in cfg.sources() {
        let doc = cfg.documents.iter().find(|d| d.name == name).ok_or("a document")?;
        if doc.translation_of.is_some() {
            continue; // the same sections as the main manuscript's
        }
        let view = cfg.for_document(doc).map_err(|_| "a document's settings")?;
        let keep = HashSet::from(["print", "doc", "typst", "pdf", doc.profile.as_str()]);
        let start = view.values.get("first_section").and_then(Value::as_i64).unwrap_or(1);
        let text = read_text_universal(&src)?;
        docs.push((name, printed_sections(&text, &kinds, &keep, start, &envs, appendix)));
    }
    Ok(section_paths(&docs, lang))
}

// ---------------------------------------------------------------- the plan

/// An item of the library, as `zotero::synced_items` keeps it.
struct Item {
    item: String,
    version: Value,
    collections: Vec<String>,
    cite: String,
    pinned: bool,
    title: String,
    doi: String,
}

impl Item {
    fn of(v: &Value) -> Self {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Item {
            item: s("item"),
            version: v["version"].clone(),
            collections: v["collections"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect(),
            cite: s("cite"),
            pinned: py_truthy(&v["pinned"]),
            title: s("title"),
            doi: s("doi"),
        }
    }
}

/// One item to move: the collections it will be in. A collection still to make is `new:<path>`.
struct Job {
    key: String,
    item: String,
    version: Value,
    new: Vec<String>,
    title: String,
    pinned: bool,
    to: Vec<String>,
    /// For an item to add: where it was found, `linked` or `library`, and the Priorwork mark it is cited by.
    from: Option<(String, &'static str)>,
    mark: Option<String>,
}

impl Job {
    fn as_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("key".into(), self.key.clone().into());
        m.insert("title".into(), self.title.clone().into());
        m.insert("pinned".into(), self.pinned.into());
        m.insert("to".into(), json!(self.to));
        if let Some((from, place)) = &self.from {
            m.insert("from".into(), from.clone().into());
            m.insert("where".into(), (*place).into());
        }
        if let Some(mark) = &self.mark {
            m.insert("mark".into(), mark.clone().into());
        }
        Value::Object(m)
    }

    fn picked(&self, keys: Option<&[String]>) -> bool {
        keys.is_none_or(|ks| ks.contains(&self.key) || self.mark.as_ref().is_some_and(|m| ks.contains(m)))
    }
}

struct Create {
    refer: String,
    name: String,
    parent: String,
    path: String,
}

struct Rename {
    key: String,
    name: String,
    version: Value,
    from: String,
    path: String,
}

struct Plan {
    main: String,
    linked: Vec<String>,
    add: Vec<Job>,
    sort: Vec<Job>,
    uncited: Vec<Job>,
    /// (key, title)
    unpinned: Vec<(String, String)>,
    not_found: Vec<String>,
    near: Vec<(String, String)>,
    create: Vec<Create>,
    rename: Vec<Rename>,
    delete: Vec<Collection>,
    /// The collections Octavo made that Zotero still has.
    made: Map<String, Value>,
}

fn clean_name(s: &str) -> String {
    let s = s.split(is_py_ws).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    if s.is_empty() { "-".into() } else { s }
}

/// `07 Hiring` -> `Hiring`: the same section under another number.
fn title_of(name: &str) -> &str {
    static NUMBERED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\d+|A\d+)\s+").unwrap());
    NUMBERED.find(name).map_or(name, |m| &name[m.end()..])
}

/// The places below the main collection, found or planned.
struct Places<'a> {
    cols: &'a [Collection],
    home: &'a Collection,
    made: &'a Map<String, Value>,
    /// (parent, name) -> key
    child: HashMap<(&'a str, &'a str), &'a str>,
    /// Collections that keep their name, so not to be renamed for another section.
    taken: HashSet<String>,
    slot: Vec<(Vec<String>, String)>,
    create: Vec<Create>,
    rename: Vec<Rename>,
}

impl Places<'_> {
    fn child(&self, parent: &str, name: &str) -> Option<&str> {
        self.child.get(&(parent, name)).copied()
    }

    /// The collection for this path: one there is, one made before to be renamed, or one to make.
    fn place(&mut self, rel: &[String]) -> String {
        if let Some((_, key)) = self.slot.iter().find(|(r, _)| r == rel) {
            return key.clone();
        }
        let (last, above) = rel.split_last().expect("a path has a name");
        let parent = if above.is_empty() { self.home.key.clone() } else { self.place(above) };
        let name = clean_name(last);
        let mut key = self.child(&parent, &name).map(str::to_string);
        if key.is_none() {
            let old = self.cols.iter().find(|c| {
                self.made.contains_key(&c.key)
                    && c.parent == parent
                    && c.name != name
                    && title_of(&c.name) == title_of(&name)
                    && !self.slot.iter().any(|(_, k)| *k == c.key)
                    && !self.taken.contains(&c.key)
            });
            if let Some(old) = old {
                self.taken.insert(old.key.clone());
                let above = old.path.rsplit_once(" / ").map_or(old.path.as_str(), |(a, _)| a);
                self.rename.push(Rename {
                    key: old.key.clone(),
                    name: name.clone(),
                    version: old.version.clone(),
                    from: old.path.clone(),
                    path: format!("{above} / {name}"),
                });
                key = Some(old.key.clone());
            }
        }
        let key = key.unwrap_or_else(|| {
            let path = rel.iter().map(|x| clean_name(x)).collect::<Vec<_>>().join(" / ");
            let refer = format!("new:{path}");
            let path = format!("{} / {path}", self.home.path);
            self.create.push(Create { refer: refer.clone(), name, parent, path });
            refer
        });
        self.slot.push((rel.to_vec(), key.clone()));
        key
    }

    fn shown(&self, refer: &str) -> String {
        match self.cols.iter().find(|c| c.key == refer) {
            Some(c) => c.path.clone(),
            None => format!("{} / {}", self.home.path, refer.strip_prefix("new:").unwrap_or(refer)),
        }
    }
}

struct Wanted<'a> {
    main: &'a [String],
    linked: &'a [String],
    cited: &'a BTreeSet<String>,
    whole_library: bool,
    sections: &'a [Placed],
    made: Map<String, Value>,
    lang: &'a str,
}

fn plan(w: Wanted<'_>) -> Res<Plan> {
    let Some(first) = w.main.first() else {
        return Err(Fail::Zotero(t(
            "set the main collection first (zotero_collection): octavo bib tidy keeps that one collection in step with the manuscripts",
            &[],
        )));
    };
    let (key, uid) = zotero::credentials();
    if key.is_empty() || uid.is_empty() {
        return Err(Fail::Zotero(t("octavo bib tidy reads Zotero through the web API: octavo bib login", &[])));
    }
    let cols = zotero::tree(&zotero::web_collections()?);
    let home = zotero::resolve(first, &cols)?;
    let in_main = zotero::targets(w.main, &cols)?;
    let main_keys: HashSet<&str> = in_main.iter().map(|c| c.key.as_str()).collect();
    let in_linked: Vec<&Collection> =
        zotero::targets(w.linked, &cols)?.into_iter().filter(|c| !main_keys.contains(c.key.as_str())).collect();
    let read: Vec<&str> = in_main.iter().chain(&in_linked).map(|c| c.key.as_str()).collect();
    let library: Vec<Item> = zotero::synced_items(&read, w.whole_library)?.iter().map(Item::of).collect();
    let mut made = w.made;
    made.retain(|k, _| cols.iter().any(|c| c.key == *k));

    let mut places = Places {
        cols: &cols,
        home,
        made: &made,
        child: cols.iter().map(|c| ((c.parent.as_str(), c.name.as_str()), c.key.as_str())).collect(),
        taken: HashSet::new(),
        slot: Vec::new(),
        create: Vec::new(),
        rename: Vec::new(),
    };
    let names: HashSet<String> = w.sections.iter().filter_map(|(r, _)| r.last()).map(|n| clean_name(n)).collect();
    places.taken = cols
        .iter()
        .filter(|c| !c.parent.is_empty() && names.contains(&c.name))
        .filter_map(|c| places.child(&c.parent, &c.name).map(str::to_string))
        .collect();

    let mut where_cited: HashMap<&str, Vec<&Vec<String>>> = HashMap::new();
    for (rel, keys) in w.sections {
        for k in keys {
            where_cited.entry(k).or_default().push(rel);
        }
    }
    let uncited_rel = vec![uncited_name(w.lang).to_string()];
    // The collections whose content Octavo decides: the main one itself, the places there are, what it made
    let mut managed: HashSet<String> = made.keys().cloned().chain([home.key.clone()]).collect();
    for rel in w.sections.iter().map(|(r, _)| r).chain([&uncited_rel]) {
        let found = rel.iter().try_fold(home.key.as_str(), |at, part| places.child(at, &clean_name(part)));
        managed.extend(found.map(str::to_string));
    }

    // A Priorwork mark cites the item with its DOI
    let marks: HashMap<String, &String> =
        w.cited.iter().filter_map(|k| Some((k.strip_prefix(PRIORWORK)?.to_lowercase(), k))).collect();
    let cites_of = |it: &Item| -> Vec<String> {
        let own = w.cited.get(&it.cite);
        own.into_iter().chain(marks.get(&it.doi).copied()).cloned().collect()
    };
    let main_items: Vec<&Item> =
        library.iter().filter(|it| it.collections.iter().any(|c| main_keys.contains(c.as_str()))).collect();
    let in_main_items: HashSet<&str> = main_items.iter().map(|it| it.item.as_str()).collect();
    let main_cites: HashSet<String> =
        main_items.iter().flat_map(|it| cites_of(it).into_iter().chain([it.cite.clone()])).collect();

    let wanted = |places: &mut Places, keys: &[String]| -> Vec<String> {
        let mut rels: Vec<&Vec<String>> = Vec::new();
        for r in keys.iter().filter_map(|k| where_cited.get(k.as_str())).flatten() {
            if !rels.contains(r) {
                rels.push(r);
            }
        }
        if rels.is_empty() { vec![home.key.clone()] } else { rels.into_iter().map(|r| places.place(r)).collect() }
    };
    let job = |places: &Places, it: &Item, want: Vec<String>| -> Option<Job> {
        let mut new: Vec<String> = it.collections.iter().filter(|c| !managed.contains(*c)).cloned().collect();
        let more: Vec<String> = want.iter().filter(|w| !new.contains(w)).cloned().collect();
        new.extend(more);
        let set = |v: &[String]| v.iter().cloned().collect::<HashSet<_>>();
        if set(&new) == set(&it.collections) {
            return None;
        }
        let to = want.iter().filter(|w| !it.collections.contains(w)).map(|w| places.shown(w)).collect();
        Some(Job {
            key: it.cite.clone(),
            item: it.item.clone(),
            version: it.version.clone(),
            new,
            title: it.title.clone(),
            pinned: it.pinned,
            to,
            from: None,
            mark: None,
        })
    };

    let (mut add, mut found): (Vec<Job>, HashSet<String>) = (Vec::new(), HashSet::new());
    let in_col = |c: &Collection, it: &Item| it.collections.contains(&c.key);
    let mut candidates: Vec<(Option<&Collection>, &Item)> = in_linked
        .iter()
        .flat_map(|c| library.iter().filter(|it| in_col(c, it)).map(|it| (Some(*c), it)))
        .collect();
    if w.whole_library {
        candidates.extend(library.iter().map(|it| (None, it)));
    }
    for (c, it) in candidates {
        let ks: Vec<String> =
            cites_of(it).into_iter().filter(|k| !main_cites.contains(k) && !found.contains(k)).collect();
        if ks.is_empty() || in_main_items.contains(it.item.as_str()) {
            continue;
        }
        found.extend(ks.iter().cloned());
        let from = match c {
            Some(c) => (c.path.clone(), "linked"),
            None => {
                let paths: Vec<&str> = it
                    .collections
                    .iter()
                    .filter_map(|x| cols.iter().find(|c| c.key == *x))
                    .map(|c| c.path.as_str())
                    .collect();
                let src = if paths.is_empty() { t("the library (in no collection)", &[]) } else { paths.join(", ") };
                (src, "library")
            }
        };
        let want = wanted(&mut places, &ks);
        if let Some(j) = job(&places, it, want) {
            let mark = ks.into_iter().find(|k| k.starts_with(PRIORWORK));
            add.push(Job { from: Some(from), mark, ..j });
        }
    }

    let (mut sort, mut uncited, mut unpinned) = (Vec::new(), Vec::new(), Vec::new());
    for it in &main_items {
        let ks = cites_of(it);
        if !ks.is_empty() {
            let want = wanted(&mut places, &ks);
            sort.extend(job(&places, it, want));
        } else if !it.pinned {
            unpinned.push((it.cite.clone(), it.title.clone()));
        } else {
            let want = vec![places.place(&uncited_rel)];
            uncited.extend(job(&places, it, want));
        }
    }

    // The collections Octavo made that end up empty, children first
    let mut after: HashMap<&str, &[String]> =
        main_items.iter().map(|it| (it.item.as_str(), &it.collections[..])).collect();
    for j in add.iter().chain(&sort).chain(&uncited) {
        after.insert(&j.item, &j.new);
    }
    let mut used: HashSet<&str> = after.values().flat_map(|v| v.iter().map(String::as_str)).collect();
    used.extend(places.slot.iter().map(|(_, k)| k.as_str()));
    let mut delete: Vec<Collection> = Vec::new();
    for c in cols.iter().rev().filter(|c| made.contains_key(&c.key) && !used.contains(c.key.as_str())) {
        let gone = |x: &Collection| delete.iter().any(|d| d.key == x.key);
        if cols.iter().filter(|x| x.parent == c.key).all(gone) {
            delete.push(c.clone());
        }
    }

    let not_found: Vec<String> =
        w.cited.iter().filter(|k| !main_cites.contains(*k) && !found.contains(*k)).cloned().collect();
    let known: BTreeSet<&str> = library.iter().map(|it| it.cite.as_str()).filter(|c| !c.is_empty()).collect();
    let near = not_found
        .iter()
        .filter(|k| !k.starts_with(PRIORWORK))
        .filter_map(|k| Some((k.clone(), near_key(k, &known)?)))
        .collect();
    let Places { create, rename, .. } = places;
    add.sort_by(|a, b| a.key.cmp(&b.key));
    sort.sort_by(|a, b| a.key.cmp(&b.key));
    uncited.sort_by(|a, b| a.key.cmp(&b.key));
    unpinned.sort_by(|a, b| a.0.cmp(&b.0));
    let (main, linked) = (home.path.clone(), in_linked.iter().map(|c| c.path.clone()).collect());
    Ok(Plan { main, linked, add, sort, uncited, unpinned, not_found, near, create, rename, delete, made })
}

/// A key that looks like this one mistyped; first one that differs only in the letter after the year.
fn near_key(key: &str, known: &BTreeSet<&str>) -> Option<String> {
    let base = |k: &str| k.trim_end_matches(|c: char| c.is_ascii_lowercase()).to_string();
    let same = |k: &&&str| **k != key && base(k) == base(key) && (k.starts_with(key) || key.starts_with(**k));
    if let Some(k) = known.iter().find(same) {
        return Some(k.to_string());
    }
    difflib_close_match(key, &known.iter().copied().collect::<Vec<_>>(), 0.75)
}

// ---------------------------------------------------------------- carrying it out

#[derive(Default)]
struct Done {
    done: Vec<String>,
    /// (what, why)
    failed: Vec<(String, String)>,
    created: Vec<Value>,
    deleted: Vec<String>,
    renamed: Vec<String>,
}

/// Make a collection below `parent` and give its key.
fn create_collection(name: &str, parent: &str) -> Res<String> {
    let text =
        zotero::web_send("POST", "/collections", Some(&json!([{"name": name, "parentCollection": parent}])), None)?;
    let got: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let first = |k: &str| got.get(k).and_then(|x| x.get("0"));
    let key = first("successful").and_then(|m| m.get("key")).or_else(|| first("success"));
    if let Some(key) = key.and_then(Value::as_str).filter(|k| !k.is_empty()) {
        return Ok(key.to_string());
    }
    let why = first("failed").and_then(|m| m.get("message")).and_then(Value::as_str).filter(|m| !m.is_empty());
    let why = why.map(str::to_string).unwrap_or_else(|| text.chars().take(200).collect());
    Err(Fail::Zotero(t("Zotero did not make the collection {name} ({why})", &[("name", name), ("why", &why)])))
}

/// Change Zotero as planned (`keys`: these works only). Empty collections are deleted only when all of
/// it was asked for and nothing failed.
fn apply(plan: &Plan, keys: Option<&[String]>, made: &mut Map<String, Value>) -> Done {
    let mut d = Done::default();
    let named = |path: &str| t("collection {path}", &[("path", path)]);
    let jobs: Vec<&Job> =
        plan.add.iter().chain(&plan.sort).chain(&plan.uncited).filter(|j| j.picked(keys)).collect();
    let needed: HashSet<&str> =
        jobs.iter().flat_map(|j| &j.new).map(String::as_str).filter(|r| r.starts_with("new:")).collect();
    for c in &plan.rename {
        let sent =
            zotero::web_send("PATCH", &format!("/collections/{}", c.key), Some(&json!({"name": c.name})), Some(&c.version));
        match sent {
            Ok(_) => {
                made.insert(c.key.clone(), c.path.clone().into());
                d.renamed.push(format!("{} → {}", c.from, c.path));
            }
            Err(Fail::Refused(why)) => {
                d.failed = vec![(named(&c.from), why)]; // the key cannot write: nothing more is tried
                return d;
            }
            Err(e) => d.failed.push((named(&c.from), e.to_string())),
        }
    }
    let mut real: Vec<(&str, String)> = Vec::new();
    let of = |real: &[(&str, String)], r: &str| -> String {
        real.iter().find(|(n, _)| *n == r).map_or_else(|| r.to_string(), |(_, k)| k.clone())
    };
    for c in &plan.create {
        let below = format!("{} / ", c.refer);
        if !needed.contains(c.refer.as_str()) && !needed.iter().any(|n| n.starts_with(&below)) {
            continue;
        }
        let parent = of(&real, &c.parent);
        if parent.starts_with("new:") {
            continue; // its parent could not be made
        }
        match create_collection(&c.name, &parent) {
            Ok(key) => {
                made.insert(key.clone(), c.path.clone().into());
                real.push((&c.refer, key));
            }
            Err(Fail::Refused(why)) => {
                d.failed = vec![(named(&c.path), why)];
                return d;
            }
            Err(e) => d.failed.push((named(&c.path), e.to_string())),
        }
    }
    for j in jobs {
        let new: Vec<String> = j.new.iter().map(|r| of(&real, r)).collect();
        if new.iter().any(|r| r.starts_with("new:")) {
            d.failed.push((j.key.clone(), t("its collection could not be made", &[])));
            continue;
        }
        let path = format!("/items/{}", j.item);
        match zotero::web_send("PATCH", &path, Some(&json!({"collections": new})), Some(&j.version)) {
            Ok(_) => d.done.push(j.key.clone()),
            Err(Fail::Refused(why)) => {
                d.failed.push((j.key.clone(), why));
                return d;
            }
            Err(e) => d.failed.push((j.key.clone(), e.to_string())),
        }
    }
    if keys.is_none() && d.failed.is_empty() {
        for c in &plan.delete {
            match zotero::web_send("DELETE", &format!("/collections/{}", c.key), None, Some(&c.version)) {
                Ok(_) => {
                    made.shift_remove(&c.key);
                    d.deleted.push(c.path.clone());
                }
                Err(e) => d.failed.push((named(&c.path), e.to_string())),
            }
        }
    }
    d.created = real.iter().map(|(_, k)| made[k].clone()).collect();
    d
}

// ---------------------------------------------------------------- the command

/// The record of the collections Octavo made, tracked with the project.
fn record_path(cfg: &Config) -> PathBuf {
    let bib = PathBuf::from(cfg.values.get("bib_file").and_then(Value::as_str).unwrap_or(""));
    bib.with_file_name("zotero-collections.json")
}

pub fn run(cfg: &Config, given: &Given) -> Result<u8, String> {
    let keys: Vec<String> = given
        .value("--keys")
        .unwrap_or("")
        .split(',')
        .map(|k| py_strip(k).to_string())
        .filter(|k| !k.is_empty())
        .collect();
    let keys = if keys.is_empty() { None } else { Some(&keys[..]) };
    let as_json = given.has("--json");
    let (report, _, _) = cli_json::checkbib_top(cfg.source.as_deref(), None, i18n::language())?;
    let cited: BTreeSet<String> = report["cited"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| k.as_str().map(str::to_string))
        .collect();
    let lang = main_lang(cfg)?;
    let sections = tidy_sections(cfg, &lang)?;
    let path = record_path(cfg);
    let mut record = match pytext::read_json(&path) {
        Ok(Value::Object(m)) => m,
        Ok(_) | Err(pytext::JsonError::Python(_)) => Map::new(),
        Err(pytext::JsonError::Unsupported) => return Err("the record of collections".into()),
    };
    let made = record.get("made").and_then(Value::as_object).cloned().unwrap_or_default();
    let list = |k: &str| zotero::as_list(cfg.values.get(k));
    let made_plan = plan(Wanted {
        main: &list("zotero_collection"),
        linked: &list("zotero_linked"),
        cited: &cited,
        whole_library: given.has("--library"),
        sections: &sections,
        made,
        lang: &lang,
    });
    let plan = match made_plan {
        Ok(p) => p,
        Err(e) => {
            if as_json {
                println!("{}", py_json_dumps(&json!({"ok": false, "error": e.to_string()})));
            } else {
                eprintln!("{e}");
            }
            return Ok(1);
        }
    };
    let write = cfg.values.get("zotero_write").is_some_and(py_truthy);
    let mut refused = String::new();
    let mut done: Option<Done> = None;
    if given.has("--apply") {
        if !write {
            refused = t(
                "Octavo may not change Zotero in this project. To allow it, set 'zotero_write': True in octavo.toml",
                &[],
            );
        } else {
            let mut made = plan.made.clone(); // what was deleted in Zotero is forgotten
            let mut d = apply(&plan, keys, &mut made);
            record.insert("made".into(), Value::Object(made));
            for k in ["created", "deleted", "renamed"] {
                record.shift_remove(k);
            }
            let text = pytext::dumps_indent(&pytext::sorted(&Value::Object(record))) + "\n";
            let dir = path.parent().unwrap_or(&path);
            if let Err(e) = std::fs::create_dir_all(dir).and_then(|()| pytext::write_text(&path, &text)) {
                d.failed.push((cfg.rel(&path), pytext::os_error(&e, &path)));
            }
            done = Some(d);
        }
    }
    if as_json {
        let failed = done.as_ref().is_some_and(|d| !d.failed.is_empty());
        println!("{}", py_json_dumps(&report_json(&plan, done.as_ref(), &refused, write)));
        return Ok(u8::from(!refused.is_empty() || failed));
    }
    Ok(say(&plan, done.as_ref(), &refused, keys, given.has("--library")))
}

fn report_json(plan: &Plan, done: Option<&Done>, refused: &str, write: bool) -> Value {
    let jobs = |js: &[Job]| js.iter().map(Job::as_json).collect::<Vec<_>>();
    let near: BTreeMap<_, _> = plan.near.iter().cloned().collect();
    let mut out = json!({
        "ok": refused.is_empty(), "write": write, "main": plan.main, "linked": plan.linked,
        "add": jobs(&plan.add), "sort": jobs(&plan.sort), "uncited": jobs(&plan.uncited),
        "unpinned": plan.unpinned.iter().map(|(k, title)| json!({"key": k, "title": title})).collect::<Vec<_>>(),
        "not_found": plan.not_found, "near": near,
        "create": plan.create.iter().map(|c| &c.path).collect::<Vec<_>>(),
        "delete": plan.delete.iter().map(|c| &c.path).collect::<Vec<_>>(),
        "rename": plan.rename.iter().map(|c| json!({"from": c.from, "to": c.path})).collect::<Vec<_>>(),
    });
    if let Some(d) = done {
        out["done"] = json!(d.done);
        out["failed"] = d.failed.iter().map(|(k, why)| json!({"key": k, "why": why})).collect();
        out["created"] = json!(d.created);
        out["deleted"] = json!(d.deleted);
        out["renamed"] = json!(d.renamed);
    }
    if !refused.is_empty() {
        out["error"] = refused.into();
    }
    out
}

fn say(plan: &Plan, done: Option<&Done>, refused: &str, keys: Option<&[String]>, library: bool) -> u8 {
    let n = |v: usize| v.to_string();
    let cut = |s: &str, to: usize| s.chars().take(to).collect::<String>();
    let head = |en: &str, count: usize| println!("\n{}", t(en, &[("n", &n(count))]));
    let end = |j: &Job| {
        let to = if j.to.is_empty() { String::new() } else { format!("  → {}", j.to.join(", ")) };
        to + &if j.picked(keys) { String::new() } else { format!("  {}", t("(skipped)", &[])) }
    };
    println!("{}", t("main collection: {path}", &[("path", &plan.main)]));
    if !plan.linked.is_empty() {
        println!("{}", t("linked: {paths}", &[("paths", &plan.linked.join(", "))]));
    }
    if !plan.create.is_empty() {
        head("collections to make ({n}):", plan.create.len());
        for c in &plan.create {
            println!("  + {}", c.path);
        }
    }
    if !plan.rename.is_empty() {
        head("collections Octavo made whose section number changed — to rename ({n}):", plan.rename.len());
        for c in &plan.rename {
            println!("  ~ {} → {}", c.from, c.path);
        }
    }
    if !plan.add.is_empty() {
        head("cited but not in the main collection — to add ({n}):", plan.add.len());
        for j in &plan.add {
            let (from, place) = j.from.as_ref().map_or(("", ""), |(f, p)| (f.as_str(), *p));
            let mut line = format!("  + {:<28} {}  ← {from}", j.key, cut(&j.title, 40));
            if place == "library" {
                line += &format!("  {}", t("(found outside the linked collections)", &[]));
            }
            if let Some(mark) = &j.mark {
                line += &format!("  {}", t("(cited as {mark}, found by its DOI)", &[("mark", mark)]));
            }
            println!("{line}{}", end(j));
        }
    }
    if !plan.sort.is_empty() {
        head("cited — to sort into the sections they are cited in ({n}):", plan.sort.len());
        for j in &plan.sort {
            println!("  > {:<28} {}{}", j.key, cut(&j.title, 40), end(j));
        }
    }
    if !plan.uncited.is_empty() {
        head("cited nowhere — to move into the uncited collection, still in the main one ({n}):", plan.uncited.len());
        for j in &plan.uncited {
            println!("  - {:<28} {}{}", j.key, cut(&j.title, 40), end(j));
        }
    }
    if !plan.delete.is_empty() {
        head("collections Octavo made that are now empty — to delete ({n}):", plan.delete.len());
        for c in &plan.delete {
            println!("  x {}", c.path);
        }
    }
    if !plan.unpinned.is_empty() {
        head("not cited, but the citation key is not pinned, so left alone ({n}):", plan.unpinned.len());
        for (key, title) in &plan.unpinned {
            println!("  ? {key:<28} {}", cut(title, 50));
        }
    }
    if !plan.near.is_empty() {
        head("cited keys not found, with a key in Zotero that looks close — a typo in the manuscript? ({n}):", plan.near.len());
        for (k, m) in &plan.near {
            println!("  ? {k:<28} → {m}");
        }
    }
    if !plan.not_found.is_empty() {
        let en = if library {
            "cited but nowhere in the Zotero library ({n}): {keys}"
        } else {
            "cited but in neither the main nor the linked collections ({n}): {keys} (octavo bib tidy --library looks in the whole library)"
        };
        println!("\n{}", t(en, &[("n", &n(plan.not_found.len())), ("keys", &plan.not_found.join(", "))]));
    }
    let nothing = plan.add.is_empty() && plan.sort.is_empty() && plan.uncited.is_empty();
    if nothing && plan.delete.is_empty() && plan.rename.is_empty() {
        println!("\n{}", t("the main collection matches the manuscripts", &[]));
        return 0;
    }
    if !refused.is_empty() {
        eprintln!("\n{refused}");
        return 1;
    }
    let Some(done) = done else {
        println!(
            "\n{}",
            t(
                "nothing was changed. octavo bib tidy --apply changes Zotero as above (only which collection the entries are in, and the collections for sorting them; no entry is deleted)",
                &[]
            )
        );
        return 0;
    };
    for (key, why) in &done.failed {
        eprintln!("  {} {key}: {why}", t("[failed]", &[]));
    }
    println!(
        "\n{}",
        t("changed {n} {n|entry|entries} in Zotero. Then: octavo bib pull", &[("n", &n(done.done.len()))])
    );
    u8::from(!done.failed.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_sections(text: &str, keep: &HashSet<&str>, start: i64, appendix: bool) -> Vec<Section> {
        let envs = crossref::theorem_envs(None, "en").unwrap();
        let kinds = crossref::kinds_of(Some(&envs));
        let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
        printed_sections(text, &kinds, keep, start, &envs, appendix)
    }

    #[test]
    fn several_manuscripts_get_one_collection_each() {
        let keep = HashSet::from(["print", "doc", "typst", "pdf", "paper"]);
        let docs = vec![
            ("a".into(), test_sections("# One\n\n@x\n\n# Two\n\n# Three\n\n@y @x\n", &keep, 1, false)),
            ("a".into(), test_sections("# Extra\n\n@z\n", &keep, 1, true)),
            ("b".into(), test_sections("Before @w.\n\n# Intro\n\n@x\n", &keep, 1, false)),
        ];
        let set = |ks: &[&str]| ks.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        let p = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            section_paths(&docs, "en"),
            vec![
                (p(&["a", "01 One"]), set(&["x"])),
                (p(&["a", "03 Three"]), set(&["x", "y"])),
                (p(&["a", "A1 Extra"]), set(&["z"])),
                (p(&["b", "00 Opening"]), set(&["w"])),
                (p(&["b", "01 Intro"]), set(&["x"])),
            ]
        );
        assert_eq!(
            section_paths(&docs[..1], "ja"),
            vec![
                (p(&["01 One"]), set(&["x"])),
                (p(&["03 Three"]), set(&["x", "y"])),
            ]
        );
    }

    #[test]
    fn sections_are_numbered_as_in_the_handout() {
        let src = concat!(
            "Before @w.\n\n# Guidance\n\n@g\n\n# Hiring\n\n@h\n\n",
            "::: {.slides-only}\n# Reaction papers\n\n@r\n:::\n\n# Promotion\n\n@p\n\n",
            "# Notes {.appendix}\n\n@n\n"
        );
        let keep = HashSet::from(["print", "doc", "typst", "pdf", "handout"]);
        let got = test_sections(src, &keep, 0, false);
        let heads: Vec<(Option<&str>, Option<&str>)> =
            got.iter().map(|s| (s.number.as_deref(), s.title.as_deref())).collect();
        assert_eq!(
            heads,
            vec![
                (None, None),
                (Some("0"), Some("Guidance")),
                (Some("1"), Some("Hiring")),
                (Some("2"), Some("Promotion")),
                (Some("A1"), Some("Notes")),
            ]
        );
        let cited: Vec<&str> = got[2].keys.iter().map(String::as_str).collect();
        assert_eq!(cited, vec!["h", "r"]);
        let paths: Vec<Vec<String>> = section_paths(&[("a".into(), got)], "en")
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        assert_eq!(
            paths,
            vec![
                vec!["0 Opening"],
                vec!["00 Guidance"],
                vec!["01 Hiring"],
                vec!["02 Promotion"],
                vec!["A1 Notes"],
            ]
        );
    }

    #[test]
    fn zotero_sections_leave_out_the_other_language() {
        let dir = std::env::temp_dir().join(format!("octavo-tidy-tr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs/pp")).unwrap();
        std::fs::write(
            dir.join("octavo.toml"),
            "lang = \"ja\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("docs/pp/pp.md"),
            "---\ntitle: 論文\noutputs: [pdf]\n---\n\n# はじめに\n\n@smith2020\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("docs/pp/pp.en.md"),
            "---\ntitle: Paper\nlang: en\noutputs: [pdf]\n---\n\n# Intro\n\n@smith2020\n",
        )
        .unwrap();
        let cfg = crate::config::load(Some(&dir.join("octavo.toml"))).unwrap();
        let lang = main_lang(&cfg).unwrap();
        assert_eq!(lang, "ja");
        let paths: Vec<Vec<String>> = tidy_sections(&cfg, &lang)
            .unwrap()
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        assert!(!paths.is_empty());
        assert!(paths.iter().all(|p| p.len() == 1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
