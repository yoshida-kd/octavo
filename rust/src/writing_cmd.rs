//! `octavo writing`: the rules and phrases a manuscript uses, the packs checked, the lines their Flags
//! match, how often each rule was found, and the author's own revisions as material for new rules
//! (`octavo/cli.py::cmd_writing`, `octavo/harvest.py`).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::build::templates;
use crate::cli_json::{read_text_universal, tr};
use crate::cmdkit::{Args, Said, Takes, document, from_here, git, pad, path_text, refuse, say, text_of};
use crate::build::tag_for;
use crate::config::{self, Config, Document};
use crate::paragraphs;
use crate::prepare::preprocess::{is_py_ws, py_strip};
use crate::pydiff::{self, Tag};
use crate::revise;
use crate::writing::{self, PackFile, Res, Selection, Wanted};

const OPTIONS: [(&str, Takes); 16] = [
    ("--for", Takes::One),
    ("--file", Takes::One),
    ("--line", Takes::One),
    ("--section", Takes::One),
    ("--all", Takes::Nothing),
    ("--section-only", Takes::Nothing),
    ("--flags", Takes::Nothing),
    ("--kind", Takes::OneMore),
    ("--print", Takes::Nothing),
    ("--check", Takes::Nothing),
    ("--pack-dir", Takes::OneMore),
    ("--stats", Takes::Nothing),
    ("--harvest", Takes::One),
    ("--docx", Takes::One),
    ("--json", Takes::Nothing),
    ("--config", Takes::One),
];

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let args = Args::parse(&args[1..], &OPTIONS).ok_or("arguments this octavo does not read")?;
    if !args.rest.is_empty() || (args.has("--section") && args.one("--section").is_none()) {
        return Err("arguments this octavo does not read".to_string());
    }
    let line = args.number("--line")?.filter(|n| *n > 0);
    let lang = crate::i18n::language();
    let as_json = args.has("--json");
    if let Some(dirs) = args.many("--pack-dir") {
        if args.has("--check") {
            return check(None, Some(dirs), as_json, lang);
        }
        return Ok(refuse(tr("--pack-dir goes with --check", lang), 2));
    }
    let cfg = args.config()?;
    if args.has("--check") {
        return check(Some(&cfg), None, as_json, lang);
    }
    let for_doc = args.one("--for");
    if args.has("--stats") {
        return stats(&cfg, for_doc, as_json, lang);
    }
    if let Some(at) = args.one("--harvest") {
        return harvest(&cfg, at, for_doc, args.one("--docx"), as_json, lang);
    }
    let file = args.one("--file").map(from_here).transpose()?;
    let mut doc: Option<Document> = None;
    if let Some(f) = &file {
        doc = writing::doc_for_file(&cfg, f)?.cloned();
        if doc.is_none() {
            let name = args.one("--file").unwrap_or("");
            return Ok(refuse(say("{file} is not a manuscript of this project", lang, [("file", name.into())]), 2));
        }
    }
    if let Some(name) = for_doc {
        match document(&cfg, name, lang) {
            Ok(d) => doc = Some(d),
            Err(message) => return Ok(refuse(message, 1)),
        }
    }
    let Some(doc) = doc else {
        let needs = ["--section", "--print", "--all", "--kind", "--section-only", "--flags"];
        if line.is_some() || needs.iter().any(|o| args.has(o)) {
            return Ok(refuse(tr("say which manuscript: --for DOC or --file FILE", lang), 2));
        }
        return list_packs(&cfg, as_json, lang);
    };
    if args.has("--flags") {
        return flags(&cfg, &doc, file.as_deref().filter(|_| for_doc.is_none()), as_json, lang);
    }
    if args.has("--section-only") && !args.has("--section") && line.is_none() {
        let en = "--section-only needs the section: --section NAME, or --file FILE --line N";
        return Ok(refuse(tr(en, lang), 2));
    }
    for_manuscript(&cfg, &doc, file, line, &args, lang)
}

fn where_shown(cfg: &Config, f: &PackFile) -> String {
    if f.place == "project" { cfg.rel(&f.path) } else { path_text(&f.path) }
}

