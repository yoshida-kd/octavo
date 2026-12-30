//! `octavo/theorems.py`.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::Msg;
use super::crossref::{self, DIV_OPEN, Env, Item, attr_value, div_attr, div_classes, label_in, theorem_env};

const RESTATED: &str = "octavo-restated";

static DIV_CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^:{3,}\s*$").unwrap());
static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(```+|~~~+)").unwrap());
static STRIP_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"#(?:fig|tbl|eq|sec)-[A-Za-z0-9_-]+").unwrap());
static RESTATE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#([\w.:-]+)").unwrap());

/// A theorem-like block collected from the document (`::: {.question #...}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub env: Env,
    pub label: Option<String>,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub item: Option<Item>,
}

fn update_fence(fence: &mut Option<u8>, line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        let mark = trimmed.as_bytes()[0];
        *fence = match *fence {
            None => Some(mark),
            Some(open) if open == mark => None,
            Some(open) => Some(open),
        };
        true
    } else {
        false
    }
}

/// Outermost matching divs as `(open_line, close_line, attr)` outside code fences.
fn divs(lines: &[String], mut want: impl FnMut(&[String], &str) -> bool) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut fence: Option<u8> = None;
    let mut stack: Vec<(usize, Option<String>)> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.contains('\n') {
            for sub in line.split('\n') {
                update_fence(&mut fence, sub);
            }
            continue;
        }
        if update_fence(&mut fence, line) {
            continue;
        }
        if fence.is_some() {
            continue;
        }
        let trimmed = line.trim();
        if !trimmed.starts_with(":::") {
            continue;
        }
        if let Some(m) = DIV_OPEN.captures(trimmed)
            && !DIV_CLOSE.is_match(trimmed)
        {
            let attr = div_attr(&m);
            let cls = div_classes(&attr);
            let hit = want(&cls, &attr);
            let inside = stack.iter().any(|(_, a)| a.is_some());
            stack.push((i, if hit && !inside { Some(attr) } else { None }));
            continue;
        }
        if DIV_CLOSE.is_match(trimmed)
            && let Some((start, attr)) = stack.pop()
            && let Some(attr) = attr
        {
            out.push((start, i, attr));
        }
    }
    out
}

fn strip_labels(body: &str) -> String {
    STRIP_LABEL.replace_all(body, "").into_owned()
}

/// `theorems.collect`: the theorem-like blocks of the document (body and appendix) in order,
/// numbered as `crossref.number` counts them.
pub fn collect(sources: &[(String, bool)], envs: &[(String, Env)], mode: &str, start: i64) -> Vec<Block> {
    let mut out = Vec::new();
    for (text, is_app) in sources {
        let nums = crossref::number(text, mode, *is_app, None, None, start, Some(envs));
        let mut by_line: HashMap<usize, Item> = HashMap::new();
        for it in nums.items {
            if envs.iter().any(|(k, _)| *k == it.kind) {
                by_line.insert(it.line, it);
            }
        }
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        for (s, e, attr) in divs(&lines, |_, a| theorem_env(a, envs).is_some()) {
            let env = theorem_env(&attr, envs).expect("matched").clone();
            out.push(Block {
                label: label_in(Some(&attr), Some(&env.name)),
                title: attr_value(&attr, "title").unwrap_or_default(),
                body: lines[s + 1..e].join("\n"),
                item: by_line.get(&s).cloned(),
                env,
            });
        }
    }
    out
}

