//! `octavo review FILE.docx`: a coauthor's tracked changes and comments, listed for reading. Port of
//! `octavo/review.py`. Nothing goes back into the manuscript from here: in the .docx the numbers are
//! already literal text, and writing them back would pin them.

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use roxmltree::{Document, Node};
use serde_json::Value;

use crate::cli_json::{py_json_dumps, slot_map, tr, tr_pairs, tr_slots};
use crate::cliargs;
use crate::fontget;
use crate::i18n;
use crate::prepare::preprocess::{py_split_ws, py_strip};
use crate::zipfile;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[derive(Clone, PartialEq)]
struct Change {
    kind: &'static str,
    author: String,
    date: String,
    text: String,
}

/// One paragraph's changes, with the paragraph as it reads after them.
struct Para {
    index: usize,
    context: String,
    changes: Vec<Change>,
}

enum Stop {
    /// Said to the reader, in the display language.
    Said(String),
    Python(String),
}

fn is(node: &Node, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name && node.tag_name().namespace() == Some(W)
}

/// All `w:t` and `w:delText` under the element, joined.
fn text_of(node: &Node) -> String {
    let mut out = String::new();
    for el in node.descendants().filter(|n| is(n, "t") || is(n, "delText")) {
        // the text before the first child element; a comment in it does not end it
        for part in el.children().take_while(|c| !c.is_element()).filter(Node::is_text) {
            out.push_str(part.text().unwrap_or_default());
        }
    }
    out
}

fn change(kind: &'static str, node: &Node, text: String, lang: &str) -> Change {
    let date: String = node.attribute((W, "date")).unwrap_or_default().chars().take(16).collect();
    Change {
        kind,
        author: node.attribute((W, "author")).unwrap_or_else(|| tr("(unknown)", lang)).to_string(),
        date: date.replace('T', " "),
        text,
    }
}

fn xml(bytes: &[u8]) -> Result<&str, Stop> {
    let text = std::str::from_utf8(bytes).map_err(|_| Stop::Python("XML that is not UTF-8".into()))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

fn parse(text: &str) -> Result<Document<'_>, Stop> {
    Document::parse(text).map_err(|e| Stop::Python(format!("XML: {e}")))
}

fn collect(path: &Path, lang: &str) -> Result<Vec<Para>, Stop> {
    let shown = path.to_string_lossy();
    let cannot = |why: &str| {
        Stop::Said(tr_pairs("cannot read {path} as a .docx ({why})", lang, &[("path", &shown), ("why", why)]))
    };
    if !path.is_file() {
        return Err(Stop::Said(tr_pairs("no such file: {path}", lang, &[("path", &shown)])));
    }
    let data = fs::read(path).map_err(|e| Stop::Python(e.to_string()))?;
    if !zipfile::has_end(&data[data.len().saturating_sub(22 + 65535)..]) {
        return Err(cannot("File is not a zip file"));
    }
    let members = fontget::unzip(&data, &["word/comments.xml", "word/document.xml"]).map_err(Stop::Python)?;
    let member = |name: &str| members.iter().rfind(|(n, _)| n == name).map(|(_, bytes)| bytes.as_slice());

    let mut comments: Vec<(String, Change)> = Vec::new();
    if let Some(bytes) = member("word/comments.xml") {
        for c in parse(xml(bytes)?)?.descendants().filter(|n| is(n, "comment")) {
            let text = py_split_ws(&text_of(&c)).join(" ");
            comments.push((c.attribute((W, "id")).unwrap_or_default().to_string(), change("comment", &c, text, lang)));
        }
    }
    let Some(bytes) = member("word/document.xml") else {
        return Err(cannot("\"There is no item named 'word/document.xml' in the archive\""));
    };
    let body = parse(xml(bytes)?)?;
    let mut out = Vec::new();
    for (i, para) in body.descendants().filter(|n| is(n, "p")).enumerate() {
        let mut changes: Vec<Change> = Vec::new();
        let mut reads = String::new();
        let comment = |node: &Node, changes: &mut Vec<Change>| {
            let id = node.attribute((W, "id")).unwrap_or_default();
            if let Some((_, c)) = comments.iter().rfind(|(cid, _)| cid == id)
                && !changes.contains(c)
            {
                changes.push(c.clone());
            }
        };
        for node in para.children().filter(Node::is_element) {
            if is(&node, "ins") || is(&node, "del") {
                let text = text_of(&node);
                let kind = if is(&node, "ins") { "ins" } else { "del" };
                if !py_strip(&text).is_empty() {
                    changes.push(change(kind, &node, text.clone(), lang));
                }
                if kind == "ins" {
                    reads.push_str(&text);
                }
            } else if is(&node, "commentRangeStart") {
                comment(&node, &mut changes);
            } else {
                // a comment without a range has only its reference, inside a run
                for r in node.descendants().filter(|n| is(n, "commentReference")) {
                    comment(&r, &mut changes);
                }
                reads.push_str(&text_of(&node));
            }
        }
        if !changes.is_empty() {
            out.push(Para { index: i + 1, context: py_split_ws(&reads).join(" "), changes });
        }
    }
    Ok(out)
}

