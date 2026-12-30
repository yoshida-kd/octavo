//! Poster backend (`typst-poster`): sizes, grid, cells, placement, and `#let octavo = (...)`.
//! Matches `octavo/backends/typst_poster.py` and shares the size/grid/rows parser with `config`.

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::build::{BuildRefused, relpath, tr_text};
use crate::config;
use crate::prepare::crossref::attr_value;
use crate::prepare::deck::font_expr;
use crate::prepare::md;
use crate::prepare::preprocess::{content_escape, py_str, py_strip, py_truthy, typst_string};
use crate::prepare::values::format_py_float;
use crate::qr;

static CUSTOM_SIZE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(\d+(?:\.\d+)?)\s*x\s*(\d+(?:\.\d+)?)\s*(mm|cm|in)\z").unwrap());
static GRID_SPLIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[x×,]\s*").unwrap());
static RATIO_NUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\d+(?:\.\d+)?\z").unwrap());
static ROWS_SPLIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s,]+").unwrap());
static CELL_SPLIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[,x]\s*").unwrap());
static HEADING_LEVEL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,6})[ \t]+\S").unwrap());
static CELL_HEADING_RES: LazyLock<[Regex; 6]> = LazyLock::new(|| {
    std::array::from_fn(|idx| {
        let top = idx + 1;
        Regex::new(&format!(
            r"^#{{{top}}}[ \t]+(?P<title>.*?)[ \t]*(?:\{{(?P<attr>[^}}]*)\}})?[ \t]*$"
        ))
        .unwrap()
    })
});
static LINE_MARK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`/\*ol?:\d+\*/`\{=typst\}").unwrap());

/// Validated paper size, grid dimensions, and row height ratios for a poster.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PosterLayout {
    pub paper: (f64, f64),
    pub grid: (usize, usize),
    pub rows: Vec<f64>,
}

/// Paper dimensions `(width, height)` in mm (`typst_poster.paper_mm`).
pub(crate) fn paper_mm(size: &str, orientation: &str) -> Option<(f64, f64)> {
    if orientation != "portrait" && orientation != "landscape" {
        return None;
    }
    let s = py_strip(size).to_lowercase();
    let (w, h) = match s.as_str() {
        "a0" => (841.0, 1189.0),
        "a1" => (594.0, 841.0),
        "a2" => (420.0, 594.0),
        "b0" => (1030.0, 1456.0),
        "b1" => (728.0, 1030.0),
        _ => {
            let caps = CUSTOM_SIZE_RE.captures(&s)?;
            let k = match &caps[3] {
                "mm" => 1.0,
                "cm" => 10.0,
                "in" => 25.4,
                _ => return None,
            };
            let a: f64 = caps[1].parse().ok()?;
            let b: f64 = caps[2].parse().ok()?;
            let (w, h) = (a * k, b * k);
            if !w.is_finite() || !h.is_finite() {
                return None;
            }
            (w, h)
        }
    };
    if orientation == "landscape" {
        Some((w.max(h), w.min(h)))
    } else {
        Some((w.min(h), w.max(h)))
    }
}

fn parse_pos_usize(s: &str) -> Option<usize> {
    let s = py_strip(s);
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<usize>().ok().filter(|&n| n > 0)
}

/// Grid dimensions `(columns, rows)` from `"2x3"` or `[2, 3]` (`typst_poster.grid_shape`).
pub(crate) fn grid_shape(value: &Value) -> Option<(usize, usize)> {
    let parts: Vec<usize> = match value {
        Value::String(s) => GRID_SPLIT_RE
            .split(py_strip(s))
            .map(parse_pos_usize)
            .collect::<Option<_>>()?,
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => parse_pos_usize(s),
                Value::Number(n) => n.as_u64().filter(|&n| n > 0).map(|n| n as usize),
                _ => None,
            })
            .collect::<Option<_>>()?,
        _ => return None,
    };
    if parts.len() == 2 {
        Some((parts[0], parts[1]))
    } else {
        None
    }
}

