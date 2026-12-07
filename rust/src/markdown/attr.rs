//! Attribute blocks: `{#id .class key=value key="a value" -}`.

use super::ast::Attr;

/// The attributes at the start of `s` (which begins with `{`), and how many bytes they took.
pub fn parse(s: &str) -> Option<(Attr, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'{') {
        return None;
    }
    let mut a = Attr::default();
    let mut i = 1;
    loop {
        while i < b.len() && (b[i] == b' ' || b[i] == b'\t' || b[i] == b'\n') {
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        match b[i] {
            b'}' => return Some((a, i + 1)),
            b'#' => {
                let (w, n) = word(&s[i + 1..]);
                if w.is_empty() {
                    return None;
                }
                a.id = w;
                i += 1 + n;
            }
            b'.' => {
                let (w, n) = word(&s[i + 1..]);
                if w.is_empty() {
                    return None;
                }
                a.classes.push(w);
                i += 1 + n;
            }
            b'-' if matches!(b.get(i + 1), Some(b' ' | b'}' | b'\t')) => {
                a.classes.push("unnumbered".into());
                i += 1;
            }
            _ => {
                let (k, n) = key(&s[i..]);
                if k.is_empty() || b.get(i + n) != Some(&b'=') {
                    return None;
                }
                i += n + 1;
                let (v, m) = value(&s[i..])?;
                i += m;
                a.kv.push((k, v));
            }
        }
    }
}

fn word(s: &str) -> (String, usize) {
    // an id or a class ends at whitespace or `}`
    let n = s.char_indices().find(|(_, c)| c.is_whitespace() || *c == '}' || *c == '{').map_or(s.len(), |(i, _)| i);
    (s[..n].to_string(), n)
}

fn key(s: &str) -> (String, usize) {
    let n = s
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')))
        .map_or(s.len(), |(i, _)| i);
    (s[..n].to_string(), n)
}

fn value(s: &str) -> Option<(String, usize)> {
    let b = s.as_bytes();
    if let Some(&q) = b.first()
        && (q == b'"' || q == b'\'')
    {
        let mut out = String::new();
        let mut chars = s[1..].char_indices();
        while let Some((i, c)) = chars.next() {
            if c == '\\' {
                if let Some((_, n)) = chars.next() {
                    out.push(n);
                }
            } else if c as u32 == q as u32 {
                return Some((out, i + 2));
            } else {
                out.push(c);
            }
        }
        return None;
    }
    let n = s.char_indices().find(|(_, c)| c.is_whitespace() || *c == '}').map_or(s.len(), |(i, _)| i);
    Some((s[..n].to_string(), n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ids_classes_and_values() {
        let (a, n) = parse("{#x .c k=v t=\"a b\" -} rest").unwrap();
        assert_eq!(a.id, "x");
        assert_eq!(a.classes, vec!["c", "unnumbered"]);
        assert_eq!(a.kv, vec![("k".into(), "v".into()), ("t".into(), "a b".into())]);
        assert_eq!(n, 21);
        assert!(parse("{not attr}").is_none());
    }
}
