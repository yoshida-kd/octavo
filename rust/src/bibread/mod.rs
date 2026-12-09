//! How pandoc reads a BibLaTeX `.bib` file into citation references (what
//! `pandoc.utils.references` gives), reproduced from recorded behaviour. Whatever is not
//! reproduced exactly is refused, and the caller goes to pandoc.

mod accents;
mod bibtex;
#[cfg(test)]
mod cases;
mod dates;
mod names;
mod text;

use serde_json::{Map, Value, json};

use text::Inl;

/// Why a file was left to pandoc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl Refused {
    pub fn new(why: &str) -> Refused {
        Refused(why.to_string())
    }
}

fn refuse<T>(why: &str) -> Result<T, Refused> {
    Err(Refused::new(why))
}

/// Fields pandoc ignores (checked on their own and in the real files).
const IGNORED: &[&str] = &[
    "rights",
    "file",
    "copyright",
    "language",
    "comment",
    "mrnumber",
    "zbl",
    "editora",
    "editoratype",
    "keyword",
    "isrn",
    "label",
    "journaltitleaddon",
    "eprintclass",
    "crossref_unused",
];

/// Fields read and turned into something.
const USED: &[&str] = &[
    "title",
    "subtitle",
    "titleaddon",
    "shorttitle",
    "maintitle",
    "mainsubtitle",
    "maintitleaddon",
    "booktitle",
    "booksubtitle",
    "booktitleaddon",
    "journaltitle",
    "journal",
    "journalsubtitle",
    "shortjournal",
    "series",
    "number",
    "issue",
    "volume",
    "volumes",
    "pages",
    "pagetotal",
    "publisher",
    "organization",
    "institution",
    "school",
    "howpublished",
    "location",
    "address",
    "venue",
    "eventtitle",
    "eventdate",
    "origdate",
    "type",
    "chapter",
    "edition",
    "version",
    "note",
    "addendum",
    "abstract",
    "keywords",
    "langid",
    "doi",
    "url",
    "urldate",
    "isbn",
    "issn",
    "pmid",
    "pmcid",
    "library",
    "eprint",
    "eprinttype",
    "author",
    "editor",
    "translator",
    "bookauthor",
    "date",
    "year",
    "month",
    "day",
];

struct TypeInfo {
    csl: &'static str,
    /// booktitle is the container title
    container: bool,
    /// where `number` goes
    number: &'static str,
    /// genre given by the entry type itself
    genre: Option<&'static str>,
}

fn type_info(ty: &str) -> Result<TypeInfo, Refused> {
    let (csl, container, number, genre) = match ty {
        "article" => ("article-journal", false, "issue", None),
        "book" => ("book", false, "collection-number", None),
        "collection" | "proceedings" => ("book", false, "collection-number", None),
        "incollection" | "inbook" => ("chapter", true, "collection-number", None),
        "inproceedings" => ("paper-conference", true, "collection-number", None),
        "report" | "techreport" => ("report", false, "number", None),
        "misc" => ("", false, "number", None),
        "online" => ("webpage", false, "number", None),
        "unpublished" => ("manuscript", false, "number", None),
        "manual" => ("book", false, "number", None),
        "booklet" => ("pamphlet", false, "number", None),
        "thesis" => ("thesis", false, "number", None),
        "phdthesis" => ("thesis", false, "number", Some("phdthesis")),
        "mastersthesis" => ("thesis", false, "number", Some("mathesis")),
        _ => return refuse("entry: type not handled"),
    };
    Ok(TypeInfo {
        csl,
        container,
        number,
        genre,
    })
}

fn english_tag(tag: &str) -> bool {
    let t = tag.to_ascii_lowercase();
    t == "en" || t.starts_with("en-") || t.starts_with("en_")
}