fn parse_ratio_str(s: &str) -> Option<f64> {
    let s = py_strip(s);
    let s = s.strip_suffix("fr").unwrap_or(s);
    if !RATIO_NUM_RE.is_match(s) {
        return None;
    }
    s.parse::<f64>().ok().filter(|&x| x > 0.0 && x.is_finite())
}

/// Row height ratios for `rows` rows (`typst_poster.row_ratios`).
pub(crate) fn row_ratios(value: Option<&Value>, rows: usize) -> Option<Vec<f64>> {
    let out: Vec<f64> = match value {
        None | Some(Value::Null) => return Some(vec![1.0; rows]),
        Some(Value::String(s)) if s.is_empty() => return Some(vec![1.0; rows]),
        Some(Value::Array(a)) if a.is_empty() => return Some(vec![1.0; rows]),
        Some(Value::String(s)) => ROWS_SPLIT_RE
            .split(py_strip(s))
            .map(parse_ratio_str)
            .collect::<Option<_>>()?,
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => parse_ratio_str(s),
                Value::Number(n) => n.as_f64().filter(|&v| v > 0.0 && v.is_finite()),
                _ => None,
            })
            .collect::<Option<_>>()?,
        _ => return None,
    };
    (out.len() == rows).then_some(out)
}

/// Parse and validate all poster settings from a config map (`config.py` + `prepare`).
pub(crate) fn from_config(v: &Map<String, Value>) -> Option<PosterLayout> {
    let orientation = v.get("poster_orientation").and_then(Value::as_str)?;
    let size = v.get("poster_size").and_then(Value::as_str)?;
    let paper = paper_mm(size, orientation)?;
    let grid = grid_shape(v.get("poster_grid")?)?;
    let rows = row_ratios(v.get("poster_rows"), grid.1)?;
    let font_ok = match v.get("poster_font") {
        None | Some(Value::Null | Value::String(_)) => true,
        Some(Value::Array(a)) => a.iter().all(Value::is_string),
        _ => false,
    };
    font_ok.then_some(PosterLayout { paper, grid, rows })
}

// ---------------------------------------------------------------- cells and placement

/// One poster grid cell (`typst_poster.poster_cells`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cell {
    pub name: String,
    pub span: usize,
    pub rows: usize,
    pub at: Option<(usize, usize)>,
    pub text: String,
}

fn strip_line_marks(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains("/*o") {
        return std::borrow::Cow::Borrowed(s);
    }
    LINE_MARK_RE.replace_all(s, "")
}

