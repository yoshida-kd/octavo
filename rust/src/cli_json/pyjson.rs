//! JSON written as Python's `json.dumps` writes it, which the extension and the kept files expect.

use super::*;

/// Serialize a `serde_json::Value` byte-for-byte like Python's
/// `json.dumps(val, ensure_ascii=False)`: `", "` and `": "` separators, non-ASCII UTF-8 kept
/// verbatim, control characters `< 0x20` escaped as `\b`/`\f`/`\n`/`\r`/`\t`/`\u00xx`, and floats
/// formatted like Python's `repr(float)` (`1523.0`, `0.1`, `1e-05`, `1e+16`).
pub fn py_json_dumps(v: &Value) -> String {
    let mut out = String::new();
    write_py_json(&mut out, v);
    out
}

/// JSON as `json.dumps` writes it by default: what is not ASCII as `\uXXXX`.
pub(crate) fn py_json_dumps_ascii(v: &Value) -> String {
    let json = py_json_dumps(v);
    let mut out = String::with_capacity(json.len());
    for ch in json.chars() {
        if ch.is_ascii() {
            out.push(ch);
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out
}

/// Like `py_json_dumps`, matching Python's `json.dumps(val, ensure_ascii=False, indent=1)`.
pub(crate) fn py_json_dumps_indent(v: &Value) -> String {
    py_json_dumps_indent_by(v, 1)
}

/// `json.dumps(val, ensure_ascii=False, indent=step)`.
pub(crate) fn py_json_dumps_indent_by(v: &Value, step: usize) -> String {
    let mut out = String::new();
    write_py_json_indent(&mut out, v, 0, step);
    out
}

pub(super) fn write_py_json_indent(out: &mut String, v: &Value, depth: usize, step: usize) {
    match v {
        Value::Array(arr) if !arr.is_empty() => {
            out.push_str("[\n");
            let child_depth = depth + step;
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                for _ in 0..child_depth {
                    out.push(' ');
                }
                write_py_json_indent(out, item, child_depth, step);
            }
            out.push('\n');
            for _ in 0..depth {
                out.push(' ');
            }
            out.push(']');
        }
        Value::Object(map) if !map.is_empty() => {
            out.push_str("{\n");
            let child_depth = depth + step;
            for (idx, (k, val)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                for _ in 0..child_depth {
                    out.push(' ');
                }
                write_py_json_str(out, k);
                out.push_str(": ");
                write_py_json_indent(out, val, child_depth, step);
            }
            out.push('\n');
            for _ in 0..depth {
                out.push(' ');
            }
            out.push('}');
        }
        other => write_py_json(out, other),
    }
}

pub(super) fn write_py_json(out: &mut String, v: &Value) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                let _ = write!(out, "{i}");
            } else if let Some(u) = n.as_u64() {
                let _ = write!(out, "{u}");
            } else if let Some(f) = n.as_f64() {
                out.push_str(&py_float_str(f));
            } else {
                out.push_str(&n.to_string());
            }
        }
        Value::String(s) => write_py_json_str(out, s),
        Value::Array(arr) => {
            out.push('[');
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                write_py_json(out, item);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (idx, (k, val)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                write_py_json_str(out, k);
                out.push_str(": ");
                write_py_json(out, val);
            }
            out.push('}');
        }
    }
}

pub(super) fn write_py_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
