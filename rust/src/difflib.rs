//! Python's `difflib.unified_diff` and `str.splitlines`, for the commands that show a change.

use std::collections::HashMap;

/// `text.splitlines(keepends=keep)`: every line boundary Python knows, not only `\n`.
pub fn splitlines(text: &str, keep: bool) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if !matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            continue;
        }
        let mut end = i + c.len_utf8();
        if c == '\r' && chars.next_if(|&(_, n)| n == '\n').is_some() {
            end += 1;
        }
        out.push(&text[start..if keep { end } else { i }]);
        start = end;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// (equal, i1, i2, j1, j2)
type Op = (bool, usize, usize, usize, usize);

fn matching_blocks(a: &[&str], b: &[&str]) -> Vec<(usize, usize, usize)> {
    let mut b2j: HashMap<&str, Vec<usize>> = HashMap::new();
    for (j, l) in b.iter().enumerate() {
        b2j.entry(l).or_default().push(j);
    }
    if b.len() >= 200 {
        // difflib's autojunk: lines met too often do not start a match
        let most = b.len() / 100 + 1;
        b2j.retain(|_, at| at.len() <= most);
    }
    let longest = |alo: usize, ahi: usize, blo: usize, bhi: usize| {
        let (mut i0, mut j0, mut size) = (alo, blo, 0);
        let mut last: HashMap<usize, usize> = HashMap::new();
        for (i, line) in a.iter().enumerate().take(ahi).skip(alo) {
            let mut now = HashMap::new();
            for &j in b2j.get(line).into_iter().flatten().filter(|&&j| (blo..bhi).contains(&j)) {
                let k = j.checked_sub(1).and_then(|p| last.get(&p)).copied().unwrap_or(0) + 1;
                now.insert(j, k);
                if k > size {
                    (i0, j0, size) = (i + 1 - k, j + 1 - k, k);
                }
            }
            last = now;
        }
        while i0 > alo && j0 > blo && a[i0 - 1] == b[j0 - 1] {
            (i0, j0, size) = (i0 - 1, j0 - 1, size + 1);
        }
        while i0 + size < ahi && j0 + size < bhi && a[i0 + size] == b[j0 + size] {
            size += 1;
        }
        (i0, j0, size)
    };
    let mut queue = vec![(0, a.len(), 0, b.len())];
    let mut found = Vec::new();
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = longest(alo, ahi, blo, bhi);
        if k > 0 {
            found.push((i, j, k));
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    found.sort_unstable();
    let mut out: Vec<(usize, usize, usize)> = Vec::new();
    for (i, j, k) in found {
        match out.last_mut() {
            Some(l) if l.0 + l.2 == i && l.1 + l.2 == j => l.2 += k,
            _ => out.push((i, j, k)),
        }
    }
    out.push((a.len(), b.len(), 0));
    out
}

/// The changes with `n` lines around them, in groups (`SequenceMatcher.get_grouped_opcodes`).
fn groups(a: &[&str], b: &[&str], n: usize) -> Vec<Vec<Op>> {
    let mut codes: Vec<Op> = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (ai, bj, size) in matching_blocks(a, b) {
        if i < ai || j < bj {
            codes.push((false, i, ai, j, bj));
        }
        (i, j) = (ai + size, bj + size);
        if size > 0 {
            codes.push((true, ai, i, bj, j));
        }
    }
    if let Some(c) = codes.first_mut().filter(|c| c.0) {
        *c = (true, c.1.max(c.2.saturating_sub(n)), c.2, c.3.max(c.4.saturating_sub(n)), c.4);
    }
    if let Some(c) = codes.last_mut().filter(|c| c.0) {
        *c = (true, c.1, c.2.min(c.1 + n), c.3, c.4.min(c.3 + n));
    }
    let mut out = Vec::new();
    let mut group: Vec<Op> = Vec::new();
    for (equal, mut i1, i2, mut j1, j2) in codes {
        if equal && i2 - i1 > 2 * n {
            group.push((true, i1, i2.min(i1 + n), j1, j2.min(j1 + n)));
            out.push(std::mem::take(&mut group));
            (i1, j1) = (i1.max(i2.saturating_sub(n)), j1.max(j2.saturating_sub(n)));
        }
        group.push((equal, i1, i2, j1, j2));
    }
    out.push(group);
    out.retain(|g| !g.is_empty() && !(g.len() == 1 && g[0].0));
    out
}

fn range(start: usize, stop: usize) -> String {
    match stop - start {
        1 => (start + 1).to_string(),
        0 => format!("{start},0"),
        n => format!("{},{n}", start + 1),
    }
}

/// `difflib.unified_diff(a, b, from, to, lineterm=end, n=n)`.
pub fn unified_diff(a: &[&str], b: &[&str], from: &str, to: &str, end: &str, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    for g in groups(a, b, n) {
        if out.is_empty() {
            out.push(format!("--- {from}{end}"));
            out.push(format!("+++ {to}{end}"));
        }
        let (first, last) = (g[0], g[g.len() - 1]);
        out.push(format!("@@ -{} +{} @@{end}", range(first.1, last.2), range(first.3, last.4)));
        for (equal, i1, i2, j1, j2) in g {
            if equal {
                out.extend(a[i1..i2].iter().map(|l| format!(" {l}")));
                continue;
            }
            out.extend(a[i1..i2].iter().map(|l| format!("-{l}")));
            out.extend(b[j1..j2].iter().map(|l| format!("+{l}")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_as_python_splits_them() {
        assert_eq!(splitlines("a\r\nb\u{2028}c\n\nd", true), ["a\r\n", "b\u{2028}", "c\n", "\n", "d"]);
        assert_eq!(splitlines("a\r\nb\u{2028}c\n\n", false), ["a", "b", "c", ""]);
        assert!(splitlines("", true).is_empty());
    }

    /// Recorded from Python 3.12: a change among lines that repeat, long enough for autojunk.
    #[test]
    fn a_long_file_with_repeated_lines() {
        let a: Vec<String> = (0..240).map(|i| if i % 3 == 0 { "x".into() } else { i.to_string() }).collect();
        let mut b = a.clone();
        b.insert(100, "x".into());
        b[200] = "new".into();
        b.remove(3);
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let b: Vec<&str> = b.iter().map(String::as_str).collect();
        assert_eq!(
            unified_diff(&a, &b, "p", "q", "", 1).join("|"),
            "--- p|+++ q|@@ -3,3 +3,2 @@| 2|-x| 4|@@ -100,2 +99,3 @@| x|+x| 100|@@ -199,3 +199,3 @@| x|-199|+new| 200"
        );
        assert!(unified_diff(&a, &a, "p", "q", "", 1).is_empty());
        assert_eq!(unified_diff(&[], &["n"], "p", "q", "\n", 3), ["--- p\n", "+++ q\n", "@@ -0,0 +1 @@\n", "+n"]);
    }
}