fn list_packs(cfg: &Config, as_json: bool, lang: &str) -> Result<ExitCode, String> {
    let pins = writing::split_pins(cfg.values.get("writing")).1;
    let got = writing::collect(&cfg.root, pins, lang)?;
    let mut said = Said::default();
    if as_json {
        said.json(&got.json());
        return Ok(said.done(0));
    }
    for w in &got.warnings {
        said.warn(format!("{} {w}", tag_for("warning", lang)));
    }
    if got.files.is_empty() {
        let dir = templates::user_templates_dir().ok_or("no home folder")?.with_file_name("writing");
        said.line(say(
            "no writing rules or phrase bank yet. Put Markdown files in notes/writing/rules/ and notes/writing/phrases/ (or in {dir} for every project)",
            lang,
            [("dir", path_text(&dir).into())],
        ));
        return Ok(said.done(0));
    }
    let versions = |p: &Value| -> Vec<String> {
        let all = p["versions"].as_array().into_iter().flatten();
        all.filter_map(|v| v.as_str().map(str::to_string)).collect()
    };
    if got.packs.iter().any(|p| p["pin"].is_string() || !versions(p).is_empty()) {
        said.line(tr("Packs:", lang));
        for p in &got.packs {
            let mut s = format!("  {}", p["name"].as_str().unwrap_or(""));
            if let Some(pin) = p["pin"].as_str() {
                s.push_str(&format!("@{pin}"));
            }
            if let Some(commit) = p["commit"].as_str() {
                s.push_str(&format!("  ({})", commit.chars().take(10).collect::<String>()));
            }
            let all = versions(p);
            if !all.is_empty() {
                s.push_str("  ");
                s.push_str(&say("versions: {names}", lang, [("names", all.join(", ").into())]));
            }
            said.line(s);
        }
    }
    for (kind, head) in [
        ("rules", "Writing rules (follow them):"),
        ("phrases", "Phrase bank (frames to draw on where they fit):"),
    ] {
        let mut first = true;
        for f in got.files.iter().filter(|f| f.kind == kind) {
            if std::mem::take(&mut first) {
                said.line(tr(head, lang));
            }
            let section = if f.section == ["all"] { String::new() } else { f.section.join("/") };
            let info: Vec<String> = [f.pack.clone(), f.lang.clone(), f.applies.join("/"), section]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect();
            said.line(format!(
                "  {}  {} ({}) — {}",
                where_shown(cfg, f),
                f.title,
                info.join(", "),
                say("{n} {n|entry|entries}", lang, [("n", f.items.len().into())])
            ));
        }
    }
    Ok(said.done(0))
}

fn for_manuscript(
    cfg: &Config,
    doc: &Document,
    file: Option<PathBuf>,
    line: Option<usize>,
    args: &Args,
    lang: &str,
) -> Result<ExitCode, String> {
    static BETWEEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[,;\s]+").unwrap());
    let all = args.has("--all");
    let mut section = args.one("--section").map(str::to_string);
    let mut heading = None;
    let mut kinds: Option<Vec<String>> = args.many("--kind").map(|given| {
        given.iter().flat_map(|x| BETWEEN.split(x)).filter(|k| !k.is_empty()).map(str::to_string).collect()
    });
    kinds = kinds.filter(|k| !k.is_empty());
    let mut para = None;
    let mut text = String::new();
    let mut lookup_in = Vec::new();
    if let Some(line) = line {
        let own = file.unwrap_or_else(|| doc.src.clone());
        text = read_text_universal(&own)?;
        let real = |p: &Path| config::py_resolve(p).map_err(|_| "a path that cannot be resolved");
        let appendix = match &doc.appendix {
            Some(a) => real(a)? == real(&own)?,
            None => false,
        };
        if section.is_none() {
            let known = writing::packs(Some(&cfg.root), None, &Vec::new(), lang)?.sections();
            (section, heading) = writing::section_at(&text, line, &known, appendix);
        }
        para = paragraphs::at_line(&paragraphs::parse(&text), line).cloned();
        // the mark's kind picks the phrases, unless --kind did
        if let Some(p) = &para
            && let Some(kind) = p.kind.clone().filter(|k| !k.is_empty())
            && kinds.is_none()
        {
            kinds = Some(std::iter::once(kind).chain(p.also.iter().cloned()).collect());
        }
        lookup_in.push((text.clone(), appendix));
    } else {
        for (_, src, appendix) in cfg.sources().into_iter().filter(|(n, _, _)| *n == doc.name) {
            lookup_in.push((read_text_universal(&src)?, appendix));
        }
    }
    let wanted = Wanted {
        section: section.clone(),
        every: all,
        kinds,
        section_only: args.has("--section-only"),
        lookup_in,
    };
    let mut sel = match writing::select(cfg, doc, &wanted, lang)? {
        Ok(sel) => sel,
        Err(message) => return Ok(refuse(message, 2)),
    };
    // the line's heading names no section: a section's files are left out, which must not go unsaid
    if let Some(line) = line
        && section.is_none()
        && !all
        && sel.files.iter().any(|f| f.skipped == Some("section"))
        && let Some(above) = writing::heading_at(&text, line).filter(|h| !h.is_empty())
    {
        let message = say(
            "the heading \"{heading}\" names no section, so the rules and phrases of a section are not included. Say the section with --section NAME, or label the heading with #sec-NAME (sections: {names})",
            lang,
            [("heading", above.into()), ("names", sel.sections.join(", ").into())],
        );
        sel.warnings.push(message.clone());
        sel.no_section = Some(message);
    }
    if let Some(p) = &para {
        sel.paragraph = Some(json!({
            "line": p.at(), "kind": p.kind, "claim": p.claim, "body_line": p.body_line,
            "first_sentence": paragraphs::first_sentence(&p.body),
        }));
    }
    let text = args.has("--print").then(|| sel.render(heading.as_deref(), lang));
    let mut said = Said::default();
    if args.has("--json") {
        let mut v = sel.json();
        v["heading"] = json!(heading);
        v["no_section"] = json!(sel.no_section);
        if let Some(text) = text {
            v["text"] = json!(text);
        }
        said.json(&v);
        return Ok(said.done(0));
    }
    for w in &sel.warnings {
        said.warn(format!("{} {w}", tag_for("warning", lang)));
    }
    match text {
        Some(text) => said.out = text,
        None => list_chosen(&mut said, cfg, &sel, section.as_deref(), heading.as_deref(), all, lang),
    }
    Ok(said.done(0))
}