/// Split preprocessed Markdown into top-level heading cells (`typst_poster.poster_cells`).
pub(crate) fn poster_cells(body: &str) -> Vec<Cell> {
    let lines: Vec<&str> = body.split('\n').collect();
    let mut masked: Vec<&str> = Vec::with_capacity(lines.len());
    let mut fence: Option<&str> = None;
    for &line in &lines {
        if let Some(f) = md::FENCE_LINE.captures(line) {
            let mk = f.get(1).map_or("", |m| m.as_str());
            fence = match fence {
                Some(open) if open == mk => None,
                Some(open) => Some(open),
                None => Some(mk),
            };
            masked.push("");
        } else {
            masked.push(if fence.is_some() { "" } else { line });
        }
    }

    let top = masked
        .iter()
        .filter_map(|l| HEADING_LEVEL_RE.captures(l).map(|c| c[1].len()))
        .min()
        .unwrap_or(1);
    let heading_re = &CELL_HEADING_RES[top - 1];

    struct RawCell<'a> {
        name: String,
        span: usize,
        rows: usize,
        at: Option<(usize, usize)>,
        lines: Vec<&'a str>,
    }

    let mut raw_cells: Vec<RawCell<'_>> = Vec::new();
    for (i, &line) in lines.iter().enumerate() {
        if let Some(m) = heading_re.captures(masked[i]) {
            let attr = m.name("attr").map_or("", |a| a.as_str());
            let title_raw = m.name("title").map_or("", |t| t.as_str());
            // Strip internal error-map marks so `octavo-cell(name: ...)` matches unmarked output.
            let name = crate::linemap::strip_inline_marks(title_raw).into_owned();
            let mut span = 1usize;
            let mut rows = 1usize;
            if let Some(v) = attr_value(attr, "span")
                && let Some(n) = parse_pos_usize(&v)
            {
                span = n;
            }
            if let Some(v) = attr_value(attr, "rows")
                && let Some(n) = parse_pos_usize(&v)
            {
                rows = n;
            }
            let mut at = None;
            if let Some(v) = attr_value(attr, "cell") {
                let parts: Vec<&str> = CELL_SPLIT_RE.split(py_strip(&v)).collect();
                if parts.len() == 2
                    && let (Some(c), Some(r)) = (parse_pos_usize(parts[0]), parse_pos_usize(parts[1]))
                {
                    at = Some((c, r));
                }
            }
            raw_cells.push(RawCell {
                name,
                span,
                rows,
                at,
                lines: vec![line],
            });
        } else if let Some(cur) = raw_cells.last_mut() {
            cur.lines.push(line);
        } else if !py_strip(&strip_line_marks(line)).is_empty() {
            raw_cells.push(RawCell {
                name: String::new(),
                span: 1,
                rows: 1,
                at: None,
                lines: vec![line],
            });
        }
    }

    raw_cells
        .into_iter()
        .map(|c| Cell {
            name: c.name,
            span: c.span,
            rows: c.rows,
            at: c.at,
            text: c.lines.join("\n").trim_matches('\n').to_string(),
        })
        .filter(|c| {
            !c.name.is_empty() || !py_strip(&md::strip_comments(&strip_line_marks(&c.text))).is_empty()
        })
        .collect()
}

/// Assign 1-based `(col, row)` positions to every cell (`typst_poster.place_cells`).
pub(crate) fn place_cells(cells: &mut [Cell], cols: usize, rows: usize) -> Result<(), String> {
    let mut used = vec![vec![false; cols]; rows];

    let fits = |used: &[Vec<bool>], x: usize, y: usize, span: usize, rspan: usize| -> bool {
        let Some(x_end) = x.checked_add(span) else {
            return false;
        };
        let Some(y_end) = y.checked_add(rspan) else {
            return false;
        };
        if x_end > cols || y_end > rows {
            return false;
        }
        for row in &used[y..y_end] {
            if row[x..x_end].iter().any(|&u| u) {
                return false;
            }
        }
        true
    };

    let take = |used: &mut [Vec<bool>], x: usize, y: usize, c: &mut Cell| {
        for row in &mut used[y..y + c.rows] {
            row[x..x + c.span].fill(true);
        }
        c.at = Some((x + 1, y + 1));
    };

    // Place explicitly pinned cells (`cell=`) first.
    for c in cells.iter_mut() {
        let Some((cx, cy)) = c.at else {
            continue;
        };
        if cx == 0 || cy == 0 || !fits(&used, cx - 1, cy - 1, c.span, c.rows) {
            let name = if c.name.is_empty() { "-" } else { c.name.as_str() };
            return Err(tr_text(
                "the cell {name} does not fit at {at} in the {cols}×{rows} grid (it is outside the grid or on top of another cell)",
                &[
                    ("name", json!(name)),
                    ("at", json!(format!("{cx},{cy}"))),
                    ("cols", json!(cols)),
                    ("rows", json!(rows)),
                ],
            ));
        }
        take(&mut used, cx - 1, cy - 1, c);
    }

    // Place remaining cells left-to-right, top-to-bottom in the first open slot.
    for c in cells.iter_mut().filter(|c| c.at.is_none()) {
        let mut spot = None;
        'search: for y in 0..rows {
            for x in 0..cols {
                if fits(&used, x, y, c.span, c.rows) {
                    spot = Some((x, y));
                    break 'search;
                }
            }
        }
        let Some((x, y)) = spot else {
            let name = if c.name.is_empty() { "-" } else { c.name.as_str() };
            return Err(tr_text(
                "the cell {name} has no room left in the {cols}×{rows} grid — make the grid bigger (poster_grid) or join fewer cells",
                &[
                    ("name", json!(name)),
                    ("cols", json!(cols)),
                    ("rows", json!(rows)),
                ],
            ));
        };
        take(&mut used, x, y, c);
    }

    Ok(())
}

