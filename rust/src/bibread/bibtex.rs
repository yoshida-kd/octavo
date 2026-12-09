//! The `.bib` file itself: entries, fields, `@string` macros. Anything unusual is refused.

use super::Refused;

#[derive(Debug, Clone)]
pub struct RawEntry {
    pub ty: String,
    pub key: String,
    /// (lower-case name, raw value) in file order
    pub fields: Vec<(String, String)>,
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

struct Cur<'a> {
    c: &'a [char],
    i: usize,
}

impl Cur<'_> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }
    fn ident(&mut self) -> String {
        let mut s = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ':' | '.' | '+' | '/') {
                s.push(ch);
                self.i += 1;
            } else {
                break;
            }
        }
        s
    }
    /// A balanced `{...}` group; returns the inside, raw.
    fn braced(&mut self) -> Result<String, Refused> {
        let mut depth = 0usize;
        let mut out = String::new();
        loop {
            let Some(ch) = self.peek() else {
                return Err(Refused::new("bib: unterminated brace"));
            };
            self.i += 1;
            if ch == '\\' {
                match self.peek() {
                    Some(n @ ('{' | '}')) => {
                        let _ = n;
                        return Err(Refused::new("bib: escaped brace"));
                    }
                    Some(n) => {
                        out.push(ch);
                        out.push(n);
                        self.i += 1;
                        continue;
                    }
                    None => return Err(Refused::new("bib: unterminated brace")),
                }
            }
            if ch == '{' {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    return Ok(out);
                }
            }
            out.push(ch);
        }
    }
    fn quoted(&mut self) -> Result<String, Refused> {
        self.i += 1;
        let mut depth = 0usize;
        let mut out = String::new();
        loop {
            let Some(ch) = self.peek() else {
                return Err(Refused::new("bib: unterminated quote"));
            };
            self.i += 1;
            match ch {
                '"' if depth == 0 => return Ok(out),
                '{' => depth += 1,
                '}' => {
                    if depth == 0 {
                        return Err(Refused::new("bib: unbalanced brace in quote"));
                    }
                    depth -= 1;
                }
                '\\' => return Err(Refused::new("bib: backslash in quoted value")),
                _ => {}
            }
            out.push(ch);
        }
    }
    fn value(&mut self, macros: &[(String, String)], field: &str) -> Result<String, Refused> {
        let mut out = String::new();
        loop {
            self.ws();
            match self.peek() {
                Some('{') => out.push_str(&self.braced()?),
                Some('"') => out.push_str(&self.quoted()?),
                Some(ch) if ch.is_ascii_digit() => {
                    while let Some(d) = self.peek().filter(char::is_ascii_digit) {
                        out.push(d);
                        self.i += 1;
                    }
                }
                Some(ch) if ch.is_ascii_alphabetic() => {
                    let name = self.ident().to_lowercase();
                    if let Some((_, v)) = macros.iter().find(|(k, _)| *k == name) {
                        out.push_str(v);
                    } else if field == "month" && MONTHS.contains(&name.as_str()) {
                        out.push_str(&name);
                    } else {
                        return Err(Refused::new("bib: unknown macro"));
                    }
                }
                _ => return Err(Refused::new("bib: odd value")),
            }
            self.ws();
            if self.peek() == Some('#') {
                self.i += 1;
            } else {
                return Ok(out);
            }
        }
    }
}

pub fn parse(text: &str) -> Result<Vec<RawEntry>, Refused> {
    let chars: Vec<char> = text.chars().collect();
    let mut cur = Cur { c: &chars, i: 0 };
    let mut macros: Vec<(String, String)> = Vec::new();
    let mut entries: Vec<RawEntry> = Vec::new();
    while let Some(ch) = cur.peek() {
        cur.i += 1;
        if ch != '@' {
            continue;
        }
        cur.ws();
        let ty = cur.ident().to_lowercase();
        cur.ws();
        if cur.peek() != Some('{') {
            return Err(Refused::new("bib: entry without brace"));
        }
        cur.i += 1;
        cur.ws();
        if ty == "string" {
            let name = cur.ident().to_lowercase();
            cur.ws();
            if name.is_empty() || cur.peek() != Some('=') {
                return Err(Refused::new("bib: bad @string"));
            }
            cur.i += 1;
            let v = cur.value(&macros, "")?;
            cur.ws();
            if cur.peek() != Some('}') {
                return Err(Refused::new("bib: bad @string"));
            }
            cur.i += 1;
            macros.push((name, v));
            continue;
        }
        if ty == "comment" || ty == "preamble" || ty.is_empty() {
            return Err(Refused::new("bib: @comment / @preamble"));
        }
        let key = {
            let mut k = String::new();
            while let Some(c2) = cur.peek() {
                if c2 == ',' || c2 == '}' || c2.is_whitespace() {
                    break;
                }
                k.push(c2);
                cur.i += 1;
            }
            k
        };
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-:.".contains(c))
        {
            return Err(Refused::new("bib: unusual key"));
        }
        cur.ws();
        if cur.peek() != Some(',') {
            return Err(Refused::new("bib: entry without fields"));
        }
        let mut fields: Vec<(String, String)> = Vec::new();
        loop {
            match cur.peek() {
                Some(',') => {
                    cur.i += 1;
                    cur.ws();
                }
                Some('}') => {
                    cur.i += 1;
                    break;
                }
                _ => return Err(Refused::new("bib: odd entry")),
            }
            if cur.peek() == Some('}') {
                cur.i += 1;
                break;
            }
            let name = cur.ident().to_lowercase();
            cur.ws();
            if name.is_empty() || cur.peek() != Some('=') {
                return Err(Refused::new("bib: odd field"));
            }
            cur.i += 1;
            let v = cur.value(&macros, &name)?;
            if fields.iter().any(|(k, _)| *k == name) {
                return Err(Refused::new("bib: duplicate field"));
            }
            fields.push((name, v));
            cur.ws();
        }
        if entries.iter().any(|e| e.key == key) {
            return Err(Refused::new("bib: duplicate key"));
        }
        entries.push(RawEntry { ty, key, fields });
    }
    Ok(entries)
}