fn list_chosen(
    said: &mut Said,
    cfg: &Config,
    sel: &Selection,
    section: Option<&str>,
    heading: Option<&str>,
    all: bool,
    lang: &str,
) {
    let none = |v: Vec<String>, by: &str| if v.is_empty() { tr("(none)", lang).to_string() } else { v.join(by) };
    let mut head = say(
        "{doc}: packs {order}",
        lang,
        [("doc", sel.doc.clone().into()), ("order", none(sel.labels(), " → ").into())],
    );
    if let Some(s) = section {
        head.push_str(&format!("  section: {s}"));
        if let Some(h) = heading.filter(|h| !h.is_empty()) {
            head.push_str(&format!(" (\"{h}\")"));
        }
    }
    said.line(head);
    if let Some(kinds) = &sel.paragraph_kinds {
        let slots = [("kinds", none(kinds.clone(), ", ").into())];
        said.line(format!("  {}", say("paragraph kinds: {kinds}", lang, slots)));
    }
    for f in sel.files.iter().filter(|f| f.used || all) {
        let off = f.items.iter().filter(|i| i.off).count();
        let picked = f.items.iter().filter(|i| i.picked == Some(true)).count();
        let mut s = format!(
            "{}{}  {} — {}",
            if f.used { "  " } else { "- " },
            where_shown(cfg, f),
            f.title,
            say("{n} {n|entry|entries}", lang, [("n", f.items.len().into())])
        );
        if picked > 0 {
            s.push(' ');
            s.push_str(&say("({n} picked)", lang, [("n", picked.into())]));
        } else if off > 0 {
            s.push(' ');
            s.push_str(&say("({n} turned off)", lang, [("n", off.into())]));
        }
        said.line(s);
    }
}

/// `--check`: exit code 1 when something is wrong with the packs.
fn check(cfg: Option<&Config>, dirs: Option<&[String]>, as_json: bool, lang: &str) -> Result<ExitCode, String> {
    let got = writing::packs(cfg.map(|c| c.root.as_path()), dirs, &Vec::new(), lang)?;
    let found = writing::check_packs(&got, lang)?;
    let code = u8::from(found.iter().any(|f| !f.note));
    let mut said = Said::default();
    if as_json {
        let rows: Vec<Value> = found.iter().map(|f| f.json()).collect();
        said.json(&json!({"packs": got.order(), "findings": rows}));
        return Ok(said.done(code));
    }
    if got.is_empty() {
        said.line(tr("no writing packs found", lang));
        return Ok(said.done(0));
    }
    let slots = [("n", got.len().into()), ("names", got.order().join(", ").into())];
    said.line(say("{n} {n|pack|packs}: {names}", lang, slots));
    for f in &found {
        let file = cfg.map_or_else(|| path_text(&f.file), |c| c.rel(&f.file));
        let mark = tag_for(if f.note { "note" } else { "warning" }, lang);
        said.line(format!("  {mark} {file}:{}  {}: {}", f.line, f.id, f.problem));
    }
    if found.is_empty() {
        said.line(format!("  {}", tr("nothing to fix", lang)));
    }
    Ok(said.done(code))
}