fn valid_lang_tag(tag: &str) -> bool {
    let mut it = tag.split(['-', '_']);
    let first = it.next().unwrap_or("");
    (2..=3).contains(&first.len())
        && first.chars().all(|c| c.is_ascii_alphabetic())
        && it.all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn language_of(langid: &str) -> Result<&'static str, Refused> {
    Ok(match langid.trim().to_ascii_lowercase().as_str() {
        "english" | "american" => "en-US",
        "british" => "en-GB",
        "japanese" => "ja-JP",
        "ngerman" | "german" => "de-DE",
        "french" => "fr-FR",
        _ => return refuse("entry: langid not known"),
    })
}

fn plain_field(raw: &str) -> Result<Value, Refused> {
    if raw.is_empty()
        || raw != raw.trim()
        || raw.contains(['\n', '\t', '{', '}', '\r'])
        || raw.contains("  ")
    {
        return refuse("entry: unusual plain field");
    }
    Ok(json!(raw))
}

struct Ctx {
    convert: bool,
}

fn inl_field(raw: &str, page: bool) -> Result<Vec<Inl>, Refused> {
    let (mut v, multi) = text::parse_ex(raw)?;
    if multi {
        return refuse("entry: paragraph break in a short field");
    }
    if page {
        fn dash(v: &mut [Inl]) {
            for x in v {
                match x {
                    Inl::Str(s) => *s = s.replace('–', "-"),
                    Inl::Span { kids, .. } => dash(kids),
                    _ => {}
                }
            }
        }
        dash(&mut v);
    }
    Ok(v)
}

fn marked(raw: &str) -> Result<Vec<Inl>, Refused> {
    let mut v = inl_field(raw, false)?;
    text::mark_nocase(&mut v, false)?;
    Ok(v)
}

fn titled(raw: &str, ctx: &Ctx) -> Result<Vec<Inl>, Refused> {
    let (mut v, multi) = text::parse_ex(raw)?;
    if multi {
        return refuse("entry: paragraph break in a title");
    }
    if ctx.convert {
        text::sentence_case(&mut v)?;
        text::mark_nocase(&mut v, true)?;
    }
    Ok(v)
}

/// Join the parts of a title: main, subtitle, addon.
fn join_part(main: &mut Vec<Inl>, sep: char, more: Vec<Inl>) {
    let ends_stop = match main.last() {
        Some(Inl::Str(s)) => s.chars().last().is_some_and(|c| ".!?:;,".contains(c)),
        _ => false,
    };
    if !ends_stop {
        match main.last_mut() {
            Some(Inl::Str(s)) => s.push(sep),
            _ => main.push(Inl::Str(sep.to_string())),
        }
    }
    main.push(Inl::Space);
    main.extend(more);
}

/// A title with its subtitle and addon; `part` converts each. Returns the whole and whether
/// there was more than the main part.
fn composed(
    main: &str,
    sub: Option<&str>,
    addon: Option<&str>,
    part: &dyn Fn(&str) -> Result<Vec<Inl>, Refused>,
) -> Result<(Vec<Inl>, Vec<Inl>, bool), Refused> {
    let m = part(main)?;
    let mut whole = m.clone();
    let mut more = false;
    if let Some(s) = sub {
        join_part(&mut whole, ':', part(s)?);
        more = true;
    }
    if let Some(a) = addon {
        join_part(&mut whole, '.', part(a)?);
        more = true;
    }
    Ok((whole, m, more))
}

/// A list field (`a and b`): items parsed one by one, joined by "; ".
fn list_field(raw: &str, split: bool) -> Result<Vec<Inl>, Refused> {
    inl_field(raw, false)?;
    let mut items: Vec<String> = vec![raw.to_string()];
    if split {
        let parts = names::and_split(raw);
        if parts.len() > 1 {
            items = parts;
        }
    }
    let mut out: Vec<Inl> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        if i > 0 {
            out.push(Inl::Str(";".into()));
            out.push(Inl::Space);
        }
        out.extend(inl_field(it, false)?);
    }
    Ok(out)
}