/// Wrap preprocessed Markdown into `#octavo-poster(octavo-cell(...)[...], ...)`
/// (`TypstPosterBackend.final_markdown`). Returns `(markdown, cell_count)`.
pub(crate) fn final_markdown(body: &str, grid: (usize, usize)) -> Result<(String, usize), String> {
    let (head, rest) = match md::front_matter_end(body) {
        Some(end) => (&body[..end], &body[end..]),
        None => ("", body),
    };
    let mut cells = poster_cells(rest);
    place_cells(&mut cells, grid.0, grid.1)?;

    let mut out: Vec<String> = Vec::with_capacity(cells.len() * 3 + 3);
    out.push(head.trim_end_matches('\n').to_string());
    out.push("```{=typst}\n#octavo-poster(\n```".to_string());
    for c in &cells {
        let at = match c.at {
            Some((x, y)) => format!("({x}, {y})"),
            None => "none".to_string(),
        };
        let open = format!(
            "```{{=typst}}\noctavo-cell(span: {}, rows: {}, at: {at}, name: {})[\n```",
            c.span,
            c.rows,
            typst_string(&c.name),
        );
        out.push(open);
        out.push(c.text.clone());
        out.push("```{=typst}\n],\n```".to_string());
    }
    out.push("```{=typst}\n)\n```".to_string());
    Ok((format!("{}\n", out.join("\n\n")), cells.len()))
}

// ---------------------------------------------------------------- logos, QR, meta block

/// Resolve poster logo paths relative to `out_dir`, formatted as Typst strings.
pub(crate) fn logo_paths(
    meta: &Map<String, Value>,
    drop: &HashSet<&str>,
    src_dir: &Path,
    out_dir: &Path,
) -> Result<Vec<String>, BuildRefused> {
    let raw = meta
        .get("logo")
        .filter(|v| py_truthy(v))
        .or_else(|| meta.get("logos").filter(|v| py_truthy(v)));
    let items: Vec<String> = match raw {
        None => Vec::new(),
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().map(py_str).collect(),
        Some(other) => vec![py_str(other)],
    };
    if drop.contains("logo") {
        return Ok(Vec::new());
    }
    Ok(items
        .into_iter()
        .map(|p| typst_string(&relpath(&src_dir.join(p), out_dir)))
        .collect())
}

/// Build the QR SVG file `(filename, svg_contents)` if `meta["qr"]` is set.
pub(crate) fn qr_svg(
    meta: &Map<String, Value>,
    doc_name: &str,
) -> Result<Option<(String, String)>, BuildRefused> {
    let Some(url) = meta.get("qr").filter(|v| py_truthy(v)) else {
        return Ok(None);
    };
    let svg = qr::svg(&py_str(url), 4).map_err(|_| {
        config::refuse(tr_text("the address or text of qr: is too long for a QR code", &[]));
        BuildRefused("QR text exceeds capacity")
    })?;
    Ok(Some((format!("{doc_name}-qr.svg"), svg)))
}

fn fmt_g(x: f64) -> String {
    format_py_float(x, "g").unwrap_or_else(|()| x.to_string())
}

fn fmt_4f(x: f64) -> String {
    format_py_float(x, ".4f").unwrap_or_else(|()| format!("{x:.4}"))
}

/// Format an overflow distance in mm as Python's `f'{over:.0f}'` (banker's rounding).
pub(crate) fn format_overflow_mm(over: f64) -> String {
    format_py_float(over, ".0f").unwrap_or_else(|()| format!("{over:.0}"))
}

