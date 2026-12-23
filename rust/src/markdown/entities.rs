//! Character references (`&amp;`, `&#8212;`, `&#x2014;`): the names are HTML's own list
//! (`entities.txt`, from Python's `html.entities.html5`; pandoc reads the same).

use std::collections::HashMap;
use std::sync::LazyLock;

static NAMES: LazyLock<HashMap<&'static str, String>> = LazyLock::new(|| {
    include_str!("entities.txt")
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let name = w.next()?;
            let text = w.filter_map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32)).collect();
            Some((name, text))
        })
        .collect()
});

/// The character reference at the start of `c` (`c[0]` is `&`): its text and its length.
pub fn at(c: &[char]) -> Option<(String, usize)> {
    let end = c.iter().take(40).position(|&x| x == ';')?;
    let name: String = c[1..end].iter().collect();
    let text = match name.strip_prefix('#') {
        Some(num) => {
            let (digits, radix) = match num.strip_prefix(['x', 'X']) {
                Some(hex) => (hex, 16),
                None => (num, 10),
            };
            if digits.is_empty() || !digits.chars().all(|d| d.is_digit(radix)) {
                return None;
            }
            let code = u32::from_str_radix(digits, radix).unwrap_or(0);
            char::from_u32(code).filter(|&x| x != '\0').unwrap_or('\u{FFFD}').to_string()
        }
        None => NAMES.get(name.as_str())?.clone(),
    };
    Some((text, end + 1))
}

/// `s` with its character references read (a link's address and title).
pub fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] == '&'
            && let Some((text, n)) = at(&c[i..])
        {
            out.push_str(&text);
            i += n;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}