fn entry(
    e: &bibtex::RawEntry,
    doc_english: bool,
    doc_japanese: bool,
    skip_fields: &[&str],
) -> Result<Value, Refused> {
    let ti = type_info(e.ty.as_str())?;
    for (k, _) in &e.fields {
        if !USED.contains(&k.as_str())
            && !IGNORED.contains(&k.as_str())
            && !skip_fields.contains(&k.as_str())
        {
            return Err(Refused(format!("entry: field not handled: {k}")));
        }
    }
    let get = |name: &str| {
        if skip_fields.contains(&name) {
            return None;
        }
        e.fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    let mut m = Map::new();
    m.insert("id".into(), json!(e.key));
    m.insert("type".into(), json!(ti.csl));

    let language = match get("langid") {
        Some(l) => Some(language_of(l)?),
        None => None,
    };
    if let Some(l) = language {
        m.insert("language".into(), json!(l));
    }
    let convert = doc_english && language.is_none_or(english_tag);
    let ctx = Ctx { convert };

    let put = |m: &mut Map<String, Value>, key: &str, v: &[Inl]| {
        m.insert(key.into(), text::to_json(v));
    };
    let title_part = |raw: &str| titled(raw, &ctx);

    // titles
    let has_main = ti.container && get("booktitle").is_some() && get("maintitle").is_some();
    if (get("mainsubtitle").is_some() || get("maintitleaddon").is_some()) && !has_main {
        return refuse("entry: main subtitle without main title");
    }
    if (get("booksubtitle").is_some() || get("booktitleaddon").is_some())
        && !(ti.container && get("booktitle").is_some())
    {
        return refuse("entry: book subtitle without book title");
    }
    if get("journalsubtitle").is_some()
        && (get("journaltitle").or(get("journal")).is_none()
            || (ti.container && get("booktitle").is_some()))
    {
        return refuse("entry: journal subtitle without journal title");
    }
    if get("maintitle").is_some() && !(ti.container && get("booktitle").is_some()) {
        return refuse("entry: maintitle");
    }
    if get("title").is_none()
        && (get("subtitle").is_some() || get("titleaddon").is_some() || get("shorttitle").is_some())
    {
        return refuse("entry: subtitle without title");
    }
    if let Some(t) = get("title") {
        let (whole, main, more) = composed(t, get("subtitle"), get("titleaddon"), &title_part)?;
        if get("shorttitle").is_none() {
            if let Some(s) = text::before_colon(&main)? {
                put(&mut m, "title-short", &s);
            } else if more {
                if let Some(Inl::Str(l)) = main.last()
                    && l.ends_with(['.', '!', '?', ':', ';', ','])
                {
                    return refuse("entry: title ends in punctuation before a subtitle");
                }
                put(&mut m, "title-short", &main);
            }
        }
        put(&mut m, "title", &whole);
    }
    if let Some(t) = get("shorttitle") {
        put(&mut m, "title-short", &titled(t, &ctx)?);
    }
    for (field, key) in [
        ("author", "author"),
        ("editor", "editor"),
        ("translator", "translator"),
        ("bookauthor", "container-author"),
    ] {
        if let Some(a) = get(field) {
            m.insert(key.into(), Value::Array(names::parse(a)?));
        }
    }
    // container title
    let journal = get("journaltitle").or(get("journal"));
    if let Some(t) = journal {
        if ti.container && (get("booktitle").is_some() || get("maintitle").is_some()) {
            if get("maintitle").is_some() {
                return refuse("entry: maintitle with journaltitle");
            }
        } else {
            let (whole, _, _) = composed(t, get("journalsubtitle"), None, &marked)?;
            put(&mut m, "container-title", &whole);
        }
    } else if get("journalsubtitle").is_some() {
        // alone it does nothing
    }
    if ti.container
        && let Some(b) = get("booktitle")
    {
        let book = |raw: &str| titled(raw, &ctx);
        let (bw, _, _) = composed(b, get("booksubtitle"), get("booktitleaddon"), &book)?;
        if let Some(mt) = get("maintitle") {
            let book_extra = get("booksubtitle").is_some() || get("booktitleaddon").is_some();
            let main_extra = get("mainsubtitle").is_some() || get("maintitleaddon").is_some();
            if book_extra && main_extra {
                return refuse("entry: main and book subtitles together");
            }
            let (mut mw, _, _) = composed(mt, get("mainsubtitle"), get("maintitleaddon"), &book)?;
            if book_extra {
                let (w, _, _) = composed(mt, get("booksubtitle"), get("booktitleaddon"), &book)?;
                mw = w;
            }
            put(&mut m, "container-title", &mw);
            put(&mut m, "volume-title", &bw);
        } else {
            put(&mut m, "container-title", &bw);
        }
    }
    if let Some(t) = get("shortjournal") {
        put(&mut m, "container-title-short", &marked(t)?);
    }
    if let Some(t) = get("series") {
        if t.trim().chars().all(|c| c.is_ascii_digit()) {
            return refuse("entry: numeric series");
        }
        put(&mut m, "collection-title", &titled(t, &ctx)?);
    }
    match (get("number"), get("issue")) {
        (Some(n), Some(i)) => {
            if ti.number != "issue" {
                return refuse("entry: issue outside articles");
            }
            put(&mut m, "issue", &inl_field(&format!("{n}, {i}"), false)?);
        }
        (Some(n), None) => put(&mut m, ti.number, &inl_field(n, false)?),
        _ => {}
    }
    if get("part").is_some() {
        return refuse("entry: part");
    }
    for (field, key) in [
        ("volume", "volume"),
        ("volumes", "number-of-volumes"),
        ("chapter", "chapter-number"),
        ("pagetotal", "number-of-pages"),
        ("edition", "edition"),
        ("version", "version"),
    ] {
        if let Some(t) = get(field) {
            put(&mut m, key, &inl_field(t, false)?);
        }
    }
    if let Some(t) = get("pages") {
        put(&mut m, "page", &inl_field(t, true)?);
    }
    // publisher and the like: one list, in this order
    let mut publisher: Vec<Inl> = Vec::new();
    for (field, split) in [
        ("school", true),
        ("institution", true),
        ("organization", true),
        ("howpublished", false),
        ("publisher", true),
    ] {
        if let Some(t) = get(field) {
            let l = list_field(t, split)?;
            if !publisher.is_empty() {
                match publisher.last_mut() {
                    Some(Inl::Str(s)) => {
                        if !s.ends_with(['.', '!', '?', ':', ';', ',']) {
                            s.push(';');
                        }
                    }
                    _ => return refuse("entry: publisher parts"),
                }
                publisher.push(Inl::Space);
            }
            publisher.extend(l);
        }
    }
    if !publisher.is_empty() {
        put(&mut m, "publisher", &publisher);
    }
    if let Some(t) = get("address").or(get("location")) {
        put(&mut m, "publisher-place", &list_field(t, true)?);
    }
    if get("unpublished_speech").is_some()
        || (e.ty == "unpublished"
            && (get("venue").is_some()
                || get("eventtitle").is_some()
                || get("eventdate").is_some()))
    {
        return refuse("entry: unpublished with an event");
    }
    if let Some(t) = get("venue") {
        put(&mut m, "event-place", &list_field(t, false)?);
    }
    if let Some(t) = get("eventtitle") {
        put(&mut m, "event", &titled(t, &ctx)?);
    }
    // notes
    if let Some(n) = get("note") {
        let mut v = text::parse(n)?;
        if let Some(a) = get("addendum") {
            join_part(&mut v, '.', text::parse(a)?);
        }
        put(&mut m, "note", &v);
    } else if let Some(a) = get("addendum") {
        put(&mut m, "note", &text::parse(a)?);
    }
    if let Some(t) = get("abstract") {
        put(&mut m, "abstract", &text::parse(t)?);
    }
    if let Some(t) = get("keywords") {
        put(&mut m, "keyword", &inl_field(t, false)?);
    }
    // genre
    if let Some(t) = get("type") {
        let low = t.trim().to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "mathesis"
                | "phdthesis"
                | "candthesis"
                | "techreport"
                | "resreport"
                | "software"
                | "datacd"
                | "audiocd"
                | "patent"
                | "patreq"
                | "patreqde"
                | "patreqeu"
                | "patreqfr"
                | "patreqjp"
                | "patreqnl"
                | "patreqsu"
                | "patreqgb"
                | "patrequs"
                | "patdeu"
                | "pateu"
                | "patfr"
                | "patjp"
                | "patnl"
                | "patsu"
                | "patgb"
                | "patus"
                | "bathesis"
                | "suppnote"
                | "commentary"
                | "review"
                | "oreview"
                | "pressrelease"
                | "inreview"
                | "letter"
                | "titletranslation"
        ) {
            return refuse("entry: type keyword");
        }
        m.insert("genre".into(), plain_field(t)?);
    } else if let Some(g) = ti.genre {
        let g = match (doc_english, doc_japanese) {
            (true, _) if g == "phdthesis" => "PhD thesis",
            (true, _) => "Master’s thesis",
            (_, true) => g,
            _ => return refuse("entry: thesis genre in this language"),
        };
        m.insert("genre".into(), json!(g));
    }
    for f in ["isbn", "issn", "doi", "url", "pmid", "pmcid"] {
        if let Some(t) = get(f) {
            m.insert(f.into(), plain_field(t)?);
        }
    }
    if let Some(t) = get("library") {
        m.insert("call-number".into(), plain_field(t)?);
    }
    // eprint
    if let (Some(ep), Some(kind)) = (get("eprint"), get("eprinttype")) {
        let base = match kind.trim().to_ascii_lowercase().as_str() {
            "arxiv" => "https://arxiv.org/abs/",
            "pubmed" => "https://www.ncbi.nlm.nih.gov/pubmed/",
            "jstor" => "https://www.jstor.org/stable/",
            _ => return refuse("entry: eprinttype"),
        };
        let ep = plain_field(ep)?;
        if get("url").is_none() {
            m.insert(
                "url".into(),
                json!(format!("{base}{}", ep.as_str().unwrap())),
            );
        }
    }
    if get("eprint").is_none() && get("eprinttype").is_some() {
        // alone it does nothing
    }
    // dates
    if let Some(d) = get("date") {
        m.insert("issued".into(), dates::iso(d)?);
    } else if let Some(y) = get("year") {
        m.insert("issued".into(), dates::ymd(y, get("month"), get("day"))?);
    } else if get("month").is_some() || get("day").is_some() {
        return refuse("date: month without year");
    }
    if let Some(d) = get("urldate") {
        m.insert("accessed".into(), dates::iso(d)?);
    }
    if let Some(d) = get("origdate") {
        m.insert("original-date".into(), dates::iso(d)?);
    }
    if let Some(d) = get("eventdate") {
        m.insert("event-date".into(), dates::iso(d)?);
    }
    Ok(Value::Object(m))
}

/// The references pandoc builds from `bib`, for a document whose language is `lang`
/// (`None`: not set).
pub fn read(bib: &str, lang: Option<&str>) -> Result<Vec<Value>, Refused> {
    read_selected(bib, lang, None, &[])
}

/// Like `read`, but when `only` is `Some(keys)`, only converts entries whose keys are in `keys`,
/// and ignores fields listed in `skip_fields` (the caller knows the CSL style never reads them).
pub fn read_selected(
    bib: &str,
    lang: Option<&str>,
    only: Option<&std::collections::HashSet<String>>,
    skip_fields: &[&str],
) -> Result<Vec<Value>, Refused> {
    let doc_english = match lang {
        None => true,
        Some(l) if valid_lang_tag(l) => english_tag(l),
        Some(_) => return refuse("lang: unusual language tag"),
    };
    let doc_japanese = lang.is_some_and(|l| {
        let t = l.to_ascii_lowercase();
        t == "ja" || t.starts_with("ja-") || t.starts_with("ja_")
    });
    let entries = bibtex::parse(bib)?;
    entries
        .iter()
        .filter(|e| only.is_none_or(|keys| keys.contains(&e.key)))
        .map(|e| entry(e, doc_english, doc_japanese, skip_fields))
        .collect()
}
