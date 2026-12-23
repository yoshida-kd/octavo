//! Python's `difflib`: `SequenceMatcher`, `unified_diff` and `get_close_matches`.

use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tag {
    Equal,
    Replace,
    Delete,
    Insert,
}

/// What to do with `a[i1..i2]` to get `b[j1..j2]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Op {
    pub tag: Tag,
    pub i1: usize,
    pub i2: usize,
    pub j1: usize,
    pub j2: usize,
}

struct Matcher<'a, T> {
    a: &'a [T],
    b: &'a [T],
    b2j: HashMap<&'a T, Vec<usize>>,
}

impl<'a, T: Eq + Hash> Matcher<'a, T> {
    /// `autojunk`: what stands in more than 1 % of a `b` of 200 or more begins no match.
    fn new(a: &'a [T], b: &'a [T], autojunk: bool) -> Self {
        let mut b2j: HashMap<&T, Vec<usize>> = HashMap::new();
        for (i, x) in b.iter().enumerate() {
            b2j.entry(x).or_default().push(i);
        }
        if autojunk && b.len() >= 200 {
            let most = b.len() / 100 + 1;
            b2j.retain(|_, at| at.len() <= most);
        }
        Matcher { a, b, b2j }
    }

    fn longest(&self, alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
        let (mut i0, mut j0, mut size) = (alo, blo, 0);
        let mut before: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut now = HashMap::new();
            for &j in self.b2j.get(&self.a[i]).map_or(&[][..], Vec::as_slice) {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                let k = 1 + if j > 0 { before.get(&(j - 1)).copied().unwrap_or(0) } else { 0 };
                now.insert(j, k);
                if k > size {
                    (i0, j0, size) = (i + 1 - k, j + 1 - k, k);
                }
            }
            before = now;
        }
        while i0 > alo && j0 > blo && self.a[i0 - 1] == self.b[j0 - 1] {
            (i0, j0, size) = (i0 - 1, j0 - 1, size + 1);
        }
        while i0 + size < ahi && j0 + size < bhi && self.a[i0 + size] == self.b[j0 + size] {
            size += 1;
        }
        (i0, j0, size)
    }

    fn blocks(&self) -> Vec<(usize, usize, usize)> {
        let mut todo = vec![(0, self.a.len(), 0, self.b.len())];
        let mut found = Vec::new();
        while let Some((alo, ahi, blo, bhi)) = todo.pop() {
            let (i, j, k) = self.longest(alo, ahi, blo, bhi);
            if k == 0 {
                continue;
            }
            found.push((i, j, k));
            if alo < i && blo < j {
                todo.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                todo.push((i + k, ahi, j + k, bhi));
            }
        }
        found.sort_unstable();
        let mut out: Vec<(usize, usize, usize)> = Vec::new();
        for (i, j, k) in found {
            match out.last_mut() {
                Some(last) if last.0 + last.2 == i && last.1 + last.2 == j => last.2 += k,
                _ => out.push((i, j, k)),
            }
        }
        out.push((self.a.len(), self.b.len(), 0));
        out
    }
}

pub(crate) fn opcodes<T: Eq + Hash>(a: &[T], b: &[T], autojunk: bool) -> Vec<Op> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    for (ai, bj, size) in Matcher::new(a, b, autojunk).blocks() {
        let tag = match (i < ai, j < bj) {
            (true, true) => Some(Tag::Replace),
            (true, false) => Some(Tag::Delete),
            (false, true) => Some(Tag::Insert),
            (false, false) => None,
        };
        if let Some(tag) = tag {
            out.push(Op { tag, i1: i, i2: ai, j1: j, j2: bj });
        }
        (i, j) = (ai + size, bj + size);
        if size > 0 {
            out.push(Op { tag: Tag::Equal, i1: ai, i2: i, j1: bj, j2: j });
        }
    }
    out
}

fn range(start: usize, stop: usize) -> String {
    match stop - start {
        1 => (start + 1).to_string(),
        0 => format!("{start},0"),
        n => format!("{},{n}", start + 1),
    }
}

/// `unified_diff(a, b, from, to, lineterm='', n=0)`: the lines of the diff, none when nothing changed.
pub(crate) fn unified_diff(a: &[&str], b: &[&str], from: &str, to: &str) -> Vec<String> {
    let mut out = Vec::new();
    // without lines around a change, every change is a hunk of its own
    for op in opcodes(a, b, true).into_iter().filter(|op| op.tag != Tag::Equal) {
        if out.is_empty() {
            out.push(format!("--- {from}"));
            out.push(format!("+++ {to}"));
        }
        out.push(format!("@@ -{} +{} @@", range(op.i1, op.i2), range(op.j1, op.j2)));
        out.extend(a[op.i1..op.i2].iter().map(|l| format!("-{l}")));
        out.extend(b[op.j1..op.j2].iter().map(|l| format!("+{l}")));
    }
    out
}

fn ratio(matches: usize, length: usize) -> f64 {
    if length > 0 { 2.0 * matches as f64 / length as f64 } else { 1.0 }
}

/// `get_close_matches(word, names, n, cutoff)`: the best first.
pub(crate) fn close_matches(word: &str, names: &[String], n: usize, cutoff: f64) -> Vec<String> {
    let b: Vec<char> = word.chars().collect();
    let mut found: Vec<(f64, &String)> = Vec::new();
    for name in names {
        let a: Vec<char> = name.chars().collect();
        let both = a.len() + b.len();
        // quick_ratio is an upper bound of ratio: leaving it out changes nothing but the time
        if ratio(a.len().min(b.len()), both) < cutoff {
            continue;
        }
        let r = ratio(Matcher::new(&a, &b, true).blocks().iter().map(|m| m.2).sum(), both);
        if r >= cutoff {
            found.push((r, name));
        }
    }
    found.sort_by(|x, y| y.0.total_cmp(&x.0).then_with(|| y.1.cmp(x.1)));
    found.into_iter().take(n).map(|(_, name)| name.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_is_written_as_python_writes_it() {
        let d = unified_diff(&["a", "b", "c", "d"], &["a", "x", "y", "c", "d", "e"], "f", "f (fmt)");
        assert_eq!(d, ["--- f", "+++ f (fmt)", "@@ -2 +2,2 @@", "-b", "+x", "+y", "@@ -4,0 +6 @@", "+e"]);
        assert!(unified_diff(&["a"], &["a"], "f", "g").is_empty());
    }

    #[test]
    fn near_names_come_best_first() {
        let names = ["appel", "ape", "apple", "peach", "puppy"].map(str::to_string);
        assert_eq!(close_matches("appel", &names, 2, 0.6), ["appel", "apple"]);
    }
}
