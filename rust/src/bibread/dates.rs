//! `date`, `year` + `month` + `day`, `urldate` and friends as CSL dates.

use serde_json::{Map, Value, json};

use super::Refused;

fn refuse<T>(why: &str) -> Result<T, Refused> {
    Err(Refused::new(why))
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

fn digits(s: &str, len: usize) -> Option<u32> {
    if s.len() == len && s.chars().all(|c| c.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

/// One side of a date: YYYY, YYYY-MM or YYYY-MM-DD, with a trailing `~` (circa) or `?`.
fn part(raw: &str, circa: &mut bool) -> Result<Vec<u32>, Refused> {
    let mut s = raw;
    if let Some(r) = s.strip_suffix('~') {
        *circa = true;
        s = r;
    } else if let Some(r) = s.strip_suffix('?') {
        s = r;
    }
    if s.is_empty() {
        return Ok(vec![0]);
    }
    let pieces: Vec<&str> = s.split('-').collect();
    let mut dp = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        let n = digits(p, if i == 0 { 4 } else { 2 });
        match n {
            Some(v) => dp.push(v),
            None => return refuse("date: unusual form"),
        }
    }
    if dp.len() > 3 {
        return refuse("date: unusual form");
    }
    Ok(dp)
}

/// A `date` field: one or more `/`-separated sides.
pub fn iso(raw: &str) -> Result<Value, Refused> {
    let raw = raw.trim();
    let sides: Vec<&str> = raw.split('/').collect();
    if sides.len() > 3 || sides.iter().all(|s| s.is_empty()) {
        return refuse("date: unusual form");
    }
    let mut circa = false;
    let mut parts = Vec::new();
    for s in &sides {
        parts.push(part(s, &mut circa)?);
    }
    let mut m = Map::new();
    if circa {
        m.insert("circa".into(), json!(true));
    }
    m.insert("date-parts".into(), json!(parts));
    Ok(Value::Object(m))
}

/// `year`, `month`, `day` fields.
pub fn ymd(year: &str, month: Option<&str>, day: Option<&str>) -> Result<Value, Refused> {
    let year = year.trim();
    if year.is_empty() {
        return refuse("date: empty year");
    }
    if !year.chars().all(|c| c.is_ascii_digit()) {
        if year.contains(['\\', '{', '}', '~', '$', '%', '"', '#', '&', '\n', '\t'])
            || year.contains("  ")
            || year.contains(['~', '?'])
            || year.contains('/') && year.chars().all(|c| c.is_ascii_digit() || c == '/')
        {
            return refuse("date: unusual year");
        }
        // anything that is not just digits is kept as it is
        if !year.is_ascii() {
            return refuse("date: unusual year");
        }
        return Ok(json!({"date-parts": [], "literal": year}));
    }
    let Ok(y) = year.parse::<u32>() else {
        return refuse("date: unusual year");
    };
    if year.len() > 4 {
        return refuse("date: unusual year");
    }
    let mut dp = vec![y];
    if let Some(m) = month {
        let m = m.trim();
        let low = m.to_ascii_lowercase();
        let mv = if let Some(i) = MONTHS.iter().position(|x| *x == low) {
            Some(i as u32 + 1)
        } else if !m.is_empty() && m.len() <= 2 && m.chars().all(|c| c.is_ascii_digit()) {
            m.parse().ok()
        } else if m.chars().all(|c| c.is_ascii_alphabetic()) && m.len() > 3 {
            // a month spelled out is dropped, with the day
            None
        } else {
            return refuse("date: unusual month");
        };
        if let Some(mv) = mv {
            dp.push(mv);
            if let Some(d) = day {
                let d = d.trim();
                if !d.is_empty() && d.len() <= 2 && d.chars().all(|c| c.is_ascii_digit()) {
                    dp.push(d.parse().unwrap());
                } else {
                    return refuse("date: unusual day");
                }
            }
        }
    }
    Ok(json!({"date-parts": [dp]}))
}