/// `#let octavo = (...)` block for `templates/poster/typst-poster.typ`
/// (`TypstPosterBackend.meta_block`).
pub(crate) fn meta_block(req: &Value) -> String {
    let cfg = &req["cfg"];
    let ctx = &req["ctx"];
    let poster = &req["poster"];
    let lang = ctx["lang"].as_str().unwrap_or("");
    let anonymous = ctx["anonymous"].as_bool().unwrap_or(false);
    let drop: Vec<&str> = if anonymous {
        cfg["anonymous_drop_meta"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let sep = if lang == "ja" { "、" } else { ", " };

    let content = |keys: &[&str]| -> String {
        for &k in keys {
            if drop.contains(&k) {
                continue;
            }
            let Some(v) = ctx["meta"].get(k) else {
                continue;
            };
            let text = match v {
                Value::Null => None,
                Value::Array(a) => Some(a.iter().map(py_str).collect::<Vec<_>>().join(sep)),
                other => Some(py_str(other)),
            };
            if let Some(t) = text
                && !t.is_empty()
            {
                return format!("[{}]", content_escape(&t));
            }
        }
        "none".to_string()
    };

    let logos: String = poster["logos"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|p| format!("{p}, "))
                .collect()
        })
        .unwrap_or_default();
    let qr_path = poster["qr"].as_str().unwrap_or("none");
    let w = poster["width"].as_f64().unwrap_or(841.0);
    let h = poster["height"].as_f64().unwrap_or(1189.0);
    let cols = poster["columns"].as_u64().unwrap_or(2);
    let rows_str: String = poster["rows"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_f64)
                .map(|r| format!("{}fr, ", fmt_g(r)))
                .collect()
        })
        .unwrap_or_default();
    let accent = cfg["slides_accent"]
        .as_str()
        .map_or_else(|| "none".to_string(), |s| format!("rgb(\"{s}\")"));
    let font = font_expr(lang, &req["fonts"]["sans"], &cfg["poster_font"]);

    let fields = [
        format!("  title: {}", content(&["title"])),
        format!("  subtitle: {}", content(&["subtitle"])),
        format!("  author: {}", content(&["author"])),
        format!("  institute: {}", content(&["institute", "affiliation"])),
        format!("  event: {}", content(&["event"])),
        format!("  date: {}", content(&["date"])),
        format!("  logos: ({logos})"),
        format!("  qr: {qr_path}"),
        format!("  qr-label: {}", content(&["qr_label"])),
        format!("  width: {}", fmt_g(w)),
        format!("  height: {}", fmt_g(h)),
        format!("  scale: {}", fmt_4f(w.min(h) / 841.0)),
        format!("  columns: {cols}"),
        format!("  rows: ({rows_str})"),
        format!("  accent: {accent}"),
        format!("  lang: \"{lang}\""),
        format!("  font: {font}"),
    ];
    format!("#let octavo = (\n{},\n)\n", fields.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_float_formatting_and_bankers_rounding() {
        assert_eq!(fmt_g(841.0), "841");
        assert_eq!(fmt_g(594.5), "594.5");
        assert_eq!(fmt_g(1.0), "1");
        assert_eq!(fmt_g(2.5), "2.5");
        assert_eq!(fmt_g(1_000_000.0), "1e+06");
        assert_eq!(fmt_4f(1.0), "1.0000");
        assert_eq!(fmt_4f(420.0 / 841.0), "0.4994");
        assert_eq!(fmt_4f(762.0 / 841.0), "0.9061");
        // Banker's rounding (ties to even) for overflow mm.
        assert_eq!(format_overflow_mm(0.5), "0");
        assert_eq!(format_overflow_mm(1.5), "2");
        assert_eq!(format_overflow_mm(2.5), "2");
        assert_eq!(format_overflow_mm(3.5), "4");
        assert_eq!(format_overflow_mm(12.4), "12");
        assert_eq!(format_overflow_mm(12.6), "13");
    }

    #[test]
    fn paper_grid_and_rows_parsing() {
        assert_eq!(paper_mm("a0", "portrait"), Some((841.0, 1189.0)));
        assert_eq!(paper_mm("a0", "landscape"), Some((1189.0, 841.0)));
        assert_eq!(paper_mm("a1", "landscape"), Some((841.0, 594.0)));
        assert_eq!(paper_mm("b0", "portrait"), Some((1030.0, 1456.0)));
        assert_eq!(paper_mm(" 594.5 x 420 mm ", "portrait"), Some((420.0, 594.5)));
        assert_eq!(paper_mm("40x30in", "portrait"), Some((762.0, 1016.0)));
        assert_eq!(paper_mm("48x36in", "landscape"), Some((48.0 * 25.4, 36.0 * 25.4)));
        assert_eq!(paper_mm("a5", "portrait"), None);
        assert_eq!(paper_mm("a9", "portrait"), None);
        assert_eq!(paper_mm("big", "portrait"), None);
        assert_eq!(paper_mm("a0", "wide"), None);

        assert_eq!(grid_shape(&json!("2x3")), Some((2, 3)));
        assert_eq!(grid_shape(&json!("3x2")), Some((3, 2)));
        assert_eq!(grid_shape(&json!("3 × 2")), Some((3, 2)));
        assert_eq!(grid_shape(&json!([1, 2])), Some((1, 2)));
        assert_eq!(grid_shape(&json!(["2", "3"])), Some((2, 3)));
        assert_eq!(grid_shape(&json!([2.0, 3])), None);
        assert_eq!(grid_shape(&json!("2x0")), None);

        assert_eq!(row_ratios(None, 3), Some(vec![1.0, 1.0, 1.0]));
        assert_eq!(row_ratios(Some(&json!("1, 2.5fr")), 2), Some(vec![1.0, 2.5]));
        assert_eq!(row_ratios(Some(&json!(["2", "1"])), 2), Some(vec![2.0, 1.0]));
        assert_eq!(row_ratios(Some(&json!([1, 2, 1])), 3), Some(vec![1.0, 2.0, 1.0]));
        assert_eq!(row_ratios(Some(&json!([1, 0, 1])), 3), None);
        assert_eq!(row_ratios(Some(&json!([1, 2])), 3), None);
    }

    #[test]
    fn cells_and_placement_match_python() {
        let md = "<!-- comment only -->\n\n# A\n\nBody.\n\n```python\n# not a cell\n```\n\n# B {rows=2}\n\n# C {cell=\"1x3\" span=2}\n";
        let mut cells = poster_cells(md);
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[0].name, "A");
        assert_eq!(cells[1].rows, 2);
        assert_eq!(cells[2].at, Some((1, 3)));
        assert_eq!(cells[2].span, 2);
        place_cells(&mut cells, 2, 3).expect("should fit");
        assert_eq!(cells[0].at, Some((1, 1)));
        assert_eq!(cells[1].at, Some((2, 1)));
        assert_eq!(cells[2].at, Some((1, 3)));

        let md2 = "<!-- a note -->\n\n# A\n\na\n\n# B\n\n# C {span=2}\n\n# D {cell=\"1,3\"}\n\n# E\n\n```\n# not a cell\n```\n";
        let mut cells2 = poster_cells(md2);
        let names: Vec<&str> = cells2.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["A", "B", "C", "D", "E"]);
        place_cells(&mut cells2, 2, 3).expect("grid fits");
        let placed: Vec<(&str, Option<(usize, usize)>)> =
            cells2.iter().map(|c| (c.name.as_str(), c.at)).collect();
        assert_eq!(
            placed,
            vec![
                ("A", Some((1, 1))),
                ("B", Some((2, 1))),
                ("C", Some((1, 2))),
                ("D", Some((1, 3))),
                ("E", Some((2, 3))),
            ]
        );
        let mut wide = poster_cells("# A {span=3}\n");
        let err = place_cells(&mut wide, 2, 3).unwrap_err();
        assert!(err.contains('A'), "unexpected error: {err}");
    }

    #[test]
    fn preview_mark_alone_before_heading_does_not_create_cell() {
        let md = "`/*o:5*/`{=typst}\n\n# A\n\nBody.\n";
        let cells = poster_cells(md);
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].name, "A");
    }
}