fn stats(cfg: &Config, doc: Option<&str>, as_json: bool, lang: &str) -> Result<ExitCode, String> {
    let got = match revise::stats(cfg, doc, lang)? {
        Ok(got) => got,
        Err(message) => return Ok(refuse(message, 1)),
    };
    let mut said = Said::default();
    if as_json {
        let rules: Vec<Value> = got
            .rules
            .iter()
            .map(|r| {
                let [found, fixed, fine] = r.counts;
                json!({"rule": r.rule, "found": found, "fixed": fixed, "fine": fine, "docs": r.docs})
            })
            .collect();
        let never: Vec<Value> = got.never.iter().map(|(r, t)| json!({"rule": r, "title": t})).collect();
        said.json(&json!({"rules": rules, "never": never}));
        return Ok(said.done(0));
    }
    if got.rules.is_empty() && got.never.is_empty() {
        said.line(tr("nothing recorded yet: octavo revise DOC records each pass", lang));
        return Ok(said.done(0));
    }
    let row = |name: &str, n: [String; 3]| format!("{} {:>6} {:>6} {:>6}", pad(name, 44), n[0], n[1], n[2]);
    said.line(row(tr("rule", lang), ["found", "fixed", "fine"].map(|h| tr(h, lang).to_string())));
    let mut rules: Vec<_> = got.rules.iter().collect();
    rules.sort_by_key(|r| (-r.counts.iter().sum::<i64>(), &r.rule));
    for r in rules {
        said.line(row(&r.rule, r.counts.map(|n| n.to_string())));
    }
    if !got.never.is_empty() {
        said.line(format!(
            "\n{}",
            tr("rules with a Flag or Count that have never matched in a recorded pass:", lang)
        ));
        for (rule, title) in &got.never {
            said.line(format!("  {rule}  {title}"));
        }
    }
    Ok(said.done(0))
}

/// `--flags`: the places to reread, rule by rule. A Flag marks where a word stands, not that it is wrong.
fn flags(cfg: &Config, doc: &Document, only: Option<&Path>, as_json: bool, lang: &str) -> Result<ExitCode, String> {
    let got = writing::flag_report(cfg, doc, only, lang)?;
    let mut said = Said::default();
    if as_json {
        let rules: Vec<Value> = got
            .rules
            .iter()
            .map(|r| {
                let hits: Vec<Value> = r
                    .hits
                    .iter()
                    .map(|(file, h)| json!({"file": file, "line": h.line, "match": h.found, "text": h.text}))
                    .collect();
                json!({"id": r.id, "title": r.title, "file": r.file, "patterns": r.patterns, "hits": hits})
            })
            .collect();
        said.json(&json!({"doc": doc.name, "rules": rules, "count": got.count, "warnings": got.warnings}));
        return Ok(said.done(0));
    }
    for w in &got.warnings {
        said.warn(format!("{} {w}", tag_for("warning", lang)));
    }
    let name = || Value::from(doc.name.clone());
    if got.rules.is_empty() {
        said.line(say("{doc}: no line matches a Flag of the writing rules", lang, [("doc", name())]));
        return Ok(said.done(0));
    }
    said.line(say(
        "{doc}: {n} {n|place|places} to reread (a Flag marks where a word appears, not that it is wrong)",
        lang,
        [("doc", name()), ("n", got.count.into())],
    ));
    let mut files = got.rules.iter().flat_map(|r| &r.hits).map(|(file, _)| file);
    let first = files.next();
    let several = files.any(|f| Some(f) != first);
    for r in &got.rules {
        said.line(format!("\n{}  ({}) — {}", r.title, r.id, r.hits.len()));
        for (file, h) in &r.hits {
            let at = if several { format!("{file}:{}", h.line) } else { format!("{:>5}", h.line) };
            said.line(format!("  {at}  {}", h.text));
        }
    }
    Ok(said.done(0))
}

// ---------------------------------------------------------------- --harvest

/// A sentence as it was in the version named, and as it is.
struct Revised {
    doc: String,
    file: String,
    line: usize,
    before: String,
    after: String,
}

