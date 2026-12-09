// Ported from unicode-collation 0.1.3.7 (Text.Collate.Lang),
// Copyright (c) 2021 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use std::fmt;

/// Represents a BCP 47 language tag (<https://tools.ietf.org/html/bcp47>).
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Lang {
    pub language: String,
    pub script: Option<String>,
    pub region: Option<String>,
    pub variants: Vec<String>,
    pub extensions: Vec<(String, Vec<(String, String)>)>,
    pub private_use: Vec<String>,
}

impl Lang {
    pub fn und() -> Self {
        Self {
            language: "und".to_string(),
            ..Default::default()
        }
    }

    pub fn from_tag_lossy(s: &str) -> Self {
        parse_lang(s).unwrap_or_else(|_| Self::und())
    }

    pub fn extension_keyword(&self, ext: &str, key: &str) -> Option<&str> {
        self.extensions
            .iter()
            .find(|(e, _)| e == ext)
            .and_then(|(_, kvs)| kvs.iter().find(|(k, _)| k == key))
            .map(|(_, v)| v.as_str())
    }
}

impl fmt::Display for Lang {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&render_lang(self))
    }
}

/// Find best match for a `Lang` in a slice of `(Lang, T)`.
pub fn lookup_lang<'a, T>(lang: &Lang, table: &'a [(Lang, T)]) -> Option<(&'a Lang, &'a T)> {
    fn maybe_match(a: Option<&str>, b: Option<&str>) -> Option<bool> {
        match (a, b) {
            (None, None) => Some(true),
            (None, Some(_)) => Some(false),
            (Some(x), Some(y)) if x == y => Some(true),
            (Some(_), _) => None,
        }
    }

    let lang_co = lang.extension_keyword("u", "co");

    type MatchScore = (bool, bool, bool, bool);
    let mut matches: Vec<(MatchScore, &'a Lang, &'a T)> = Vec::new();
    for (l, t) in table {
        if lang.language != l.language {
            continue;
        }
        let lm = true;
        let Some(sm) = maybe_match(l.script.as_deref(), lang.script.as_deref()) else {
            continue;
        };
        let Some(rm) = maybe_match(l.region.as_deref(), lang.region.as_deref()) else {
            continue;
        };
        let Some(cm) = maybe_match(l.extension_keyword("u", "co"), lang_co) else {
            continue;
        };
        matches.push(((lm, sm, rm, cm), l, t));
    }

    // Haskell `sortOn (Down . fst)` is a stable sort in descending order of score.
    matches.sort_by_key(|a| std::cmp::Reverse(a.0));
    matches.first().map(|(_, l, t)| (*l, *t))
}

/// Render a `Lang` in BCP 47 form.
pub fn render_lang(lang: &Lang) -> String {
    let mut out = String::new();
    out.push_str(&lang.language);
    if let Some(ref s) = lang.script {
        out.push('-');
        out.push_str(s);
    }
    if let Some(ref r) = lang.region {
        out.push('-');
        out.push_str(r);
    }
    for v in &lang.variants {
        out.push('-');
        out.push_str(v);
    }
    for (c, ks) in &lang.extensions {
        out.push('-');
        out.push_str(c);
        for (k, v) in ks {
            out.push('-');
            out.push_str(k);
            if !v.is_empty() {
                out.push('-');
                out.push_str(v);
            }
        }
    }
    if !lang.private_use.is_empty() {
        out.push_str("-x");
        for p in &lang.private_use {
            out.push('-');
            out.push_str(p);
        }
    }
    out
}

fn is_ascii_alpha(t: &str) -> bool {
    t.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_ascii_alphanum(t: &str) -> bool {
    t.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_ascii_digits(t: &str) -> bool {
    t.bytes().all(|b| b.is_ascii_digit())
}

fn to_title_ascii(t: &str) -> String {
    let mut chars = t.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let mut s = String::with_capacity(t.len());
            s.push(first.to_ascii_uppercase());
            for c in chars {
                s.push(c.to_ascii_lowercase());
            }
            s
        }
    }
}