/// Expand `::: {.restate #x}` and `::: {.list-of ...}` divs into `octavo-restated` copies.
pub fn expand(
    md: &str,
    blocks: &[Block],
    envs: &[(String, Env)],
    report: Option<&mut Vec<Msg>>,
) -> String {
    if !md.contains("restate") && !md.contains("list-of") {
        return md.to_string();
    }
    let mut lines: Vec<String> = md.split('\n').map(str::to_string).collect();
    let spots = divs(&lines, |cls, _| {
        cls.iter().any(|c| c == "restate" || c == "list-of")
    });
    if spots.is_empty() {
        return md.to_string();
    }
    let mut by_label: HashMap<&str, usize> = HashMap::new();
    for (i, b) in blocks.iter().enumerate() {
        if let Some(ref lab) = b.label
            && !lab.is_empty()
        {
            by_label.insert(lab.as_str(), i);
        }
    }
    let mut missing: Vec<String> = Vec::new();
    for (s, e, attr) in spots.into_iter().rev() {
        let cls = div_classes(&attr);
        let (rep, short): (Vec<usize>, bool) = if cls.iter().any(|c| c == "restate") {
            let m = RESTATE_ID.captures(&attr);
            let idx = m.as_ref().and_then(|c| by_label.get(&c[1]).copied());
            if idx.is_none() {
                missing.push(m.map_or("?", |c| c.get(1).unwrap().as_str()).to_string());
            }
            (idx.into_iter().collect(), false)
        } else {
            let kinds: Vec<&str> = cls
                .iter()
                .filter(|c| envs.iter().any(|(k, _)| k == *c))
                .map(String::as_str)
                .collect();
            let rep = blocks
                .iter()
                .enumerate()
                .filter(|(_, b)| {
                    if !kinds.is_empty() {
                        kinds.contains(&b.env.name.as_str())
                    } else {
                        b.env.counter.as_deref().is_some_and(|c| !c.is_empty())
                    }
                })
                .map(|(i, _)| i)
                .collect();
            let short = cls.iter().any(|c| c == "titles");
            (rep, short)
        };
        let mut chunks: Vec<String> = Vec::new();
        for i in rep {
            let b = &blocks[i];
            let short_attr = if short { " short=1" } else { "" };
            chunks.push(format!("::: {{.{RESTATED} n={i}{short_attr}}}"));
            chunks.push(if short {
                String::new()
            } else {
                strip_labels(&b.body)
            });
            chunks.push(":::".to_string());
            chunks.push(String::new());
        }
        if chunks.is_empty() {
            lines.splice(s..=e, [String::new()]);
        } else {
            lines.splice(s..=e, chunks);
        }
    }
    if !missing.is_empty()
        && let Some(rep) = report
    {
        let names = missing
            .iter()
            .map(|x| format!("#{x}"))
            .collect::<Vec<_>>()
            .join(", ");
        rep.push(Msg::new(
            Some("crossref"),
            "nothing to restate for {names} (no block with that label)",
            [("names", json!(names))],
        ));
    }
    lines.join("\n")
}

/// Replace theorem and restated divs with backend-formatted blocks, preserving line count.
pub fn render(
    mut lines: Vec<String>,
    items_by_line: &HashMap<usize, &Item>,
    blocks: &[Block],
    envs: &[(String, Env)],
    mut fmt_theorem: impl FnMut(&Env, Option<&Item>, &str, &str) -> String,
    mut fmt_restate: impl FnMut(&Env, Option<&Item>, &str, &str, bool) -> String,
) -> Vec<String> {
    let spots = divs(&lines, |cls, attr| {
        cls.iter().any(|c| c == RESTATED) || theorem_env(attr, envs).is_some()
    });
    for (s, e, attr) in spots.into_iter().rev() {
        let cls = div_classes(&attr);
        let body = lines[s + 1..e].join("\n");
        let out = if cls.iter().any(|c| c == RESTATED) {
            let idx: usize = attr_value(&attr, "n")
                .expect("restated block index")
                .parse()
                .expect("valid index");
            let b = &blocks[idx];
            let short = attr_value(&attr, "short").as_deref() == Some("1");
            fmt_restate(&b.env, b.item.as_ref(), &b.title, &body, short)
        } else {
            let env = theorem_env(&attr, envs).expect("theorem env");
            let title = attr_value(&attr, "title").unwrap_or_default();
            fmt_theorem(env, items_by_line.get(&s).copied(), &title, &body)
        };
        lines[s] = out;
        for slot in &mut lines[s + 1..=e] {
            slot.clear();
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::cases::{check, s};
    use crate::prepare::crossref::parse_envs;
    use serde_json::json;

    #[test]
    fn expand_as_python() {
        check("theorems.expand", |r| {
            let blocks: Vec<Block> = match &r["args"]["blocks"] {
                serde_json::Value::Array(arr) => arr
                    .iter()
                    .map(|v| serde_json::from_value::<Block>(v.clone()).unwrap())
                    .collect(),
                serde_json::Value::Object(map) if map.is_empty() => Vec::new(),
                other => panic!("unexpected blocks arg: {other}"),
            };
            let envs = parse_envs(&r["args"]["envs"]);
            json!(expand(s(r, "md"), &blocks, &envs, None))
        });
    }

    #[test]
    fn collect_as_python() {
        check("theorems.collect", |r| {
            let args = &r["args"];
            let sources: Vec<(String, bool)> = args["sources"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| {
                    let a = pair.as_array().unwrap();
                    (a[0].as_str().unwrap().to_string(), a[1].as_bool().unwrap())
                })
                .collect();
            let envs = parse_envs(&args["envs"]);
            let start = args.get("start").and_then(|v| v.as_i64()).unwrap_or(1);
            json!(collect(&sources, &envs, s(r, "mode"), start))
        });
    }
}
