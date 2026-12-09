//! Name lists (`author = {Family, Given and Other Name}`) as CSL names.

use serde_json::{Map, Value, json};

use super::Refused;
use super::text;

fn refuse<T>(why: &str) -> Result<T, Refused> {
    Err(Refused::new(why))
}

/// Split `s` at `sep` characters found outside braces.
fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if c == sep && depth == 0 {
            parts.push(String::new());
        } else {
            parts.last_mut().unwrap().push(c);
        }
    }
    parts
}

fn words(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if c.is_whitespace() && depth == 0 {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn and_split(raw: &str) -> Vec<String> {
    // " and " as a whole whitespace-separated word, outside braces
    let ws = words(raw);
    let mut out: Vec<Vec<String>> = vec![vec![]];
    for w in ws {
        if w == "and" {
            out.push(vec![]);
        } else {
            out.last_mut().unwrap().push(w);
        }
    }
    out.into_iter().map(|v| v.join(" ")).collect()
}

fn text_of(raw: &str, given: bool) -> Result<String, Refused> {
    let inl = text::parse(raw)?;
    let mut inl = inl;
    if given {
        for x in inl.iter_mut() {
            if let text::Inl::Str(s) = x {
                *s = text::space_initials(s)?;
            }
        }
    }
    text::plain(&inl)
}

/// Not capitalised: a particle ("van", "de la", and also words that start with no capital).
fn is_lower_word(w: &str) -> bool {
    match w.chars().next() {
        Some('{') | Some('\\') | None => false,
        Some(c) => !c.is_uppercase() && !matches!(c, 'ǅ' | 'ǈ' | 'ǋ' | 'ǲ'),
    }
}

/// Family part: (dropping particle, family). The particle is the leading run of lower-case words.
fn family_parts(ws: &[String]) -> Result<(Option<String>, String), Refused> {
    let n = ws.len();
    let k = (0..n.saturating_sub(1))
        .take_while(|&i| is_lower_word(&ws[i]))
        .count();
    if k == 0 {
        return Ok((None, text_of(&ws.join(" "), false)?));
    }
    Ok((
        Some(text_of(&ws[..k].join(" "), false)?),
        text_of(&ws[k..].join(" "), false)?,
    ))
}

fn one_name(raw: &str) -> Result<Value, Refused> {
    let raw = raw.trim();
    if raw.is_empty() {
        return refuse("names: empty name");
    }
    if raw.contains('~') {
        return refuse("names: tie");
    }
    let parts = split_top(raw, ',');
    let mut m = Map::new();
    match parts.len() {
        1 => {
            let ws = words(raw);
            if ws.len() == 1 {
                let w = &ws[0];
                if w.starts_with('{') && w.ends_with('}') {
                    if raw == "{others}" {
                        return refuse("names: {others}");
                    }
                    m.insert("literal".into(), json!(text_of(&w[1..w.len() - 1], false)?));
                } else {
                    m.insert("family".into(), json!(text_of(w, false)?));
                }
                return Ok(Value::Object(m));
            }
            if ws.iter().any(|w| w.starts_with('{')) {
                return refuse("names: braces in a name without comma");
            }
            let n = ws.len();
            let first = (0..n - 1).find(|&i| is_lower_word(&ws[i]));
            let (given_end, particle, fam_start) = match first {
                None => (n - 1, None, n - 1),
                Some(f) => {
                    let k = (f..n - 1).take_while(|&i| is_lower_word(&ws[i])).count();
                    (f, Some(text_of(&ws[f..f + k].join(" "), false)?), f + k)
                }
            };
            if let Some(p) = particle {
                m.insert("dropping-particle".into(), json!(p));
            }
            m.insert(
                "family".into(),
                json!(text_of(&ws[fam_start..].join(" "), false)?),
            );
            if given_end > 0 {
                m.insert(
                    "given".into(),
                    json!(text_of(&ws[..given_end].join(" "), true)?),
                );
            }
        }
        2 | 3 => {
            let fam = words(&parts[0]);
            if fam.is_empty() {
                return refuse("names: empty family");
            }
            let (particle, family) = family_parts(&fam)?;
            if let Some(p) = particle {
                m.insert("dropping-particle".into(), json!(p));
            }
            m.insert("family".into(), json!(family));
            let (given, suffix) = if parts.len() == 2 {
                (parts[1].trim(), None)
            } else {
                (parts[2].trim(), Some(parts[1].trim()))
            };
            if given.is_empty() {
                return refuse("names: empty given name");
            }
            m.insert("given".into(), json!(text_of(given, true)?));
            if let Some(s) = suffix {
                if s.is_empty() {
                    return refuse("names: empty suffix");
                }
                m.insert("suffix".into(), json!(text_of(s, false)?));
            }
        }
        _ => return refuse("names: more than two commas"),
    }
    Ok(Value::Object(m))
}

pub fn parse(raw: &str) -> Result<Vec<Value>, Refused> {
    let list = and_split(raw);
    let n = list.len();
    let mut out = Vec::new();
    for (i, item) in list.iter().enumerate() {
        if item == "others" {
            if i + 1 != n || n == 1 {
                return refuse("names: others");
            }
            out.push(json!({"literal": "others"}));
        } else {
            out.push(one_name(item)?);
        }
    }
    Ok(out)
}