/// Parse a BCP 47 language tag as a `Lang`.
pub fn parse_lang(input: &str) -> Result<Lang, String> {
    let prefix = input
        .split(|c: char| c.is_whitespace())
        .next()
        .unwrap_or("");
    let tokens: Vec<&str> = prefix.split(['-', '_']).collect();
    let mut pos = 0usize;

    // pLanguage
    let tok0 = *tokens
        .get(pos)
        .ok_or_else(|| "unexpected end of input expecting language".to_string())?;
    let language = if is_ascii_alpha(tok0) && (2..=3).contains(&tok0.len()) {
        pos += 1;
        let baselang = tok0.to_ascii_lowercase();
        let mut extlangs = Vec::new();
        while extlangs.len() < 3 {
            if let Some(&t) = tokens.get(pos)
                && is_ascii_alpha(t)
                && t.len() == 3
            {
                extlangs.push(t.to_ascii_lowercase());
                pos += 1;
            } else {
                break;
            }
        }
        if extlangs.is_empty() {
            baselang
        } else {
            format!("{baselang}-{}", extlangs.join("-"))
        }
    } else if is_ascii_alpha(tok0) && (4..=8).contains(&tok0.len()) {
        pos += 1;
        tok0.to_ascii_lowercase()
    } else {
        return Err(format!("unexpected {tok0:?} expecting language"));
    };

    // pScript: 4ALPHA
    let script = if let Some(&t) = tokens.get(pos)
        && is_ascii_alpha(t)
        && t.len() == 4
    {
        pos += 1;
        Some(to_title_ascii(t))
    } else {
        None
    };

    // pRegion: 2ALPHA / 3DIGIT
    let region = if let Some(&t) = tokens.get(pos)
        && ((is_ascii_alpha(t) && t.len() == 2) || (is_ascii_digits(t) && t.len() == 3))
    {
        pos += 1;
        Some(t.to_ascii_uppercase())
    } else {
        None
    };

    // pVariant: 5*8alphanum / (DIGIT 3alphanum)
    let mut variants = Vec::new();
    while let Some(&t) = tokens.get(pos) {
        let is_var = is_ascii_alphanum(t)
            && ((5..=8).contains(&t.len())
                || (t.len() == 4 && t.as_bytes()[0].is_ascii_digit()));
        if is_var {
            variants.push(t.to_ascii_lowercase());
            pos += 1;
        } else {
            break;
        }
    }

    // pExtension: singleton *(3..8 alphanum attr) *(2alpha *(3..8 alphanum))
    let mut extensions = Vec::new();
    while let Some(&t) = tokens.get(pos) {
        if t.len() == 1 && is_ascii_alphanum(t) {
            let singleton = t.to_ascii_lowercase();
            pos += 1;
            let mut kvs: Vec<(String, String)> = Vec::new();
            while let Some(&at) = tokens.get(pos) {
                if is_ascii_alphanum(at) && (3..=8).contains(&at.len()) {
                    kvs.push((at.to_ascii_lowercase(), String::new()));
                    pos += 1;
                } else {
                    break;
                }
            }
            while let Some(&kt) = tokens.get(pos) {
                if is_ascii_alpha(kt) && kt.len() == 2 {
                    let key = kt.to_string();
                    pos += 1;
                    let mut types = Vec::new();
                    while let Some(&tt) = tokens.get(pos) {
                        if is_ascii_alphanum(tt) && (3..=8).contains(&tt.len()) {
                            types.push(tt);
                            pos += 1;
                        } else {
                            break;
                        }
                    }
                    kvs.push((key, types.join("-")));
                } else {
                    break;
                }
            }
            extensions.push((singleton, kvs));
        } else {
            break;
        }
    }

    // pPrivateUse: "x" 1*(1..8 alphanum)
    let mut private_use = Vec::new();
    if let Some(&t) = tokens.get(pos)
        && t.eq_ignore_ascii_case("x")
    {
        let start = pos;
        pos += 1;
        while let Some(&pt) = tokens.get(pos) {
            if is_ascii_alphanum(pt) && (1..=8).contains(&pt.len()) {
                private_use.push(pt.to_string());
                pos += 1;
            } else {
                break;
            }
        }
        if private_use.is_empty() {
            pos = start;
            let _ = pos;
        }
    }

    Ok(Lang {
        language,
        script,
        region,
        variants,
        extensions,
        private_use,
    })
}