/// The inner `Err` is what git said.
fn revised_since(cfg: &Config, at: &str, doc: Option<&str>, lang: &str) -> Res<Result<Vec<Revised>, String>> {
    static SKIP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*(?:#|<!--|:::|```|~~~|\||!\[|\$\$|$)").unwrap());
    let same = |a: &str, b: &str| {
        a.split(is_py_ws).filter(|w| !w.is_empty()).eq(b.split(is_py_ws).filter(|w| !w.is_empty()))
    };
    let mut out = Vec::new();
    for (name, src, _) in cfg.sources() {
        if doc.is_some_and(|d| d != name) {
            continue;
        }
        let rel = cfg.rel(&src);
        if crate::analysis::which("git").is_none() {
            return Ok(Err(tr("git is not installed", lang).to_string()));
        }
        let r = git(&cfg.root, &["show", &format!("{at}:{rel}")])?;
        if !r.status.success() {
            let why = text_of(&r.stderr);
            if why.contains("exists on disk, but not in") || why.contains("does not exist in") {
                continue;
            }
            let why = py_strip(&why);
            return Ok(Err(if why.is_empty() {
                say("git show {ref}:{file} failed", lang, [("ref", at.into()), ("file", rel.into())])
            } else {
                why.to_string()
            }));
        }
        let (old, new) = (text_of(&r.stdout), read_text_universal(&src)?);
        let (a, b): (Vec<&str>, Vec<&str>) = (old.split('\n').collect(), new.split('\n').collect());
        for op in pydiff::opcodes(&a, &b, false).into_iter().filter(|op| op.tag == Tag::Replace) {
            let olds: Vec<&str> = a[op.i1..op.i2].iter().copied().filter(|x| !SKIP.is_match(x)).collect();
            let news: Vec<(usize, &str)> =
                (op.j1 + 1..).zip(b[op.j1..op.j2].iter().copied()).filter(|(_, x)| !SKIP.is_match(x)).collect();
            if olds.is_empty() || news.is_empty() {
                continue;
            }
            let rows: Vec<(usize, String, String)> = if olds.len() == news.len() {
                olds.iter().zip(&news).map(|(o, (n, x))| (*n, o.to_string(), x.to_string())).collect()
            } else {
                let olds: Vec<&str> = olds.into_iter().map(py_strip).collect();
                let all: Vec<&str> = news.iter().map(|(_, x)| py_strip(x)).collect();
                vec![(news[0].0, olds.join(" "), all.join(" "))]
            };
            for (line, before, after) in rows {
                if !same(&before, &after) {
                    out.push(Revised {
                        doc: name.clone(),
                        file: rel.clone(),
                        line,
                        before: py_strip(&before).to_string(),
                        after: py_strip(&after).to_string(),
                    });
                }
            }
        }
    }
    Ok(Ok(out))
}

fn harvest(
    cfg: &Config,
    at: &str,
    doc: Option<&str>,
    docx: Option<&str>,
    as_json: bool,
    lang: &str,
) -> Result<ExitCode, String> {
    let got = match revised_since(cfg, at, doc, lang)? {
        Ok(got) => got,
        Err(message) => return Ok(refuse(message, 2)),
    };
    let docx = docx.map(crate::cmdkit::py_path);
    let changes = match docx.as_deref().map(|p| crate::review::for_harvest(p, lang)).transpose()?.transpose() {
        Ok(changes) => changes,
        Err(message) => return Ok(refuse(message, 2)),
    };
    let mut said = Said::default();
    if as_json {
        let pairs: Vec<Value> = got
            .iter()
            .map(|p| json!({"doc": p.doc, "file": p.file, "line": p.line, "before": p.before, "after": p.after}))
            .collect();
        said.json(&json!({"ref": at, "pairs": pairs, "docx": changes}));
        return Ok(said.done(0));
    }
    let mut out = vec![
        format!("<!-- octavo writing --harvest {at} -->"),
        String::new(),
        format!("# {}", say("Sentences the author revised since {ref}", lang, [("ref", at.into())])),
        String::new(),
    ];
    if got.is_empty() {
        out.push(tr("(no sentence changed)", lang).to_string());
    }
    for (i, p) in got.iter().enumerate() {
        out.push(format!("## H{} — {}:{}\n", i + 1, p.file, p.line));
        out.push(format!("- Before: {}\n- After: {}\n", p.before, p.after));
    }
    if let (Some(path), Some(changes)) = (&docx, &changes) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        out.push(format!("# {}\n", say("A coauthor's changes and comments in {file}", lang, [("file", name.into())])));
        let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
        for (i, p) in changes.iter().enumerate() {
            out.push(format!("## D{}\n\n- Context: {}", i + 1, text(p, "context")));
            for c in p["changes"].as_array().into_iter().flatten() {
                out.push(format!("- {} ({}): {}", text(c, "kind"), text(c, "author"), text(c, "text")));
            }
            out.push(String::new());
        }
    }
    said.line(out.join("\n").trim_end_matches(is_py_ws));
    Ok(said.done(0))
}