fn as_json(paras: Vec<Para>) -> String {
    let text = Value::String;
    let change = |c: Change| {
        Value::Object(slot_map(&[
            ("kind", text(c.kind.into())),
            ("author", text(c.author)),
            ("date", text(c.date)),
            ("text", text(c.text)),
        ]))
    };
    let para = |p: Para| {
        Value::Object(slot_map(&[
            ("index", Value::from(p.index)),
            ("context", text(p.context)),
            ("changes", Value::Array(p.changes.into_iter().map(change).collect())),
        ]))
    };
    py_json_dumps(&Value::Array(paras.into_iter().map(para).collect()))
}

fn first(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn show(path: &Path, paras: &[Para], lang: &str) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if paras.is_empty() {
        println!("{name}: {}", tr("no tracked changes and no comments", lang));
        println!("  {}", tr("without Word's Track Changes on, edits leave no trace", lang));
        return;
    }
    let n: usize = paras.iter().map(|p| p.changes.len()).sum();
    let slots = slot_map(&[("n", Value::from(n)), ("paras", Value::from(paras.len()))]);
    let text = "{n} {n|change|changes} in {paras} {paras|paragraph|paragraphs}";
    println!("{name}: {}", tr_slots(text, lang, &slots));
    let mut who: Vec<(&str, usize)> = Vec::new();
    for c in paras.iter().flat_map(|p| &p.changes) {
        match who.iter_mut().find(|(a, _)| *a == c.author) {
            Some((_, n)) => *n += 1,
            None => who.push((&c.author, 1)),
        }
    }
    who.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let who: Vec<String> =
        who.iter().map(|(a, n)| tr_pairs("{who}: {n}", lang, &[("who", a), ("n", &n.to_string())])).collect();
    println!("  {}\n", who.join(if lang == "ja" { "、" } else { ", " }));
    for p in paras {
        let head = tr_pairs("paragraph {n}", lang, &[("n", &p.index.to_string())]);
        println!("  {head}: {}", first(&p.context, 76));
        for c in &p.changes {
            let kind = match c.kind {
                "ins" => "inserted",
                "del" => "deleted",
                other => other,
            };
            let date = if c.date.is_empty() { String::new() } else { format!("  {}", c.date) };
            println!("    [{}] {}{date}", tr(kind, lang), c.author);
            println!("      {}", first(&c.text, 120));
        }
        println!();
    }
    for line in [
        "This list is **for reading**. Do not copy the docx back into the manuscript.",
        "In the returned docx, {{n_obs}} is already the literal text \"1,523\";",
        "writing it back pins the number into the manuscript (and breaks what this tool is for).",
        "Make the edits in the .md, and change numbers in the .qmd.",
    ] {
        println!("  {}", tr(line, lang));
    }
}

const SPEC: cliargs::Spec =
    cliargs::Spec { flags: &["--comments", "--insertions", "--json"], values: &[], optional: &[], positional: (1, 1) };

/// The changes of a .docx for `octavo writing --harvest`: paragraphs as `{context, changes: [{kind,
/// author, text}]}`. The inner `Err` is said to the reader.
pub(crate) fn for_harvest(path: &Path, lang: &str) -> Result<Result<Vec<Value>, String>, String> {
    let paras = match collect(path, lang) {
        Ok(paras) => paras,
        Err(Stop::Python(why)) => return Err(why),
        Err(Stop::Said(why)) => return Ok(Err(why)),
    };
    let change = |c: &Change| serde_json::json!({"kind": c.kind, "author": c.author, "text": c.text});
    Ok(Ok(paras
        .iter()
        .map(|p| serde_json::json!({"context": p.context, "changes": p.changes.iter().map(change).collect::<Vec<_>>()}))
        .collect()))
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let a = cliargs::parse(&args[1..], &SPEC)?;
    let lang = i18n::language();
    let path = cliargs::py_path(&a.positional[0]);
    let mut paras = match collect(&path, lang) {
        Ok(paras) => paras,
        Err(Stop::Python(why)) => return Err(why),
        Err(Stop::Said(why)) => {
            if a.flag("--json") {
                eprintln!("{why}");
            } else {
                println!("{why}");
            }
            return Ok(ExitCode::from(1));
        }
    };
    if a.flag("--json") {
        println!("{}", as_json(paras));
        return Ok(ExitCode::SUCCESS);
    }
    let only = if a.flag("--comments") {
        "comment"
    } else if a.flag("--insertions") {
        "ins"
    } else {
        ""
    };
    if !only.is_empty() {
        for p in &mut paras {
            p.changes.retain(|c| c.kind == only);
        }
        paras.retain(|p| !p.changes.is_empty());
    }
    show(&path, &paras, lang);
    Ok(ExitCode::SUCCESS)
}
