//! The Markdown preprocessing Octavo does before conversion (ported from `octavo/md.py`,
//! `values.py`, `crossref.py`, `theorems.py`): the same text out for the same text in.
//!
//! Each function keeps its Python name and behaviour; the Python ones stay the reference.
//! Strings are handled as Python does (positions count characters, `\s` and `\w` are Unicode).
//! Checked against calls recorded from the Python suite and a real lecture
//! (`tools/rust-compare/record_prepare.py`; `OCTAVO_PREPARE_CASES=<dir> cargo test prepare`).

#![allow(dead_code)]

use serde::{Deserialize, Serialize};

/// What `octavo prepare --probe` prints: the version of the requests `octavo prepare`, `octavo
/// deck` and `octavo slide-cuts` read (`octavo/prepare.py::PROBE`; change both together).
pub const PROBE: &str = "octavo prepare 1";

/// A request for `octavo <name>` answered in a process already running (the preview's
/// `octavo typst-server`, `{"run": name, "request": …}`): the same answer as on stdin.
pub fn run(name: &str, req: &serde_json::Value) -> serde_json::Value {
    match name {
        "prepare" => preprocess::answer(req),
        "deck" => deck::deck(req),
        _ => serde_json::json!({"ok": false, "error": format!("unknown command: {name}")}),
    }
}

/// A regex built from a pattern made at run time (a key, a mark), compiled once per pattern:
/// compiling one costs far more than matching a line, and the same few patterns recur.
pub(crate) fn regex_for(pat: &str) -> std::sync::Arc<regex::Regex> {
    use std::collections::HashMap;
    use std::sync::{Arc, LazyLock, Mutex};
    static CACHE: LazyLock<Mutex<HashMap<String, Arc<regex::Regex>>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let mut cache = CACHE.lock().unwrap();
    if let Some(re) = cache.get(pat) {
        return re.clone();
    }
    let re = Arc::new(regex::Regex::new(pat).unwrap());
    cache.insert(pat.to_string(), re.clone());
    re
}

/// A structured report line: optional tag, English i18n source text, and slot values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Msg {
    pub tag: Option<String>,
    pub text: String,
    pub slots: serde_json::Map<String, serde_json::Value>,
}

impl Msg {
    /// Build a report message from an optional tag, English template, and slot pairs.
    pub fn new(
        tag: Option<&str>,
        text: impl Into<String>,
        slots: impl IntoIterator<Item = (&'static str, serde_json::Value)>,
    ) -> Self {
        let mut map = serde_json::Map::new();
        for (k, v) in slots {
            map.insert(k.to_string(), v);
        }
        Self {
            tag: tag.map(str::to_string),
            text: text.into(),
            slots: map,
        }
    }
}

pub mod md;

#[cfg(test)]
pub mod cases;
pub mod crossref;
pub mod deck;
pub mod pdfpc;
pub mod preprocess;
pub mod tex;
pub mod theorems;
pub mod values;
