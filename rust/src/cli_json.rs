//! Native Rust implementation of the read-only `--json` CLI commands that the VS Code extension
//! reads frequently:
//!
//! - `octavo documents [--config PATH] --json`
//! - `octavo config [show] [--doc NAME] [--config PATH] --json`
//! - `octavo values [--unused] [--config PATH] --json`
//! - `octavo analysis [status] [--config PATH] --json`
//! - `octavo checkbib [--list] [--unused] [--config PATH] --json`
//! - `octavo migrate [--config PATH] --json`
//!
//! Ported from `octavo/cli.py` (`cmd_documents`, `cmd_config`, `cmd_values`, `cmd_analysis`,
//! `cmd_checkbib`, `cmd_migrate`, `pending_updates`), `octavo/confedit.py` (`KNOBS`, `SECTIONS`,
//! `show`), `octavo/jaforms.py` (bundled defaults), `octavo/values.py`, `octavo/analysis.py`,
//! `octavo/check.py`, `octavo/bib.py`, `octavo/handoff.py`, `octavo/configmove.py`,
//! `octavo/relocate.py`, `octavo/syntax.py`, `octavo/scaffold.py`, `octavo/rules_known.py`, and
//! `octavo/helpers.py`.
//!
//! Whenever Rust cannot guarantee byte-for-byte parity with Python (config refusal, unknown
//! arguments, `config set`/`unset`, `values --diff`, `analysis run`/`install`/`missing`/`prose`,
//! actual migrations, user template override for `japanese-forms.json`, unreadable/malformed
//! values JSON, etc.), it returns `Err(reason)` and `main.rs` hands the command unchanged to
//! Python.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode};
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::bib;
use crate::build::templates;
use crate::cli_json_known;
use crate::config::{self, Config, Document};
use crate::prepare::crossref;
use crate::prepare::md;
use crate::prepare::preprocess::{is_py_ws, py_strip, py_truthy};
use crate::prepare::values::{self as prep_values, py_float_str};
use crate::values as val_loader;

// ---------------------------------------------------------------- CLI argument parsing

/// A read-only `--json` CLI command that Rust can attempt to answer natively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Documents {
        config: Option<PathBuf>,
    },
    Config {
        config: Option<PathBuf>,
        doc: Option<String>,
    },
    Values {
        config: Option<PathBuf>,
    },
    /// `octavo values` without `--json`, and `octavo check values` (same output): the text report.
    ValuesText {
        config: Option<PathBuf>,
        unused: bool,
    },
    Analysis {
        config: Option<PathBuf>,
    },
    Checkbib {
        config: Option<PathBuf>,
    },
    /// `octavo lint` (or `check lint`) without `--json`: the text report (`lint.rs`).
    LintText {
        config: Option<PathBuf>,
    },
    /// `octavo check [--strict] [--verbose] [--anonymous] [--json] [--config PATH]` (`audit.rs`).
    Check {
        config: Option<PathBuf>,
        strict: bool,
        verbose: bool,
        anonymous: bool,
        json: bool,
    },
    /// `octavo checkbib` (or `check cites`) without `--json`: the text report.
    CheckbibText {
        config: Option<PathBuf>,
        list: bool,
        unused: bool,
    },
    Migrate {
        config: Option<PathBuf>,
    },
}

/// Parse arguments for `documents`, `config` (read-only `show`), `values`, `analysis` (status),
/// `checkbib`, or `migrate` (pending list) when `--json` is requested. Returns `None` for any
/// argument shape that should stay with Python.
pub fn parse_args(args: &[String]) -> Option<Command> {
    let head = args.first()?.as_str();
    let rest = &args[1..];
    match head {
        "documents" => parse_documents(rest),
        "config" => parse_config(rest),
        "values" => parse_values(rest),
        "check" => parse_check(rest),
        "lint" => parse_lint(rest),
        "analysis" => parse_analysis(rest),
        "checkbib" => parse_checkbib(rest),
        "migrate" => parse_migrate(rest),
        _ => None,
    }
}

pub(crate) fn parse_config_flag(args: &[String], i: usize) -> Option<(PathBuf, usize)> {
    let a = args[i].as_str();
    if a == "--config" || a == "-c" {
        let val = args.get(i + 1)?;
        if val.is_empty() || val.starts_with('-') {
            return None;
        }
        Some((PathBuf::from(val), i + 2))
    } else if let Some(val) = a.strip_prefix("--config=") {
        if val.is_empty() {
            return None;
        }
        Some((PathBuf::from(val), i + 1))
    } else if let Some(val) = a.strip_prefix("-c")
        && !val.is_empty()
    {
        Some((PathBuf::from(val), i + 1))
    } else {
        None
    }
}

fn parse_documents(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    json.then_some(Command::Documents { config })
}

fn parse_config(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut doc: Option<String> = None;
    let mut json = false;
    let mut saw_action = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if a == "--doc" {
            let val = args.get(i + 1)?;
            if val.is_empty() || val.starts_with('-') {
                return None;
            }
            doc = Some(val.clone());
            i += 2;
        } else if let Some(val) = a.strip_prefix("--doc=") {
            if val.is_empty() {
                return None;
            }
            doc = Some(val.to_string());
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else if a == "show" && !saw_action {
            saw_action = true;
            i += 1;
        } else {
            return None;
        }
    }
    json.then_some(Command::Config { config, doc })
}

fn parse_values(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut unused = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if a == "--unused" {
            // Does not affect `--json` output.
            unused = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    if json {
        Some(Command::Values { config })
    } else {
        Some(Command::ValuesText { config, unused })
    }
}

/// `octavo lint [--config PATH]` without `--json`.
fn parse_lint(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let (path, next) = parse_config_flag(args, i)?;
        config = Some(path);
        i = next;
    }
    Some(Command::LintText { config })
}

/// `octavo check` (whole-project audit, or `values`/`cites`/`lint` text reports).
fn parse_check(args: &[String]) -> Option<Command> {
    if args.first().map(String::as_str) == Some("lint") {
        return parse_lint(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("cites") {
        let (config, list, unused) = parse_checkbib_text_options(&args[1..])?;
        return Some(Command::CheckbibText { config, list, unused });
    }
    if args.first().map(String::as_str) == Some("values") {
        let mut config: Option<PathBuf> = None;
        let mut unused = false;
        let mut i = 1;
        while i < args.len() {
            let a = args[i].as_str();
            if a == "--unused" {
                unused = true;
                i += 1;
            } else if let Some((path, next)) = parse_config_flag(args, i) {
                config = Some(path);
                i = next;
            } else {
                return None;
            }
        }
        return Some(Command::ValuesText { config, unused });
    }
    // Whole-project `octavo check` (no part); `--json` gives the items, their places and the text.
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut strict = false;
    let mut verbose = false;
    let mut anonymous = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--strict" {
            strict = true;
            i += 1;
        } else if a == "--verbose" || a == "-v" {
            verbose = true;
            i += 1;
        } else if a == "--anonymous" {
            anonymous = true;
            i += 1;
        } else if a == "--json" {
            json = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    Some(Command::Check {
        config,
        strict,
        verbose,
        anonymous,
        json,
    })
}

fn parse_analysis(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut saw_action = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else if a == "status" && !saw_action {
            saw_action = true;
            i += 1;
        } else {
            return None;
        }
    }
    json.then_some(Command::Analysis { config })
}

fn parse_checkbib(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut list = false;
    let mut unused = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if a == "--list" {
            list = true;
            i += 1;
        } else if a == "--unused" {
            unused = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    if json {
        Some(Command::Checkbib { config })
    } else {
        Some(Command::CheckbibText { config, list, unused })
    }
}

/// The options of `check cites` / `checkbib` that the text report takes: `--list`, `--unused`,
/// and the config path.
fn parse_checkbib_text_options(args: &[String]) -> Option<(Option<PathBuf>, bool, bool)> {
    let mut config: Option<PathBuf> = None;
    let mut list = false;
    let mut unused = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--list" {
            list = true;
            i += 1;
        } else if a == "--unused" {
            unused = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    Some((config, list, unused))
}

fn parse_migrate(args: &[String]) -> Option<Command> {
    let mut config: Option<PathBuf> = None;
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--json" {
            json = true;
            i += 1;
        } else if let Some((path, next)) = parse_config_flag(args, i) {
            config = Some(path);
            i = next;
        } else {
            return None;
        }
    }
    json.then_some(Command::Migrate { config })
}

// ---------------------------------------------------------------- Python JSON serializer

/// Serialize a `serde_json::Value` byte-for-byte like Python's
/// `json.dumps(val, ensure_ascii=False)`: `", "` and `": "` separators, non-ASCII UTF-8 kept
/// verbatim, control characters `< 0x20` escaped as `\b`/`\f`/`\n`/`\r`/`\t`/`\u00xx`, and floats
/// formatted like Python's `repr(float)` (`1523.0`, `0.1`, `1e-05`, `1e+16`).
pub fn py_json_dumps(v: &Value) -> String {
    let mut out = String::new();
    write_py_json(&mut out, v);
    out
}

/// Like `py_json_dumps`, matching Python's `json.dumps(val, ensure_ascii=False, indent=1)`.
pub(crate) fn py_json_dumps_indent(v: &Value) -> String {
    let mut out = String::new();
    write_py_json_indent(&mut out, v, 0);
    out
}

fn write_py_json_indent(out: &mut String, v: &Value, depth: usize) {
    match v {
        Value::Array(arr) if !arr.is_empty() => {
            out.push_str("[\n");
            let child_depth = depth + 1;
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                for _ in 0..child_depth {
                    out.push(' ');
                }
                write_py_json_indent(out, item, child_depth);
            }
            out.push('\n');
            for _ in 0..depth {
                out.push(' ');
            }
            out.push(']');
        }
        Value::Object(map) if !map.is_empty() => {
            out.push_str("{\n");
            let child_depth = depth + 1;
            for (idx, (k, val)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                for _ in 0..child_depth {
                    out.push(' ');
                }
                write_py_json_str(out, k);
                out.push_str(": ");
                write_py_json_indent(out, val, child_depth);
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

fn write_py_json(out: &mut String, v: &Value) {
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

fn write_py_json_str(out: &mut String, s: &str) {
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

// ---------------------------------------------------------------- i18n (subset for JSON commands)

const JA_MESSAGES: &[(&str, &str)] = &[
    ("{id} is a dependent style -> fetching its parent {parent}", "{id} は従属スタイル -> 親の {parent} を取得する"),
    ("Documents", "原稿全般"),
    ("Citations", "引用"),
    ("Writing", "書き方"),
    ("AI", "AI"),
    ("Zotero", "Zotero"),
    ("[placeholder]", "[仮の値]"),
    ("p value", "p 値"),
    ("sample size", "標本サイズ"),
    ("percentage", "パーセント"),
    ("decimal in parentheses (a standard error?)", "括弧内の小数（標準誤差？）"),
    ("decimal", "小数"),
    ("{n} {n|place is|places are} still the template (replace {n|it|them} with your own content and delete the octavo:example {n|mark|marks})", "ひな型のままの箇所 {n} 件（自分の内容に置き換えて octavo:example の印ごと消す）"),
    ("{n} nested list {n|item is|items are} out of line (line a nested item up with its parent's text: 2 spaces under \"- \", 3 under \"1. \")", "入れ子の箇条書きで字下げが揃っていないものが {n} 個ある（子の項目は親の本文の桁に揃える: 「- 」の下なら 2 字、「1. 」の下なら 3 字）"),
    ("too shallow to nest (it becomes a separate list)", "字下げが足りず入れ子にならない（別の箇条書きになる）"),
    ("a full-width space in the indent (not read as a list item; use half-width spaces)", "字下げに全角の空白がある（箇条書きにならない。半角の空白にする）"),
    ("a different width from the rest of this file", "この原稿のほかの箇所と字下げの幅が違う"),
    ("{n} ::: {n|block is|blocks are} written so that pandoc or octavo will not read {n|it|them} as meant", "::: の囲み {n} 個が、pandoc か octavo に思ったとおりに読まれない書き方になっている"),
    ("not read as a block — put a blank line before the opening :::", "囲みとして読まれない — 開きの ::: の前に空行を入れる"),
    ("shown in no output — did you mean .{name}?", "どの出力にも出ない — .{name} のことか"),
    ("shown in no output — not a name octavo knows (pdf, slides, word, …)", "どの出力にも出ない — octavo の知らない名前（pdf・slides・word など）"),
    ("{n} {n|line breaks|lines break} in the middle of a sentence (manuscripts are one sentence per line — octavo fmt joins them)", "文の途中で改行している行が {n} 行ある（原稿は1文1行。octavo fmt でつなげる）"),
    ("… and {n} more", "… ほか {n} 行"),
    ("found nothing that looks like a hand-typed result", "原稿に手入力された分析結果らしき数値は見つからなかった"),
    ("{n} {n|looks like a hand-typed number|look like hand-typed numbers} (if {n|it is a result, move it|they are results, move them} to ov_value() in the .qmd)", "手入力された数値らしきもの {n} 件（分析結果なら .qmd の ov_value() に移す）"),
    ("If it is a result:  add ov_value(\"name\", value) to the .qmd and write {{name}} in the text", "分析結果なら:  .qmd に ov_value(\"名前\", 値) を足し、本文を {{名前}} にする"),
    ("If it is not:       add the string to lint_accepted in octavo.toml", "結果でないなら: octavo.toml の lint_accepted にその文字列を足す"),
    ("the bibliography is unreadable or empty: {path}", "書誌が読めない、または空: {path}"),
    ("{n} {n|entry|entries}", "{n} 件"),
    ("{n} {n|citation|citations}", "引用 {n} 件"),
    ("total (without duplicates): {n}", "合計（重複を除く）: {n} 件"),
    ("[note]", "[注意]"),
    ("{n} cited {n|paper was|papers were} checked by Priorwork only against the abstract or not at all — read {n|it|them} before leaning on {n|it|them}:", "引いている論文のうち {n} 件は、Priorwork が要旨でしか（または、まったく）確かめていない — 強く頼る前に読む:"),
    ("{n} {n|paper is|papers are} not in the .bib yet: add {n|it|them} to Zotero, octavo bib pull, then octavo priorwork resolve", ".bib にまだ無い論文が {n} 件: Zotero に入れ、octavo bib pull のあと octavo priorwork resolve"),
    ("[fatal]", "[致命的]"),
    ("{n} {n|key is|keys are} not in the .bib — {n|it typesets|they typeset} as ??", ".bib にないキー {n} 件 — 組版で ?? になる"),
    ("did you mean: {key}", "もしかして: {key}"),
    ("octavo bib tidy looks for them in Zotero and adds them to the main collection", "octavo bib tidy で Zotero から探し、メインのコレクションに追加できる"),
    ("[careful]", "[要注意]"),
    ("{n} {n|pair looks|pairs look} like the same reference twice", "同じ文献が二重に入っていそう {n} 組"),
    ("[bib flaws]", "[書誌の不備]"),
    ("{n} — fix {n|it|them} in Zotero and export again", "{n} 件 — Zotero 側で直してエクスポートし直す"),
    ("[accepted]", "[許容済み]"),
    ("{n} — listed in bib_accepted as not worth fixing", "{n} 件 — bib_accepted で直さないと決めたもの"),
    ("[unused]", "[未使用]"),
    ("{n} {n|is|are} in the .bib but never cited ({n|it does|they do} not reach the output)", ".bib にあって引いていないもの {n} 件（残っていても組版には出ない）"),
    ("References cited:", "引用している文献:"),
    ("nothing wrong", "問題なし"),
    ("{n} to deal with", "要対応 {n} 件"),
    (
        "{files} {n|is|are} still the starter values octavo wrote.",
        "{files} は octavo が置いた仮の値のまま。",
    ),
    (
        "Building now would put fake numbers in the text -> octavo analysis run",
        "このまま組むと本文に仮の数字が入る -> octavo analysis run",
    ),
    (
        "{n} {n|value|values} in {path} ({files} {files|file|files})",
        "{path} の値 {n} 個（{files} ファイル）",
    ),
    (
        "in the text but with no value (left as they are):",
        "本文にあるのに値がない（そのまま残る）:",
    ),
    (
        "run the analysis with octavo analysis run, and check the spelling of the names",
        "octavo analysis run で分析を実行する。名前の綴りも確かめる",
    ),
    ("values nothing uses:", "使っていない値:"),
    ("every {{…}} in the text resolves", "本文の {{…}} はすべて解決できる"),
    ("value files with no matching .qmd:", "対応する .qmd がない値のファイル:"),
    (
        "if you deleted or renamed the .qmd, delete this too (stale numbers keep reaching the text). If you wrote it by hand, leave it",
        ".qmd を消した／名前を変えたなら、このファイルも消す（古い数値が本文に入り続ける）。手で置いたものならそのままでよい",
    ),
    ("PDF (built-in layout)", "PDF（組み込みの体裁）"),
    ("Slides", "スライド"),
    ("Submission limits", "投稿規定"),
    ("Poster", "ポスター"),
    ("Language of the documents", "文書の言語"),
    ("Heading of the reference list", "参考文献一覧の見出し"),
    ("Citation style (CSL)", "引用の書式（CSL）"),
    ("Main Zotero collection (the .bib)", "メインの Zotero コレクション（.bib になる）"),
    ("Linked Zotero collections (surveys)", "関連の Zotero コレクション（調査など）"),
    (
        "Let octavo bib tidy change the Zotero collection",
        "octavo bib tidy に Zotero のコレクションの書き換えを許す",
    ),
    (
        "AI address (OpenAI-compatible, e.g. http://localhost:11434/v1)",
        "AI のアドレス（OpenAI 互換。例: http://localhost:11434/v1）",
    ),
    ("AI model", "AI のモデル"),
    ("Writing rule packs (general first)", "文章のルールのパック（一般的なものから）"),
    ("Writing rules turned off", "使わない文章のルール"),
    ("What to make", "作るもの"),
    ("Made of sessions (one deck each)", "回でできている（回ごとのスライド）"),
    ("What goes on the slides", "スライドに出すもの"),
    ("Appendix as a separate PDF", "付録を別の PDF にする"),
    ("Appendix after the reference list", "付録を参考文献一覧の後ろに置く"),
    ("Numbers of figures and tables", "図表・式の番号の振り方"),
    ("References of the slides", "スライドの参考文献"),
    ("Aspect ratio", "縦横比"),
    ("Accent colour", "アクセントカラー"),
    ("Section name in the top-left corner", "左上の節名"),
    ("Divider slide for each section", "節ごとの区切りスライド"),
    ("Heading numbers", "見出しの番号"),
    (
        "Heading level of one slide (# count; empty = from the manuscript)",
        "1枚のスライドになる見出しの段（# の数。空なら原稿から決める）",
    ),
    (
        "Headings deeper than a slide (subheading = inside it, slide = one each)",
        "それより深い見出し（subheading = 1枚の中の小見出し、slide = それぞれ1枚）",
    ),
    (
        "Japanese and English works in their own forms",
        "日本語と英語の文献を別の形で組む",
    ),
    ("Form of Japanese works", "日本語の文献の形"),
    ("Date format", "日付の書式"),
    ("Number of the first section", "最初の節の番号"),
    ("Table of contents", "目次"),
    ("New page at", "改ページする位置"),
    ("Body font", "本文の書体"),
    ("Font size", "文字の大きさ"),
    ("Paper size", "判型"),
    ("What goes on the poster", "ポスターに出すもの"),
    ("[poster]", "[ポスター]"),
    ("{n} {n|cell|cells} in a {cols}×{rows} grid", "{cols}×{rows} の格子に {n} マス"),
    (
        "the CJK font in poster_font must be installed (check with: octavo doctor)",
        "poster_font の日本語フォントが入っていること（octavo doctor で確認）",
    ),
    (
        "the cell {name} overflows by about {mm} mm — shorten it, make the cell bigger (span=, rows=, poster_rows) or the text smaller",
        "マス「{name}」が {mm} mm ほどはみ出している。短くするか、マスを大きくする（span=・rows=・poster_rows）か、文字を小さくする",
    ),
    (
        "the cell {name} does not fit at {at} in the {cols}×{rows} grid (it is outside the grid or on top of another cell)",
        "マス「{name}」を {cols}×{rows} の格子の {at} に置けない（格子の外か、ほかのマスと重なる）",
    ),
    (
        "the cell {name} has no room left in the {cols}×{rows} grid — make the grid bigger (poster_grid) or join fewer cells",
        "マス「{name}」が {cols}×{rows} の格子に入りきらない。格子を大きくする（poster_grid）か、結合を減らす",
    ),
    ("Orientation", "向き"),
    ("Grid (columns x rows)", "マスの格子（列×行）"),
    ("Word limit (text)", "語数の上限（本文）"),
    ("Character limit (text)", "文字数の上限（本文）"),
    ("Word limit (abstract)", "語数の上限（要旨）"),
    ("Character limit (abstract)", "文字数の上限（要旨）"),
    ("appendix", "付録"),
    ("[values]", "[値]"),
    ("[warning]", "[警告]"),
    ("{file} is not a dictionary (ignored)", "{file} の中身が辞書でない（無視する）"),
    (
        "{name} is in both {first} and {second} ({second} wins)",
        "{name} が {first} と {second} の両方にある（{second} を採る）",
    ),
    ("no year (shows as [n.d.])", "年がない（[n.d.] と出る）"),
    ("no author", "著者がない"),
    (
        "organization name split into surname and given name",
        "団体名が姓名に割れている",
    ),
    (
        "Japanese name without a comma (the given name is read as the family name)",
        "日本語の名前に読点がない（名が姓として読まれる）",
    ),
    ("no page range or DOI", "ページも DOI もない"),
    ("no journal title", "掲載誌名がない"),
    ("no publisher", "出版社がない"),
    (
        "key contains characters that break typesetting",
        "キーに組版で壊れる文字が入っている",
    ),
    (
        "contains Japanese but has no langid",
        "日本語を含むのに langid がない",
    ),
    ("set Language to ja in Zotero", "Zotero の Language を ja に"),
    (
        "Turn octavo.config.py into octavo.toml",
        "octavo.config.py を octavo.toml に書き換える",
    ),
    (
        "Move the rules from CLAUDE.md to AGENTS.md",
        "約束事を CLAUDE.md から AGENTS.md に移す",
    ),
    ("Move the manuscripts into docs/", "原稿を docs/ に移す"),
    (
        "Rewrite the older notation in the manuscripts",
        "原稿の前からの書き方を今の書き方に書き換える",
    ),
    (
        "Replace Octavo's sections of {file} with the current ones",
        "{file} の Octavo の節を今の版に差し替える",
    ),
    (
        "{file}: the {names} {n|section has|sections have} your own edits, so {n|it is|they are} not counted; octavo migrate --rules --dry-run shows what replacing {n|it|them} would change",
        "{file}: {names} の節には手が入っているので数えない（差し替えると何が変わるかは octavo migrate --rules --dry-run で見られる）",
    ),
    ("Update the analysis helper", "分析のヘルパーを今の版にする"),
    (
        "{file}: an edited copy of the analysis helper, so it is left as it is",
        "{file}: 分析のヘルパーに手を入れてあるので、そのままにする",
    ),
    // -- init / new / scaffold (`octavo/scaffold.py`, `octavo/cli.py`) --
    ("(already there)", "（既にある）"),
    ("made", "作った"),
    ("left alone", "そのまま"),
    (
        "unknown part: {part} (one of {allowed})",
        "不明な部品: {part}（{allowed} のどれか）",
    ),
    ("({section} section)", "（{section} の節）"),
    ("appended", "書き足した"),
    (
        "Wrote a project skeleton in {path}:",
        "{path} にひな型を作った:",
    ),
    ("Next:", "次にやること:"),
    ("see whether the tools are there", "環境が足りているか見る"),
    ("add a manuscript (as many as you like)", "原稿を足す（何本でも）"),
    ("add an analysis (.qmd)", "分析（.qmd）を足す"),
    (
        "The working rules are in AGENTS.md; the manual is Octavo's guide.",
        "作業の約束事は AGENTS.md に、使い方は Octavo の手引きにある。",
    ),
    (
        "the analysis environment (.venv and renv)",
        "分析の環境（.venv と renv）",
    ),
    (
        "(put the raw data in data/raw/ and say where it came from in data/raw/README.md)",
        "（data/raw/ に原データを置き、data/raw/README.md に出所を書く）",
    ),
    (
        "typeset the example (fake data — for looking only)",
        "見本を組む（仮のデータ。眺めるためのもの）",
    ),
    ("typeset it through to PDF", "PDF まで組む"),
    ("name", "名前"),
    ("(for Python analyses)", "（Python の分析用）"),
    (
        "{path} (and .pdf — placeholders)",
        "{path}（と .pdf。仮の図）",
    ),
    ("(example entries)", "（見本の書誌）"),
    (
        "{path} is already there (a figure from the analysis?) — drawing {name}.typ would overwrite it. Pick another name",
        "{path} がもうある（分析が書いた図？）。{name}.typ を組むと上書きしてしまうので、別の名前にする",
    ),
    ("draws it into {files}", "{files} に組まれる"),
    (
        "in a paper (from slides or lecture notes: ../{folder}/)",
        "論文の原稿に書く（スライド・講義ノートからは ../{folder}/）",
    ),
    (
        "{path} is already there (a table from the analysis?) — making {name}.csv would overwrite it. Pick another name",
        "{path} がもうある（分析が書いた表？）。{name}.csv を作ると上書きしてしまうので、別の名前にする",
    ),
    (
        "fill it in (in VS Code, the Edit as a Table button; Excel works too)",
        "中身を書く（VS Code では「表として編集」ボタン。Excel でもよい）",
    ),
    (
        "the caption line in the manuscript places it",
        "原稿のこの表題の行が、表を置く",
    ),
    ("makes {files}", "{files} が作られる"),
    (
        "which sections the two manuscripts still differ in",
        "2つの原稿でまだ違う節",
    ),
    (
        "typeset this language through to PDF",
        "この言語の版を PDF まで組む",
    ),
    (
        "unknown kind: {kind} (one of {allowed})",
        "不明な種類: {kind}（{allowed}）",
    ),
    (
        "that name will not do: {name} (no spaces, no / or \\, and it cannot start with a dot)",
        "この名前は使えない: {name}（空白・/・\\ を含まず、. で始まらない名前にする）",
    ),
    (
        "unknown engine: {engine} (one of {allowed})",
        "不明なエンジン: {engine}（{allowed} のどれか）",
    ),
    (
        "--appendix and --tex are for papers only",
        "--appendix と --tex は論文（paper）にだけ使える",
    ),
    (
        "a {kind} needs the docs/ layout: run octavo migrate --docs first, or add [documents.docs] src = \"docs/*/\" to octavo.toml",
        "{kind} は docs/ の置き方でしか作れない。先に octavo migrate --docs を実行するか、octavo.toml に [documents.docs] src = \"docs/*/\" を足す",
    ),
    ("run it", "実行する"),
    ("see the values it wrote", "書いた値を見る"),
    (
        "octavo build <name> could not tell them apart — pick another",
        "octavo build <名前> で区別できなくなるので、別の名前にすること",
    ),
    (
        "documents in octavo.toml is not picking up {glob} — check it",
        "octavo.toml の documents が {glob} に一致していない。documents を確認する",
    ),
    (
        "a document called {name} already exists ({path})",
        "同じ名前の文書が既にある: {name}（{path}）",
    ),
    ("the A4 handout, through to PDF", "A4 プリントを PDF まで"),
    (
        "the slides, one PDF per session",
        "スライドを回ごとに PDF まで",
    ),
    ("just one session", "1回分だけ"),
    ("the slides, through to PDF", "スライドを PDF まで"),
    ("the poster, through to PDF", "ポスターを PDF まで"),
    ("note", "注意"),
    (
        "typeset main.typ through to PDF",
        "main.typ を組んで PDF まで",
    ),
    (
        "a Word file for your coauthors",
        "共著者に渡す Word ファイル",
    ),
    (
        "add main.tex, to typeset with LaTeX",
        "LaTeX で組むなら main.tex を足す",
    ),
    ("add an appendix later", "付録を後から足す"),
    // audit / writing / dataset / analysis messages
    ("  ok  ", "  ok  "),
    (" note ", " 注意 "),
    ("fatal ", "致命的 "),
    ("body word count", "本文の語数"),
    (" words", "語"),
    ("body character count", "本文の文字数"),
    (" characters", "字"),
    ("abstract word count", "要旨の語数"),
    ("abstract character count", "要旨の文字数"),
    ("{doc}: {what}", "{doc} の{what}"),
    ("manuscript", "原稿"),
    ("none found", "見つからない"),
    ("add one with octavo new paper|slides|lecture <name>, or check documents in octavo.toml", "octavo new paper|slides|lecture <名前> で足すか、octavo.toml の documents を確かめる"),
    ("none — the .qmd files are the work (each one's output is beside it)", "なし（.qmd そのものが成果物。出力はそれぞれの隣にある）"),
    ("where manuscripts live", "原稿の置き場所"),
    ("{n} {n|manuscript is|manuscripts are} in the older places ({files}); octavo migrate --docs moves them into docs/<name>/", "{n} 本が前からの置き場所にある（{files}）。octavo migrate --docs で docs/<名前>/ に移せる"),
    ("{n} {n|problem|problems} in the packs (octavo writing --check)", "パックに問題が {n} 件（octavo writing --check）"),
    ("writing rules", "文章のルール"),
    ("{n} {n|pack|packs}: {names}", "パック {n} 個: {names}"),
    ("places to reread", "読み直す所"),
    ("{doc}: {n} {n|line matches|lines match} a Flag of the writing rules (octavo revise {doc})", "{doc}: 文章のルールの Flag に当たる行が {n} 件（octavo revise {doc}）"),
    ("analysis freshness", "分析が最新か"),
    ("{stale} of {n} {stale|is|are} stale", "{n} 本中 {stale} 本が古い"),
    ("{n|the one is|all # are} up to date", "すべて最新"),
    ("analysis inputs", "分析の入力"),
    ("{n} of the deps {n|matches|match} no file", "deps のうち {n} 件が、どのファイルにも当たりません"),
    ("every one of the deps matches a file", "deps はすべてファイルに当たっています"),
    ("check the spelling, or run the analysis that makes the file", "綴りを確かめるか、そのファイルを作る分析を実行してください"),
    ("value files", "値のファイル"),
    ("{n} with no matching .qmd", "対応する .qmd がないもの {n} 件"),
    ("every one matches a .qmd", "全部が .qmd に対応している"),
    ("if you deleted or renamed a .qmd, delete its .json too", ".qmd を消した／改名したなら、この .json も消す"),
    ("{{…}} in the text", "本文の {{…}}"),
    ("{n} unresolved", "未解決 {n} 件"),
    ("{n|the one resolves|all # resolve}", "{n} 個すべて解決できる"),
    ("octavo analysis run, or check the spelling of the name", "octavo analysis run、または名前の綴りを確かめる"),
    ("placeholder values", "仮の値"),
    ("the analysis has never run: {files} {n|is|are} the starter values octavo wrote", "分析を1度も実行していない: {files} は octavo が置いた仮の値"),
    ("these are real values", "本物の値が入っている"),
    ("no values yet (the analysis writes them)", "まだ値がない（分析が書く）"),
    ("run the analysis with octavo analysis run — as it is, the numbers that get typeset are fake", "octavo analysis run で分析を実行する（いまのままでは仮の数字が組まれる）"),
    ("citation keys", "引用キー"),
    ("{n} {n|key is|keys are} not in the .bib", ".bib にないキー {n} 件"),
    ("{n|the one is|all # are} in the .bib", "{n} 件すべて .bib にある"),
    ("bib contents", "書誌の内容"),
    ("{n} to look at", "要注意 {n} 件"),
    (" / {n} duplicate {n|pair|pairs}", "／重複 {n} 組"),
    ("octavo checkbib (what you decide not to fix goes in bib_accepted)", "octavo checkbib（直さないと決めたものは bib_accepted へ）"),
    ("figure files", "図のファイル"),
    ("{n} missing", "不足 {n} 件"),
    ("every figure the text uses is there", "本文が貼っている図は揃っている"),
    ("octavo analysis run (or octavo build, for a figure drawn in Typst)", "octavo analysis run（Typst で描いた図なら octavo build）"),
    ("figures drawn in Typst", "Typst で描いた図"),
    ("{n} not drawn since {n|its .typ|their .typ} changed", "{n} 個が、.typ を直したあと組まれていない"),
    ("octavo build draws them", "octavo build で組まれる"),
    ("table files", "表のファイル"),
    ("every table the text uses is there", "本文が使う表はすべてある"),
    ("octavo analysis run (or octavo build, for a table made by hand)", "octavo analysis run（手で作る表は octavo build）"),
    ("tables made by hand", "手で作った表"),
    ("{n} also made by the analysis", "{n} 個は分析も同じ名前で作っている"),
    ("{n} not made since {n|its .csv|their .csv} changed", ".csv を直したあと作られていないものが {n} 個"),
    ("rename the .csv or the ov_table() name", ".csv か ov_table() の名前を変える"),
    ("octavo build makes them", "octavo build で作られる"),
    ("cross-references", "相互参照"),
    ("{n} {n|reference points|references point} at no label", "{n} か所の参照の先にラベルがない"),
    ("{n} {n|label is|labels are} used twice", "{n} 個のラベルが2回使われている"),
    ("every @fig- / @tbl- / @eq- / @sec- has its label", "@fig- / @tbl- / @eq- / @sec- の参照先はすべてある"),
    ("write the label on the figure, table, equation or heading: {example}", "図・表・式・見出しにラベルを付ける: {example}"),
    ("unused labels", "使われていないラベル"),
    ("{n} {n|figure, table or equation is|figures, tables or equations are} never referred to", "{n} 個の図・表・式がどこからも参照されていない"),
    ("every labelled figure, table and equation is referred to", "ラベルを付けた図・表・式はどれも参照されている"),
    ("refer to it with @label, or drop the label", "@ラベル で参照するか、ラベルを外す"),
    ("placeholder figures and tables", "仮の図・表"),
    ("{n} {n|is still a placeholder|are still the placeholders} octavo wrote", "{n} 件が、octavo が置いた仮の図のまま"),
    ("no placeholders left", "仮の図は残っていない"),
    ("octavo analysis run (ov_figure() / ov_table() in the .qmd rewrite them)", "octavo analysis run（.qmd の ov_figure() / ov_table() が書き直す）"),
    ("template leftovers", "ひな型の残り"),
    ("{n} octavo:example {n|mark|marks}", "octavo:example の印が {n} 箇所"),
    ("no marks left", "印は残っていない"),
    ("replace them with your own content, comment mark and all", "自分の内容に置き換えて、印のコメントごと消す"),
    ("questions for the author", "著者への問い"),
    ("{n} <!-- ask: --> {n|comment|comments} left", "<!-- ask: --> が {n} 件残っている"),
    ("answer each one (write the sentence, or tell the assistant), then delete the comment", "それぞれに答え（文を書くか、AI に伝える）、コメントを消す"),
    ("::: blocks", "::: の囲み"),
    ("{n} {n|is|are} not read as meant", "{n} 個が思ったとおりに読まれない"),
    ("every ::: block is read as a block", "::: の囲みはすべて囲みとして読まれる"),
    ("hand-typed numbers", "手入力の数値"),
    ("{n} found", "{n} 件"),
    ("octavo lint (what is not a result: [40%]{.no-lint} in the text, or lint_accepted)", "octavo lint（結果でないものは本文で [40%]{.no-lint} とするか、lint_accepted へ）"),
    ("length", "分量"),
    ("{n} {n|is|are} over the limit", "{n} 件が規定を超えている"),
    ("within the limits", "規定の範囲に収まっている"),
    ("{label}: {got}{unit} (limit {limit}{unit}, over by {excess}{unit})", "{label}: {got}{unit}（上限 {limit}{unit}、超過 {excess}{unit}）"),
    ("cut it down, or check the journal rules", "削るか、雑誌の規定を確かめる"),
    ("data fingerprints", "データのハッシュ値"),
    ("nothing recorded ({n} {n|file|files} under data/)", "記録がない（data/ に {n} 件）"),
    ("{n} {n|differs|differ} from the record", "記録と違う {n} 件"),
    ("matches the record from {when} ({n} {n|file|files})", "{when} の記録と一致（{n} 件）"),
    ("octavo data hash to record / status to check", "octavo data hash で記録する / status で確かめる"),
    ("self-citations", "自己引用"),
    ("{n} {n|candidate|candidates}", "候補 {n} 件"),
    ("for blind review, decide whether to mask them as Author (year) — it depends on the journal", "匿名審査なら Author (年) に伏せるか判断する（雑誌の規定による）"),
    ("environment record", "環境の記録"),
    ("no _session in the value files", "値のファイルに _session がない"),
    ("running the analysis once records it (for the replication package)", "分析を1度実行すると記録される（再現用パッケージ用）"),
    ("…and {n} more (--verbose for all of them)", "…ほか {n} 件（--verbose で全部）"),
    ("{n} fatal. Typesetting this would be wrong", "致命的 {n} 件。このままでは組んでも間違う"),
    ("nothing fatal ({n} to look at)", "致命的な問題はない（注意 {n} 件）"),
    ("All clear. Ready to submit", "問題なし。投稿できる"),
    ("contents differ", "内容が異なる"),
    ("recorded but gone", "記録にあるがない"),
    ("not recorded", "記録にない"),
    ("{dep}: no input of that name is declared (inputs in octavo.toml)", "{dep}: その名前の入力は宣言されていません（octavo.toml の inputs）"),
    ("{dep}: the folder of input {name} is not there (set {env}, or fix inputs in octavo.toml)", "{dep}: 入力 {name} のフォルダーがありません（{env} を設定するか、octavo.toml の inputs を直す）"),
    ("{dep}: matches no file", "{dep}: どのファイルにも当たりません"),
    ("loose files", "パックに入れていないファイル"),
    ("unknown Stage {value} (stages: {names})", "知らない Stage {value}（使えるもの: {names}）"),
    ("unknown Scope {value} (scopes: {names})", "知らない Scope {value}（使えるもの: {names}）"),
    ("Count should read \"<pattern> per paragraph > N\" (sentence, paragraph or section): {value}", "Count は「<正規表現> per paragraph > N」の形で書く（sentence・paragraph・section）: {value}"),
    ("Id {id} is used twice in this file", "Id {id} がこのファイルで二度使われている"),
    ("no writing pack called {name} (packs: {names})", "文章のルールのパック {name} がない（パック: {names}）"),
    ("(none)", "（なし）"),
    ("{pack}: extends {name}, but there is no pack called {name} (packs: {names})", "{pack}: extends に {name} とあるが、そのパックがない（パック: {names}）"),
    ("{file}: unknown section {name} (sections: {names})", "{file}: 不明な節 {name}（節: {names}）"),
    ("unknown section {name} (sections: {names})", "不明な節 {name}（節: {names}）"),
    ("writing_off names nothing: {id}", "writing_off に当たる項目がない: {id}"),
    ("{id}: Replaces {target}, but there is no such entry", "{id}: Replaces に {target} とあるが、そういう項目はない"),
    ("{file}: the Flag under \"{title}\" is not a regular expression ({pattern}: {why})", "{file}: 「{title}」の Flag が正規表現になっていない（{pattern}: {why}）"),
    ("{file}: the Count under \"{title}\" is not a regular expression ({pattern}: {why})", "{file}: 「{title}」の Count が正規表現ではない（{pattern}: {why}）"),
    ("Replaces {target}, but there is no such entry", "Replaces に {target} とあるが、そういう項目はない"),
    ("the Flag {pattern} is not a regular expression ({why})", "Flag の {pattern} は正規表現ではない（{why}）"),
    ("the Count {pattern} is not a regular expression ({why})", "Count の {pattern} は正規表現ではない（{why}）"),
    ("Stage: lookup needs a Flag: the entry is read only when its Flag matches the text", "Stage: lookup には Flag が要る（Flag が本文に当たったときだけ読まれるので）"),
    ("the Flag misses the Bad example: {text}", "Flag が悪い例に当たらない: {text}"),
    ("the Flag matches the Good example: {text}", "Flag が良い例に当たる: {text}"),
    (
        "fetching the fonts the layouts use ({names}); only this once",
        "レイアウトが使うフォント（{names}）を取得しています（初回だけです）",
    ),
    (
        "the fonts {names} could not be fetched ({why}); a fallback font is used, so the pages may break differently",
        "フォント {names} を取得できませんでした（{why}）。代わりのフォントで組むので、頁の区切りが変わることがあります",
    ),
    ("no answer", "応答なし"),
    // -- build / prepare / preview report lines (`octavo/build.py`, `octavo/backends/`) --
    ("[abstract]", "[要旨]"),
    ("[anonymous]", "[匿名]"),
    ("[appendix]", "[付録]"),
    ("[assets]", "[素材]"),
    ("[bib]", "[書誌]"),
    ("[CJK]", "[日本語]"),
    ("[conditional]", "[条件付き]"),
    ("[crossref]", "[相互参照]"),
    ("[figure]", "[図]"),
    ("[layout]", "[体裁]"),
    ("[length]", "[分量]"),
    ("[script]", "[台本]"),
    ("[select]", "[抜き出し]"),
    ("[settings]", "[設定]"),
    ("[slides]", "[スライド]"),
    ("[split]", "[分割]"),
    ("[stopped]", "[中止]"),
    ("[table]", "[表]"),
    ("[typeset]", "[組版]"),
    ("[wrote]", "[書いた]"),
    ("cannot read {file}: {why}", "{file} を読めない: {why}"),
    (
        "{path} is missing (octavo analysis run, or write {csv} and octavo build)",
        "{path} がない（octavo analysis run か、{csv} を書いて octavo build）",
    ),
    (
        "\\poscite{{{key}}}: no such key in the .bib",
        "\\poscite{{{key}}}: .bib にキーがない",
    ),
    (
        "only the parts marked .{mark} ({key}: marked)",
        ".{mark} の印の所だけ（{key}: marked）",
    ),
    ("the label {label} is used twice", "ラベル {label} が2回使われている"),
    (
        "line {n}: ::: {.figure-note} is not right after a figure or table, so it is set as a plain paragraph",
        "{n} 行目: ::: {.figure-note} が図表のすぐ後にないので、ふつうの段落として組む",
    ),
    (
        "{file} has no session {part} (the `#` heading is gone, or its {#id} changed)",
        "{file} に「{part}」の回がない（`#` 見出しが消えたか、{#id} が変わった）",
    ),
    ("building only session {part} of {file}", "{file} の {part} 回だけを組む"),
    (
        "dropped {n} {n|block that does|blocks that do} not belong in this output",
        "用途に合わないブロック {n} 個を落とした",
    ),
    (
        "not in the .bib, shown as \"key?\" (the PDF is made anyway; octavo check cites lists them): {keys}",
        ".bib に無い文献は「キー?」と出した（PDF は作った。octavo check cites が一覧にする）: {keys}",
    ),
    (
        "{n} {n|note|notes} under the slides of {deck}",
        "{deck} のスライドの下にノート {n} 個",
    ),
    (
        "no such {n|label|labels}: {names} (written as ??)",
        "存在しないラベル: {names}（?? と書いた）",
    ),
    ("substituted {n}", "{n} 個を差し込んだ"),
    (
        "{name} is not in {dir}/ (left as it is)",
        "{name} が {dir}/ にない（そのまま残した）",
    ),
    (
        "nothing to restate for {names} (no block with that label)",
        "{names} は再掲できない（そのラベルのブロックがない）",
    ),
    (
        "no {file} beside the manuscript — add it with: {cmd}",
        "原稿の隣に {file} がない。足すなら: {cmd}",
    ),
    ("OK", "OK"),
    ("MISSING", "欠落"),
    (
        "{n} missing — typesetting will fail as it is",
        "{n} 件足りない — このまま組版すると失敗する",
    ),
    (
        "unresolved {ref} — not reachable from the output ({dir}/)",
        "{ref} が見つからない — 出力（{dir}/）から辿れない",
    ),
    (
        "{n} {n|reference points|references point} nowhere — typesetting will fail as it is",
        "指し先を解決できない参照 {n} 件 — このまま組版すると落ちる",
    ),
    (
        "{lines} {lines|line|lines} of text / {files} table {files|file|files} — {hint}",
        "本文 {lines} 行 / 表 {files} ファイル — {hint}",
    ),
    (
        "main.typ must set a CJK font (check it is installed with: octavo doctor)",
        "main.typ が CJK フォントを設定していること（octavo doctor で入っているか確認）",
    ),
    (
        "the CJK font in slides_font must be installed (check with: octavo doctor)",
        "slides_font の日本語フォントが入っていること（octavo doctor で確認）",
    ),
    (
        "{n} {n|slide|slides} (title and section slides not counted)",
        "{n} 枚（タイトルスライドと節の区切りを除く）",
    ),
    ("no manuscript at {path}", "原稿がない: {path}"),
    ("from the manuscript: {settings}", "原稿の冒頭から: {settings}"),
    (
        "{wrote} is not a setting and is ignored — did you mean {key}?",
        "{wrote} という設定は無いので効かない — {key} のことか",
    ),
    (
        "building with anything identifying hidden (::: {.no-anonymous} blocks and the title-block metadata)",
        "著者が分かる箇所を伏せて組む（::: {.no-anonymous} で囲んだ部分と、タイトル部分のメタデータ）",
    ),
    (
        "{file} is still the starter values octavo wrote. The numbers in the text are fake (octavo analysis run makes them real)",
        "{file} は octavo が置いた仮の値のまま。本文の数字は仮のもの（octavo analysis run で本物にする）",
    ),
    (
        "--no-citations: leaving citations unresolved (for a draft)",
        "--no-citations: 引用を解決しない（下書き用）",
    ),
    (
        "pandoc's default (chicago-author-date)",
        "pandoc 既定 (chicago-author-date)",
    ),
    ("(no bibliography list)", "（一覧は出さない）"),
    (
        "words (without/with tables): {excl} / {incl}   characters (without spaces): {chars}",
        "語数（表除く/含む）: {excl} / {incl}　文字数（空白等除く）: {chars}",
    ),
    (
        "the CSL style {id} is not in the local cache.",
        "CSL スタイル {id} がローカルにない。",
    ),
    ("fetch it with: octavo csl get {id}", "octavo csl get {id} で取得できる"),
    ("pandoc not found.", "pandoc が見つからない。"),
    (
        "For a newer one, take the .deb from https://github.com/jgm/pandoc/releases (apt's is often old)",
        "新しい版が要るなら https://github.com/jgm/pandoc/releases から .deb を入れる（apt の版は古いことが多い）",
    ),
    (
        "pandoc {need} or newer is required (this is {got})",
        "pandoc {need} 以上が要る（いま {got}）",
    ),
    (
        "take a newer .deb from https://github.com/jgm/pandoc/releases",
        "https://github.com/jgm/pandoc/releases から新しい .deb を入れる",
    ),
    ("needed to write {what}", "{what} の書き出しに要る"),
    ("Typst", "Typst"),
    ("pandoc failed:", "pandoc が失敗した:"),
    (
        "{file} has no `#` headings, so the slides cannot be split by session",
        "{file} に `#` 見出しがないのでスライドを回ごとに分けられない",
    ),
    (
        "session {key} has nothing marked .{mark}, so it gets no slides",
        "回「{key}」には .{mark} の印がないので、スライドを作らない",
    ),
    (
        "session {key} has nothing in it yet, so it gets no slides",
        "回 {key} にはまだ中身がないので、スライドは作らない",
    ),
    (
        "removed {n} old session {n|file|files} that no longer match the notes: {files}",
        "講義ノートにもう無い回のファイル {n} 個を消した: {files}",
    ),
    (
        "octavo build {name} --to typst-notes --compile (it typesets the slides first and lays the notes under them)",
        "octavo build {name} --to typst-notes --compile（先にスライドを組み、その下にノートを置く）",
    ),
    ("({name} lives beside the manuscript)", "（{name} は原稿の隣に置く）"),
    (
        "the slides could not be typeset, so the script has no pictures:",
        "スライドが組めないので、台本に貼る絵がない:",
    ),
    (
        "could not read where the notes are in the slides (typst eval needs Typst 0.15):",
        "ノートがスライドのどこにあるか読めなかった（typst eval には Typst 0.15 が要る）:",
    ),
    ("{n} {n|slide|slides} from {deck}", "{deck} からスライド {n} 枚"),
    ("failed:", "失敗:"),
    (
        "this is the main.* arrangement, so --compile does not typeset it ({next})",
        "main.* 方式なので --compile では組まない（{next}）",
    ),
    ("made {path}", "できた: {path}"),
    ("typst failed:", "typst が失敗した:"),
    (
        "could not find where the appendix starts, so it stays in the same PDF (a templates/typst/crossref.typ of your own may need updating)",
        "付録の始まりが見つからなかったので、同じ PDF に入れたままにした（自分で用意した templates/typst/crossref.typ は更新が要るかもしれない）",
    ),
    ("the appendix is a PDF of its own: {path}", "付録は別の PDF にした: {path}"),
    (
        "the slide \"{title}\" did not fit, so it goes on over a slide titled \"{title}{cont}\" (add a \\newslide to choose where it breaks)",
        "スライド「{title}」が入りきらないので、「{title}{cont}」の1枚に続けた（分ける場所を選ぶなら \\newslide を入れる）",
    ),
    (
        "the slide \"{title}\" (page {page}) did not fit and runs over {n} pages — split it with \\newslide, or shorten it",
        "スライド「{title}」（{page} ページ）が入りきらず {n} ページになった — \\newslide で分けるか、短くする",
    ),
    (
        "the untitled slide on page {page} did not fit and runs over {n} pages — split it with \\newslide, or shorten it",
        "{page} ページの題のないスライドが入りきらず {n} ページになった — \\newslide で分けるか、短くする",
    ),
    // -- octavo env / setup --r-editor (`octavo/envsetup.py`) --
    (
        ".venv is already there",
        ".venv はもうある",
    ),
    (
        "requirements.txt lists nothing yet: add a package there, then run this again",
        "requirements.txt にはまだ何も書いていない。パッケージを書いたら、もう一度これを実行する",
    ),
    (
        "uv is not installed, so this was skipped. octavo setup installs it",
        "uv がないので飛ばした。octavo setup が入れる",
    ),
    (
        "R is not installed, so this was skipped. octavo setup installs it",
        "R がないので飛ばした。octavo setup が入れる",
    ),
    (
        "Something failed (see above). Fix it and run octavo env again.",
        "うまくいかなかったものがある（上を見る）。直してから octavo env をもう一度",
    ),
    (
        "Neither uv nor R is installed. Run octavo setup first.",
        "uv も R もない。先に octavo setup を",
    ),
    (
        "The analysis environment is ready. Commit requirements.txt and renv.lock.",
        "分析の環境ができた。requirements.txt と renv.lock を commit する",
    ),
    (
        "There is no analysis in this project, so there is nothing to set up. Add one with: {cmd}",
        "このプロジェクトには分析がないので、用意するものはない。足すなら: {cmd}",
    ),
    (
        "uv is not installed. Run octavo setup first.",
        "uv がない。先に octavo setup を",
    ),
    (
        "The analysis environment is ready. Commit requirements.txt.",
        "分析の環境が整った。requirements.txt をコミットしておく。",
    ),
    (
        "knitr, rmarkdown and languageserver are in your own R library. In VS Code, add that library to the R extension's r.libPaths so renv projects find languageserver too.",
        "knitr・rmarkdown・languageserver を自分の R のライブラリに入れた。VS Code では、R 拡張機能の r.libPaths にそのライブラリを足すと、renv のプロジェクトでも languageserver が使われる。",
    ),
    (
        "Could not install them (see above).",
        "入れられなかった（上を参照）。",
    ),
    (
        "If renv::status() says \"out-of-sync\" only for packages the code does not use (MASS or boot, which come with R, or ones you stopped using), that is harmless: nothing is missing.",
        "renv::status() が「out-of-sync」と言っても、それがコードで使っていないパッケージ（R に付いてくる MASS や boot、使わなくなったもの）だけなら無害。足りないものはない。",
    ),
    // -- analysis commands (`octavo/analysis.py`, `octavo/cli.py`) --
    ("[analysis]", "[分析]"),
    (
        "the analysis failed. Building around stale numbers would contradict the text, so this stops here.",
        "分析が失敗した。数値が古いまま変換すると本文と食い違うので止める。",
    ),
    (
        "Fix it, then octavo build. To build with assets/values/ as it is: octavo build --no-analysis",
        "直してから octavo build を実行する。いまの assets/values/ のまま変換したいなら octavo build --no-analysis",
    ),
    (
        "name the .qmd: octavo analysis {action} <qmd>",
        ".qmd を名指しする: octavo analysis {action} <qmd>",
    ),
    (
        "could not check (is R installed?)",
        "調べられなかった（R は入っている？）",
    ),
    ("not installed: {pkgs}", "入っていない: {pkgs}"),
    (
        "every R package it uses is installed",
        "使っている R のパッケージはすべて入っている",
    ),
    (
        "this project has no renv yet: run octavo env first (it installs what the .qmd use)",
        "このプロジェクトにはまだ renv がない。先に octavo env を実行する（.qmd が使うものも入る）",
    ),
    (
        "installed {pkgs} (recorded in renv.lock)",
        "{pkgs} を入れた（renv.lock に記録した）",
    ),
    (
        "could not install the R package {pkg}. Install it into the project yourself, e.g. renv::install(\"{pkg}\") or renv::install(\"user/repo\") for GitHub, then renv::snapshot()",
        "R のパッケージ {pkg} を入れられなかった。プロジェクトに自分で入れること（renv::install(\"{pkg}\")、GitHub のものは renv::install(\"user/repo\")）。そのあと renv::snapshot()",
    ),
    (
        "name one .qmd: octavo analysis prose <qmd>",
        ".qmd を1つ指定してください: octavo analysis prose <qmd>",
    ),
    (
        "no analysis yet. Add one with: {cmd}",
        "まだ分析がない。足すなら: {cmd}",
    ),
    (
        "no analysis is registered. Write this in octavo.toml:",
        "分析は登録されていない。octavo.toml に次を書く:",
    ),
    (
        "name the .qmd to record as up to date: octavo analysis mark-fresh <qmd>",
        "最新と記録する .qmd を名指しする: octavo analysis mark-fresh <qmd>",
    ),
    ("running {unit}…", "実行中: {unit}…"),
    (
        "recorded as up to date (not run): {unit}",
        "最新と記録した（実行はしていない）: {unit}",
    ),
    (
        "R could not load {lib}, a system library an R package needs. Install it with: {cmd} (octavo setup installs it too)",
        "R のパッケージが使うシステムのライブラリ {lib} を読み込めなかった。{cmd} で入れる（octavo setup でも入る）",
    ),
    (
        "R could not load {lib}, a system library an R package needs. Install the apt package that has it (apt-file search {lib} names it; the -dev one brings it too)",
        "R のパッケージが使うシステムのライブラリ {lib} を読み込めなかった。それを含む apt のパッケージを入れる（apt-file search {lib} でわかる。-dev の付いたものを入れても入る）",
    ),
    ("cannot run it: {why}", "実行できない: {why}"),
    ("failed: {unit}", "失敗: {unit}"),
    ("ran {unit} ({secs}s)", "実行した: {unit}（{secs} 秒）"),
    (
        "this project has no renv yet: octavo env sets it up and installs the R packages the .qmd files use",
        "このプロジェクトにはまだ renv がない。octavo env で用意すると、.qmd が使う R のパッケージも入る",
    ),
    (
        "{unit} failed: looking for R packages it uses that are not installed…",
        "{unit} が失敗した。使っているのに入っていない R のパッケージを探している…",
    ),
    (
        "If the package is on CRAN, compiling it from source probably failed. On Linux, take the ready-made packages from Posit Package Manager (octavo doctor tells how) or install the build tools: {cmd}",
        "CRAN にあるパッケージなら、ソースからのコンパイルに失敗した可能性が高い。Linux では Posit Package Manager のビルド済みを使う（octavo doctor が設定を案内する）か、ビルドに要るツールを入れる: {cmd}",
    ),
    ("the end of what R printed:", "R の出力の終わり:"),
    (
        "installed the R {n|package|packages} {pkgs} that {unit} uses (recorded in renv.lock), and ran it again",
        "{unit} が使う R のパッケージ {pkgs} を入れ（renv.lock に記録）、もう一度実行した",
    ),
    (
        "installed {pkgs}; running {unit} again…",
        "{pkgs} を入れた。{unit} をもう一度実行している…",
    ),
    (
        "{unit} ran without keeping its results, because jupyter-cache is not installed: add jupyter-cache to requirements.txt and run octavo env",
        "{unit} は結果を残さずに実行した（jupyter-cache が入っていない）。requirements.txt に jupyter-cache を足して octavo env を実行する",
    ),
    (
        "no registered analysis called {name}",
        "{name} という分析は登録されていない",
    ),
    ("{unit} has not changed", "{unit} は変わっていない"),
    (
        "{unit} has no kept results yet: run the analysis once with this setting on, and saving will update the HTML",
        "{unit} の実行結果がまだ残っていない。この設定をオンにして分析を1度実行すると、保存で HTML が更新される",
    ),
    (
        "the code or the inputs of {unit} changed: run the analysis to update the HTML",
        "{unit} のコードか入力が変わった。HTML を更新するには分析を実行する",
    ),
    (
        "{unit} has a chunk with cache: false, which would run on every save: run the analysis to update the HTML",
        "{unit} には cache: false のチャンクがあり、保存のたびに動いてしまう。HTML を更新するには分析を実行する",
    ),
    (
        "no quarto, so {units} cannot be run. The numbers in {dir}/ may be stale (octavo doctor says how to install it)",
        "Quarto がないので {units} を実行できない。{dir}/ の数値は古いままかもしれない（入れ方は octavo doctor）",
    ),
    (
        "{unit}: a chunk ran although its code did not change. Its values were not kept: run the analysis",
        "{unit}: コードは同じなのにチャンクが動いた。その値は残していない。分析を実行する",
    ),
    (
        "{unit}: updated the HTML without running the code",
        "{unit}: コードを実行せずに HTML を更新した",
    ),
    ("registered: {names}", "登録されているもの: {names}"),
    ("not found: {unit}", "見つからない: {unit}"),
    (
        "{unit} is stale but runs only when asked (manual) — octavo analysis run {unit}",
        "{unit} は古いが、手動指定なので自動では実行しない — octavo analysis run {unit}",
    ),
    (
        "{n|the one is|all # are} up to date (not running {n|it|them})",
        "{n} 本とも最新（実行しない）",
    ),
    // -- handmade figures and tables (`octavo/diagrams.py`, `octavo/handtables.py`) --
    ("Figures drawn in Typst", "Typst で描いた図"),
    ("Tables made by hand", "手で作った表"),
    ("could not draw {file}", "{file} を組めなかった"),
    ("drew {file} -> .pdf, .png", "{file} を組んだ -> .pdf, .png"),
    (
        "a figure could not be drawn, so this stops here (the PDF would show the old one). Fix the .typ above, then build again.",
        "図を組めなかったので、ここで止める（このまま組むと古い図が載る）。上の .typ を直してから、もう一度 build する。",
    ),
    (
        "a table could not be made, so this stops here (the PDF would show the old one). Fix the .csv above, then build again.",
        "表を作れなかったので、ここで止める（組むと古い表のままになる）。上の .csv を直してから、もう一度組む。",
    ),
    (
        "{file} is neither UTF-8 nor Shift_JIS — save it as UTF-8 CSV",
        "{file} は UTF-8 でも Shift_JIS でもない。CSV UTF-8 で保存し直す",
    ),
    ("the table is empty", "表が空"),
    (
        "{file} and the analysis both make the table {name} — rename one of them",
        "{file} と分析が同じ名前の表 {name} を作っている。どちらかの名前を変える",
    ),
    ("could not read {file}: {why}", "{file} を読めない: {why}"),
    ("(read as Shift_JIS)", "（Shift_JIS として読んだ）"),
    (
        "made {file} -> .typ, .tex, .md",
        "{file} -> .typ, .tex, .md を作った",
    ),
    (
        "a figure or table could not be made (octavo build says why)",
        "図か表を作れなかった（octavo build で理由が分かる）",
    ),
    // -- octavo doctor / shared settings (`octavo/doctor.py`, `octavo/sharedenv.py`) --
    (" none ", " 不足 "),
    ("typst", "typst"),
    ("beamer", "beamer"),
    ("latexmk", "latexmk"),
    ("biber", "biber"),
    ("pandoc", "pandoc"),
    ("pandoc 2.11+ (CSL citations)", "pandoc 2.11+（CSL 引用）"),
    ("pandoc 3.1+ (Typst output)", "pandoc 3.1+（Typst 出力）"),
    ("LuaLaTeX", "LuaLaTeX"),
    ("Typst 0.14 or newer", "Typst 0.14 以上"),
    ("a CJK font for Typst", "Typst 用の日本語フォント"),
    ("CJK fonts", "日本語フォント"),
    ("ltjsarticle (texlive-lang-japanese)", "ltjsarticle（texlive-lang-japanese）"),
    ("luatexja", "luatexja"),
    ("sudo apt install pandoc (if it is old, take the .deb from GitHub)", "sudo apt install pandoc（古ければ GitHub の .deb を入れる）"),
    ("sudo apt install fonts-morisawa-bizud-gothic fonts-morisawa-bizud-mincho fonts-inter (then fc-cache -f)", "sudo apt install fonts-morisawa-bizud-gothic fonts-morisawa-bizud-mincho fonts-inter（入れた後 fc-cache -f）"),
    ("upgrade to pandoc 2.11 or newer (CSL citations need it)", "pandoc 2.11 以上に更新する（CSL 引用に必要）"),
    ("upgrade to pandoc 3.1 or newer", "pandoc 3.1 以上に更新する"),
    ("sudo apt install texlive-luatex texlive-lang-japanese", "sudo apt install texlive-luatex texlive-lang-japanese"),
    ("sudo apt install latexmk", "sudo apt install latexmk"),
    ("install it from https://github.com/typst/typst/releases (cargo works too)", "https://github.com/typst/typst/releases から入れる（cargo でも可）"),
    ("upgrade Typst (octavo setup installs the version this was tested on)", "Typst を更新する（octavo setup が、動作確認済みの版を入れる）"),
    ("not needed with CSL. Only if you go back to biblatex: sudo apt install biber", "CSL 運用では要らない。biblatex に戻すときだけ sudo apt install biber"),
    ("sudo apt install texlive-lang-japanese", "sudo apt install texlive-lang-japanese"),
    ("sudo apt install texlive-latex-recommended", "sudo apt install texlive-latex-recommended"),
    ("sudo apt install texlive-latex-extra (or set beamer_theme to default if you do not use it)", "sudo apt install texlive-latex-extra（使わないなら beamer_theme を default に）"),
    ("sudo apt install fonts-noto-cjk fonts-noto-cjk-extra", "sudo apt install fonts-noto-cjk fonts-noto-cjk-extra"),
    ("sudo apt install fonts-noto-cjk (then fc-cache -f). For a font kept elsewhere, point TYPST_FONT_PATHS at its folder", "sudo apt install fonts-noto-cjk（入れた後 fc-cache -f）。別の場所のフォントなら TYPST_FONT_PATHS でそのフォルダを指す"),
    ("sudo apt install fontconfig", "sudo apt install fontconfig"),
    ("brew install pandoc", "brew install pandoc"),
    ("brew install --cask font-biz-udgothic font-biz-udmincho font-inter", "brew install --cask font-biz-udgothic font-biz-udmincho font-inter"),
    ("brew upgrade pandoc", "brew upgrade pandoc"),
    ("brew install --cask mactex-no-gui (several GB; open a new terminal afterwards)", "brew install --cask mactex-no-gui（数 GB。入れたらターミナルを開き直す）"),
    ("comes with MacTeX: brew install --cask mactex-no-gui", "MacTeX に入っている: brew install --cask mactex-no-gui"),
    ("brew install typst", "brew install typst"),
    ("brew upgrade typst", "brew upgrade typst"),
    ("not needed with CSL. Only if you go back to biblatex: it comes with MacTeX", "CSL なら不要。biblatex に戻すときだけ（MacTeX に入っている）"),
    ("comes with MacTeX (or set beamer_theme to default if you do not use it)", "MacTeX に入っている（使わないなら beamer_theme を default に）"),
    ("MacTeX brings the Harano Aji fonts LaTeX uses: brew install --cask mactex-no-gui", "LaTeX が使う原ノ味フォントは MacTeX に入っている: brew install --cask mactex-no-gui"),
    ("not needed on macOS", "macOS では要らない"),
    ("brew install --cask font-noto-sans-cjk-jp font-noto-serif-cjk-jp. For a font kept elsewhere, point TYPST_FONT_PATHS at its folder", "brew install --cask font-noto-sans-cjk-jp font-noto-serif-cjk-jp。別の場所のフォントを使うなら TYPST_FONT_PATHS にそのフォルダを"),
    ("git", "git"),
    ("Quarto", "Quarto"),
    ("  └ R (Rscript)", "  └ R (Rscript)"),
    ("      └ renv", "      └ renv"),
    ("      └ languageserver", "      └ languageserver"),
    ("      └ knitr, rmarkdown", "      └ knitr・rmarkdown"),
    ("      └ packages", "      └ パッケージ"),
    ("      └ package source", "      └ パッケージの取得先"),
    ("      └ system libraries", "      └ システムのライブラリ"),
    ("  └ uv (Python)", "  └ uv（Python）"),
    ("  └ CSL citations", "  └ CSL 引用"),
    ("  └ Typst output", "  └ Typst 出力"),
    ("  └ Rust octavo", "  └ Rust 版の octavo"),
    ("fontconfig", "fontconfig"),
    ("  └ visible to Typst", "  └ Typst から見えるか"),
    ("  └ default typefaces", "  └ 既定の書体"),
    ("display language", "表示言語"),
    ("CSL cache", "CSL キャッシュ"),
    ("how it runs", "実行環境"),
    ("{url}: every package is compiled from source here (slow, needs build tools)", "{url}: ここではすべてのパッケージをソースからコンパイルする（遅く、ビルド用のツールも要る）"),
    ("{libs} not found: {pkgs} would install but not load", "{libs} がない: {pkgs} は入っても読み込めない"),
    ("not there", "ない"),
    ("installed (for VS Code's R extension)", "入っている（VS Code の R 拡張機能用）"),
    ("not installed (VS Code's R extension asks for it): {cmd}", "入っていない（VS Code の R 拡張機能が求める）: {cmd}"),
    ("not set (Octavo takes ready-made packages from Posit Package Manager)", "未設定（Octavo は Posit Package Manager のビルド済みを使う）"),
    ("Posit Package Manager (ready-made Linux packages)", "Posit Package Manager（Linux 用のビルド済み）"),
    ("could not check (no ldconfig)", "調べられなかった（ldconfig がない）"),
    ("present", "ある"),
    ("CSL citations (--citeproc built in)", "CSL 引用（--citeproc 内蔵）"),
    ("Typst output (-t typst)", "Typst 出力（-t typst）"),
    ("not found", "見つからない"),
    ("biber (not needed with CSL)", "biber（CSL 運用では不要）"),
    ("built into the Rust octavo", "Rust 版の octavo に内蔵"),
    ("not found (only needed to run a .qmd)", "見つからない（.qmd を実行するときだけ要る）"),
    ("not found (only needed if the .qmd is R)", "見つからない（.qmd を R で書くときだけ要る）"),
    ("not installed", "入っていない"),
    ("not found (sets up .venv for a Python .qmd)", "ない（Python の .qmd に使う .venv を作る）"),
    ("Japanese document class ltjsarticle", "日本語文書クラス ltjsarticle"),
    ("Beamer theme metropolis", "Beamer テーマ metropolis"),
    ("Harano Aji fonts (for LaTeX)", "原ノ味フォント（LaTeX 用）"),
    ("macOS: LuaLaTeX finds the system fonts itself", "macOS: LuaLaTeX はシステムのフォントを自分で探す"),
    ("no typst, so this cannot be checked", "typst がないので確認できない"),
    ("{n} cached", "{n} 件キャッシュ済み"),
    ("Tools", "ツール"),
    ("Analysis (only when you use a .qmd)", "分析（.qmd を使うときだけ）"),
    ("TeX (only when you use LaTeX / Beamer)", "TeX（LaTeX / Beamer を使うときだけ）"),
    ("Formats you can produce", "出力できる形式"),
    ("default", "既定"),
    ("Settings shared with Priorwork and Refolio", "Priorwork・Refolio と共通の設定"),
    ("can be read by other users (chmod 600)", "ほかの利用者にも読める（chmod 600 にする）"),
    ("mode 600", "権限 600"),
    ("file: {path} ({state})", "ファイル: {path}（{state}）"),
    ("AI in the file: {keys} (octavo.toml and OCTAVO_AI_* come first)", "ファイルの AI の設定: {keys}（octavo.toml と OCTAVO_AI_* が先）"),
    ("refolio (text from scanned PDFs): {where}", "refolio（スキャンした PDF の文字）: {where}"),
    ("Typst {version}, built into the Rust octavo", "Typst {version}（Rust 版の octavo に内蔵）"),
    ("installed", "入っている"),
    ("not installed (Quarto needs them to run an R .qmd outside a project): {cmd}", "入っていない（プロジェクトの外で Quarto が R の .qmd を組むのに要る）: {cmd}"),
    ("all load", "すべて読み込める"),
    ("{n} {n|package|packages} built for an older R ({versions}) {n|does|do} not load", "古い R（{versions}）向けのパッケージ {n} 個が読み込めない"),
    ("Windows: LuaLaTeX finds the system fonts itself", "Windows: LuaLaTeX はシステムのフォントを自分で探す"),
    ("Typst can see no CJK font", "Typst から見える日本語フォントがない"),
    ("all there: {names}", "揃っている: {names}"),
    ("missing: {names} (a fallback font is used instead)", "ない: {names}（代わりのフォントで組む）"),
    ("not found (only needed for Word and LaTeX: octavo tool-get pandoc)", "なし（Word と LaTeX にだけ要る: octavo tool-get pandoc）"),
    ("For the analysis ({what}): {cmd}", "分析に使うもの（{what}）: {cmd}"),
    ("To rebuild the R packages built for an older R (projects with renv are not affected):", "古い R 向けの R パッケージを入れ直す（renv を使うプロジェクトには影響しない）:"),
    ("To take ready-made packages on Linux, put this in ~/.Rprofile (renv turns it into the binaries for your Ubuntu):", "Linux でビルド済みのパッケージを使うには、~/.Rprofile に次を書く（renv が、お使いの Ubuntu 用のビルド済みに読み替える）:"),
    ("For LaTeX / Beamer too: {cmd} --with-tex", "LaTeX / Beamer も使うなら: {cmd} --with-tex"),
    ("What to add", "足すもの"),
    ("To install them all: {cmd}", "まとめて入れるなら: {cmd}"),
    ("Every common format (typst / docx) works.", "通常使う形式（typst / docx）はすべて出力できる。"),
    ("environment variable", "環境変数"),
    ("the shared file", "共通の設定ファイル"),
    ("~/.config/octavo/zotero.env (older)", "~/.config/octavo/zotero.env（前の版）"),
    ("{key}: {where}", "{key}: {where}"),
    ("no fc-list, so this cannot be checked", "fc-list がないので確認できない"),
    ("— set OCTAVO_LANG=ja for Japanese", "— 日本語にするなら OCTAVO_LANG=ja"),
    ("— fetch one with e.g. octavo csl get apa", "— octavo csl get apa などで取得できる"),
    ("{n} {n|family|families}", "{n} 系統"),
    ("e.g.", "例:"),
    ("no locale set", "ロケール未設定"),
    ("install TeX to use this (missing: {what})", "TeX を入れれば出力できる（足りない: {what}）"),
    ("install pandoc to use this (missing: {what})", "pandoc を入れれば出力できる（足りない: {what}）"),
    ("missing: {what}", "足りない: {what}"),
    ("For the default typefaces:", "既定の書体を入れるなら:"),
    ("none", "なし"),
    ("For the system libraries R packages load:", "R のパッケージが読み込むシステムのライブラリ:"),
    ("not set", "設定されていない"),
    ("{path} can be read by other users; it should be mode 600 (chmod 600 {path})", "{path} はほかの利用者にも読める。権限は 600 にする（chmod 600 {path}）"),
];

pub(crate) fn ja_of(en: &str) -> Option<&'static str> {
    JA_MESSAGES
        .iter()
        .find(|(k, _)| *k == en)
        .map(|(_, ja)| *ja)
}

pub(crate) fn tr<'a>(en: &'a str, lang: &str) -> &'a str {
    if lang == "ja" {
        ja_of(en).unwrap_or(en)
    } else {
        en
    }
}

static PLURAL_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\|([^{}|]*)\|([^{}|]*)\}(?!\})").unwrap());
static SLOT_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\{)\{(\w+)\}(?!\})").unwrap());

fn slot_value_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn slot_count(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_i64() {
        return Some(n);
    }
    if let Some(u) = v.as_u64() {
        return i64::try_from(u).ok();
    }
    slot_value_str(v).replace(',', "").parse::<i64>().ok()
}

pub(crate) fn tr_slots(en: &str, lang: &str, slots: &Map<String, Value>) -> String {
    let base = tr(en, lang);
    if slots.is_empty() {
        return base.to_string();
    }
    let after_plural = PLURAL_RE
        .replace_all(base, |caps: &fancy_regex::Captures<'_>| {
            let name = caps.get(1).unwrap().as_str();
            let one = caps.get(2).unwrap().as_str();
            let other = caps.get(3).unwrap().as_str();
            match slots.get(name) {
                Some(v) => {
                    let form = if slot_count(v) == Some(1) { one } else { other };
                    form.replace('#', &slot_value_str(v))
                }
                None => caps.get(0).unwrap().as_str().to_string(),
            }
        })
        .into_owned();
    SLOT_RE
        .replace_all(&after_plural, |caps: &fancy_regex::Captures<'_>| {
            let name = caps.get(1).unwrap().as_str();
            match slots.get(name) {
                Some(v) => slot_value_str(v),
                None => caps.get(0).unwrap().as_str().to_string(),
            }
        })
        .into_owned()
}

pub(crate) fn tr_pairs(en: &str, lang: &str, slots: &[(&str, &str)]) -> String {
    let mut map = Map::with_capacity(slots.len());
    for &(k, v) in slots {
        map.insert(k.to_string(), Value::String(v.to_string()));
    }
    tr_slots(en, lang, &map)
}

// ---------------------------------------------------------------- shared file/config helpers

pub(crate) fn load_config(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<Config, &'static str> {
    let owned: PathBuf;
    let target: Option<&Path> = match (config_arg, cwd) {
        (Some(p), Some(dir)) if !p.is_absolute() => {
            owned = dir.join(p);
            Some(&owned)
        }
        (Some(p), _) => Some(p),
        (None, Some(dir)) => Some(dir),
        (None, None) => None,
    };
    config::load(target).map_err(|_| "config::load refused")
}

pub(crate) fn read_text_universal(path: &Path) -> Result<String, &'static str> {
    let bytes = fs::read(path).map_err(|_| "cannot read manuscript file")?;
    let s = String::from_utf8(bytes).map_err(|_| "non-UTF-8 manuscript file")?;
    if s.contains('\r') {
        Ok(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Ok(s)
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ---------------------------------------------------------------- execution entry points

/// Execute a parsed native `--json` command using the current working directory and environment
/// language. Returns `Ok((stdout, exit_code))` or `Err(reason)` to hand off to Python.
pub fn run(cmd: &Command) -> Result<(String, ExitCode), &'static str> {
    let lang = crate::i18n::language();
    let (out, code) = run_with(cmd, None, lang)?;
    Ok((out, ExitCode::from(code)))
}

/// Execute a parsed native `--json` command with an explicit working directory (for in-process
/// tests) and language (`"en"` or `"ja"`).
pub fn run_with(
    cmd: &Command,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    match cmd {
        Command::Documents { config } => run_documents(config.as_deref(), cwd),
        Command::Config { config, doc } => run_config(config.as_deref(), doc.as_deref(), cwd, lang),
        Command::Values { config } => run_values(config.as_deref(), cwd, lang),
        Command::ValuesText { config, unused } => {
            run_values_text(config.as_deref(), cwd, lang, *unused)
        }
        Command::Analysis { config } => run_analysis(config.as_deref(), cwd),
        Command::Checkbib { config } => run_checkbib(config.as_deref(), cwd, lang),
        Command::CheckbibText {
            config,
            list,
            unused,
        } => run_checkbib_text(config.as_deref(), cwd, lang, *list, *unused),
        Command::Check {
            config,
            strict,
            verbose,
            anonymous,
            json,
        } => crate::audit::run_text(
            config.as_deref(),
            cwd,
            lang,
            *strict,
            *verbose,
            *anonymous,
            *json,
        ),
        Command::LintText { config } => crate::lint::run_text(config.as_deref(), cwd, lang),
        Command::Migrate { config } => run_migrate(config.as_deref(), cwd, lang),
    }
}

// ---------------------------------------------------------------- `octavo documents --json`

fn run_documents(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let mut rows: Vec<Value> = Vec::with_capacity(cfg.documents.len());

    for d in &cfg.documents {
        let view = cfg
            .for_document(d)
            .map_err(|_| "config::for_document refused")?;
        let exists = d.src.is_file();
        let mut handouts = false;
        let mut parts: Vec<Value> = Vec::new();
        // Per backend, the line ranges its PDF leaves out (the preview does not search them).
        let mut hidden = Map::new();
        if exists {
            let text = read_text_universal(&d.src)?;
            for name in config::backend_names() {
                let b = config::backend_attrs(name).ok_or("config: unknown backend")?;
                let keep = crate::build::keep_for(b, &d.profile, false);
                let keep: HashSet<&str> = keep.iter().map(String::as_str).collect();
                let spans = md::hidden_spans(&text, &keep, b.keeps_notes)
                    .into_iter()
                    .map(|(a, z)| serde_json::json!([a, z]))
                    .collect();
                hidden.insert(name.to_string(), Value::Array(spans));
            }
        }


        if d.sessions && exists {
            let text = read_text_universal(&d.src)?;
            handouts = d.profile == "handout" && md::has_session_markers(&text);
            for (key, title, start, end) in md::section_spans(&text) {
                let mut part = Map::new();
                part.insert("name".into(), Value::String(format!("{}-{key}", d.name)));
                part.insert("key".into(), Value::String(key));
                part.insert("title".into(), Value::String(title));
                part.insert("start_line".into(), Value::Number((start as u64).into()));
                part.insert("end_line".into(), Value::Number((end as u64).into()));
                parts.push(Value::Object(part));
            }
        }

        let mut row = Map::new();
        row.insert("name".into(), Value::String(d.name.clone()));
        row.insert("src".into(), Value::String(path_str(&d.src)));
        row.insert("rel".into(), Value::String(cfg.rel(&d.src)));
        row.insert(
            "appendix".into(),
            d.appendix
                .as_ref()
                .map_or(Value::Null, |p| Value::String(path_str(p))),
        );
        row.insert("profile".into(), Value::String(d.profile.clone()));
        row.insert(
            "targets".into(),
            Value::Array(d.targets.iter().cloned().map(Value::String).collect()),
        );
        row.insert(
            "outputs".into(),
            Value::Array(d.outputs().into_iter().map(Value::String).collect()),
        );
        row.insert("sessions".into(), Value::Bool(d.sessions));
        row.insert(
            "layout".into(),
            Value::String(if d.profile == "paper" { "own" } else { "builtin" }.into()),
        );
        row.insert("split_slides".into(), Value::Bool(d.sessions));
        row.insert("exists".into(), Value::Bool(exists));
        row.insert("parts".into(), Value::Array(parts));
        row.insert("handouts".into(), Value::Bool(handouts));
        row.insert(
            "translation_of".into(),
            d.translation_of
                .as_ref()
                .map_or(Value::Null, |s| Value::String(s.clone())),
        );
        row.insert(
            "lang".into(),
            view.values.get("lang").cloned().unwrap_or(Value::Null),
        );
        row.insert("hidden".into(), Value::Object(hidden));
        rows.push(Value::Object(row));
    }

    let mut top = Map::new();
    top.insert("root".into(), Value::String(path_str(&cfg.root)));
    top.insert(
        "config".into(),
        cfg.source
            .as_ref()
            .map_or(Value::Null, |p| Value::String(path_str(p))),
    );
    top.insert("documents".into(), Value::Array(rows));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}

// ---------------------------------------------------------------- `octavo config [--doc] --json`

struct Knob {
    key: &'static str,
    section: &'static str,
    kind: &'static str,
    label: &'static str,
    choices: &'static [Option<&'static str>],
    docs: &'static [&'static str],
    project: bool,
}

const SLIDE_DOCS: &[&str] = &["slides", "handout"];
const SLIDE_AND_PAPER: &[&str] = &["slides", "handout", "paper"];
const SLIDE_AND_POSTER: &[&str] = &["slides", "handout", "poster"];
const ALL_DOCS: &[&str] = &["paper", "slides", "handout", "poster"];

const CSL_CHOICES: &[Option<&str>] = &[
    Some("chicago-author-date"),
    Some("apa"),
    Some("american-political-science-association"),
    Some("american-sociological-association"),
    Some("modern-language-association"),
    Some("chicago-note-bibliography"),
    Some("american-medical-association"),
    Some("ieee"),
    Some("vancouver"),
    Some("nature"),
];

const JA_FORM_CHOICES: &[&str] = &["standard", "fullwidth", "period"];
const JA_FORM_SAMPLES: &[&str] = &[
    "山田太郎・田中花子（2020）「題」『誌名』12（3）: 1\u{2013}20.",
    "山田太郎・田中花子（2020）「題」『誌名』12巻3号、1\u{2013}20頁。",
    "山田太郎・田中花子．2020．「題」『誌名』12巻3号、1\u{2013}20頁。",
];

const KNOBS: &[Knob] = &[
    Knob {
        key: "lang",
        section: "document",
        kind: "choice",
        label: "Language of the documents",
        choices: &[Some("ja"), Some("en")],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "reference_section_title",
        section: "citations",
        kind: "text",
        label: "Heading of the reference list",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "csl",
        section: "citations",
        kind: "suggest",
        label: "Citation style (CSL)",
        choices: CSL_CHOICES,
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "zotero_collection",
        section: "literature",
        kind: "collections",
        label: "Main Zotero collection (the .bib)",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "zotero_linked",
        section: "literature",
        kind: "collections",
        label: "Linked Zotero collections (surveys)",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "zotero_write",
        section: "literature",
        kind: "bool",
        label: "Let octavo bib tidy change the Zotero collection",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "ai_url",
        section: "ai",
        kind: "text",
        label: "AI address (OpenAI-compatible, e.g. http://localhost:11434/v1)",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "ai_model",
        section: "ai",
        kind: "text",
        label: "AI model",
        choices: &[],
        docs: &[],
        project: true,
    },
    Knob {
        key: "writing",
        section: "writing",
        kind: "packs",
        label: "Writing rule packs (general first)",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "writing_off",
        section: "writing",
        kind: "list",
        label: "Writing rules turned off",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "outputs",
        section: "document",
        kind: "multi",
        label: "What to make",
        choices: &[], // filled from config::output_names()
        docs: ALL_DOCS,
        project: false,
    },
    Knob {
        key: "sessions",
        section: "document",
        kind: "bool",
        label: "Made of sessions (one deck each)",
        choices: &[],
        docs: ALL_DOCS,
        project: false,
    },
    Knob {
        key: "slides_select",
        section: "slides",
        kind: "choice",
        label: "What goes on the slides",
        choices: &[Some("all"), Some("marked")],
        docs: SLIDE_AND_PAPER,
        project: false,
    },
    Knob {
        key: "appendix_separate",
        section: "document",
        kind: "bool",
        label: "Appendix as a separate PDF",
        choices: &[],
        docs: &["paper", "handout"],
        project: true,
    },
    Knob {
        key: "appendix_after_references",
        section: "document",
        kind: "bool",
        label: "Appendix after the reference list",
        choices: &[],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "crossref_numbering",
        section: "document",
        kind: "choice",
        label: "Numbers of figures and tables",
        choices: &[None, Some("document"), Some("section")],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "slides_bibliography",
        section: "slides",
        kind: "choice",
        label: "References of the slides",
        choices: &[None, Some("slide"), Some("sheet"), Some("both"), Some("off")],
        docs: SLIDE_AND_PAPER,
        project: true,
    },
    Knob {
        key: "slides_aspect",
        section: "slides",
        kind: "choice",
        label: "Aspect ratio",
        choices: &[Some("16-9"), Some("4-3")],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slides_accent",
        section: "slides",
        kind: "color",
        label: "Accent colour",
        choices: &[],
        docs: SLIDE_AND_POSTER,
        project: true,
    },
    Knob {
        key: "slides_running_header",
        section: "slides",
        kind: "bool",
        label: "Section name in the top-left corner",
        choices: &[],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slides_section_slides",
        section: "slides",
        kind: "bool",
        label: "Divider slide for each section",
        choices: &[],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slides_numbering",
        section: "slides",
        kind: "choice",
        label: "Heading numbers",
        choices: &[None, Some("1."), Some("1.1")],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slide_level",
        section: "slides",
        kind: "int",
        label: "Heading level of one slide (# count; empty = from the manuscript)",
        choices: &[],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "slide_deeper_headings",
        section: "slides",
        kind: "choice",
        label: "Headings deeper than a slide (subheading = inside it, slide = one each)",
        choices: &[Some("subheading"), Some("slide")],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "citations_by_language",
        section: "citations",
        kind: "bool",
        label: "Japanese and English works in their own forms",
        choices: &[],
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "japanese_citation_form",
        section: "citations",
        kind: "choice",
        label: "Form of Japanese works",
        choices: &[], // filled from JA_FORM_CHOICES / JA_FORM_SAMPLES
        docs: ALL_DOCS,
        project: true,
    },
    Knob {
        key: "date_format",
        section: "document",
        kind: "suggest",
        label: "Date format",
        choices: &[
            Some("%Y年%-m月%-d日"),
            Some("%Y-%m-%d"),
            Some("%B %-d, %Y"),
            Some("%-d %B %Y"),
        ],
        docs: SLIDE_DOCS,
        project: true,
    },
    Knob {
        key: "first_section",
        section: "handout",
        kind: "int",
        label: "Number of the first section",
        choices: &[],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "toc",
        section: "handout",
        kind: "bool",
        label: "Table of contents",
        choices: &[],
        docs: &["handout"],
        project: false,
    },
    Knob {
        key: "pagebreak",
        section: "handout",
        kind: "choice",
        label: "New page at",
        choices: &[Some("session"), Some("section"), None],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "font",
        section: "handout",
        kind: "text",
        label: "Body font",
        choices: &[],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "fontsize",
        section: "handout",
        kind: "choice",
        label: "Font size",
        choices: &[Some("10pt"), Some("10.5pt"), Some("11pt"), Some("12pt")],
        docs: &["handout"],
        project: true,
    },
    Knob {
        key: "poster_size",
        section: "poster",
        kind: "suggest",
        label: "Paper size",
        choices: &[Some("a0"), Some("a1"), Some("a2"), Some("b0"), Some("b1")],
        docs: &["poster"],
        project: true,
    },
    Knob {
        key: "poster_select",
        section: "poster",
        kind: "choice",
        label: "What goes on the poster",
        choices: &[Some("all"), Some("marked")],
        docs: &["poster", "paper", "handout"],
        project: false,
    },
    Knob {
        key: "poster_orientation",
        section: "poster",
        kind: "choice",
        label: "Orientation",
        choices: &[Some("portrait"), Some("landscape")],
        docs: &["poster"],
        project: true,
    },
    Knob {
        key: "poster_grid",
        section: "poster",
        kind: "suggest",
        label: "Grid (columns x rows)",
        choices: &[Some("2x3"), Some("3x2"), Some("3x3"), Some("2x4")],
        docs: &["poster"],
        project: true,
    },
    Knob {
        key: "word_limit",
        section: "limits",
        kind: "int",
        label: "Word limit (text)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
    Knob {
        key: "char_limit",
        section: "limits",
        kind: "int",
        label: "Character limit (text)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
    Knob {
        key: "abstract_word_limit",
        section: "limits",
        kind: "int",
        label: "Word limit (abstract)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
    Knob {
        key: "abstract_char_limit",
        section: "limits",
        kind: "int",
        label: "Character limit (abstract)",
        choices: &[],
        docs: &["paper"],
        project: true,
    },
];

fn section_label(section: &str) -> &'static str {
    match section {
        "document" => "Documents",
        "citations" => "Citations",
        "handout" => "PDF (built-in layout)",
        "slides" => "Slides",
        "poster" => "Poster",
        "limits" => "Submission limits",
        "writing" => "Writing",
        "ai" => "AI",
        "literature" => "Zotero",
        _ => "",
    }
}

fn has_user_jaforms_override() -> bool {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.is_some_and(|b| {
        b.join("octavo/templates/citations/japanese-forms.json")
            .is_file()
    })
}

fn choices_and_samples(k: &Knob) -> (Vec<Value>, Vec<Value>) {
    if k.key == "japanese_citation_form" {
        let choices = JA_FORM_CHOICES
            .iter()
            .map(|s| Value::String((*s).to_string()))
            .collect();
        let samples = JA_FORM_SAMPLES
            .iter()
            .map(|s| Value::String((*s).to_string()))
            .collect();
        return (choices, samples);
    }
    if k.key == "outputs" {
        let choices = config::output_names()
            .into_iter()
            .map(|s| Value::String(s.to_string()))
            .collect();
        return (choices, Vec::new());
    }
    let choices = k
        .choices
        .iter()
        .map(|c| c.map_or(Value::Null, |s| Value::String(s.to_string())))
        .collect();
    (choices, Vec::new())
}

fn confedit_show(cfg: &Config, doc: Option<&Document>, lang: &str) -> Result<Vec<Value>, &'static str> {
    let mut rows = Vec::new();
    if let Some(doc) = doc {
        let view = cfg
            .for_document(doc)
            .map_err(|_| "config::for_document refused")?;
        for k in KNOBS {
            if !k.docs.contains(&doc.profile.as_str()) {
                continue;
            }
            let (mut value, mut default) = match k.key {
                "outputs" => (
                    Value::Array(doc.outputs().into_iter().map(Value::String).collect()),
                    Value::Array(
                        doc.config_outputs()
                            .into_iter()
                            .map(Value::String)
                            .collect(),
                    ),
                ),
                "sessions" => (Value::Bool(doc.sessions), Value::Bool(false)),
                _ => (
                    view.values.get(k.key).cloned().unwrap_or(Value::Null),
                    cfg.values.get(k.key).cloned().unwrap_or(Value::Null),
                ),
            };
            if k.key == "toc" {
                if value.is_null() {
                    value = Value::Bool(doc.sessions);
                }
                if default.is_null() {
                    default = Value::Bool(doc.sessions);
                }
            }
            let (choices, samples) = choices_and_samples(k);
            let explicit = view.doc_explicit.contains(k.key)
                || (k.key == "outputs" && view.doc_explicit.contains("targets"));

            let mut row = Map::new();
            row.insert("key".into(), Value::String(k.key.into()));
            row.insert("section".into(), Value::String(k.section.into()));
            row.insert(
                "section_label".into(),
                Value::String(tr(section_label(k.section), lang).into()),
            );
            row.insert("label".into(), Value::String(tr(k.label, lang).into()));
            row.insert("kind".into(), Value::String(k.kind.into()));
            row.insert("choices".into(), Value::Array(choices));
            row.insert("samples".into(), Value::Array(samples));
            row.insert("value".into(), value);
            row.insert("default".into(), default);
            row.insert("explicit".into(), Value::Bool(explicit));
            rows.push(Value::Object(row));
        }
        return Ok(rows);
    }

    for k in KNOBS {
        if !k.project {
            continue;
        }
        let (choices, samples) = choices_and_samples(k);
        let value = cfg
            .values
            .get(k.key)
            .cloned()
            .ok_or("missing project config key")?;
        let default = config::default_value(k.key).cloned().unwrap_or(Value::Null);
        let explicit = cfg.explicit.contains(k.key);

        let mut row = Map::new();
        row.insert("key".into(), Value::String(k.key.into()));
        row.insert("section".into(), Value::String(k.section.into()));
        row.insert(
            "section_label".into(),
            Value::String(tr(section_label(k.section), lang).into()),
        );
        row.insert("label".into(), Value::String(tr(k.label, lang).into()));
        row.insert("kind".into(), Value::String(k.kind.into()));
        row.insert("choices".into(), Value::Array(choices));
        row.insert("samples".into(), Value::Array(samples));
        row.insert("value".into(), value);
        row.insert("default".into(), default);
        row.insert("explicit".into(), Value::Bool(explicit));
        rows.push(Value::Object(row));
    }
    Ok(rows)
}

fn run_config(
    config_arg: Option<&Path>,
    doc_name: Option<&str>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    if has_user_jaforms_override() {
        return Err("user japanese-forms.json override present");
    }
    let cfg = load_config(config_arg, cwd)?;
    let doc = match doc_name {
        Some(name) => Some(cfg.document(name).map_err(|_| "config::document refused")?),
        None => None,
    };
    let path = match &doc {
        Some(d) => d.src.clone(),
        None => cfg.source.clone().ok_or("missing config source")?,
    };
    let rows = confedit_show(&cfg, doc.as_ref(), lang)?;

    let mut top = Map::new();
    top.insert("config".into(), Value::String(path_str(&path)));
    top.insert(
        "document".into(),
        doc.map_or(Value::Null, |d| Value::String(d.name)),
    );
    top.insert("settings".into(), Value::Array(rows));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}

// ---------------------------------------------------------------- `octavo values --json`

/// Port of `octavo/inputs.py::PREFIX`: `([A-Za-z][A-Za-z0-9_-]+):(?![/\\]{2})(.*)\Z`.
fn split_input_prefix(pat: &str) -> Option<(&str, &str)> {
    let (name, rest) = pat.split_once(':')?;
    let bytes = name.as_bytes();
    if bytes.len() < 2
        || !bytes[0].is_ascii_alphabetic()
        || !bytes[1..]
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let rb = rest.as_bytes();
    if rb.len() >= 2 && matches!(rb[0], b'/' | b'\\') && matches!(rb[1], b'/' | b'\\') {
        return None;
    }
    Some((name, rest.trim_start_matches('/')))
}

pub(crate) fn input_env_name(name: &str) -> String {
    let mut out = String::from("OCTAVO_INPUT_");
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else {
            out.push('_');
        }
    }
    out
}

static INPUT_NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z][A-Za-z0-9_-]+\z").unwrap());

pub(crate) fn declared_inputs(cfg: &Config) -> Result<HashMap<String, PathBuf>, &'static str> {
    let mut out = HashMap::new();
    let Some(raw) = cfg.values.get("inputs").and_then(Value::as_object) else {
        return Ok(out);
    };
    for (name, where_val) in raw {
        if !INPUT_NAME_RE.is_match(name) {
            continue;
        }
        let Some(where_str) = where_val.as_str() else {
            continue;
        };
        if py_strip(where_str).is_empty() {
            continue;
        }
        let env_val = env::var(input_env_name(name)).unwrap_or_default();
        let env_trimmed = py_strip(&env_val);
        let chosen = if env_trimmed.is_empty() {
            where_str
        } else {
            env_trimmed
        };
        if chosen.starts_with('~') {
            return Err("tilde expansion in inputs");
        }
        let mut p = PathBuf::from(chosen);
        if !p.is_absolute() {
            p = cfg.root.join(p);
        }
        let packed = cfg.root.join("inputs").join(name);
        if env_trimmed.is_empty() && packed.is_dir() {
            p = packed;
        }
        let resolved = config::py_resolve(&p).map_err(|_| "cannot resolve input path")?;
        out.insert(name.clone(), resolved);
    }
    Ok(out)
}

fn has_glob_magic(s: &str) -> bool {
    s.contains('*') || s.contains('?') || s.contains('[')
}

/// Port of `pathlib.PurePath.stem`.
pub(crate) fn py_stem(p: &Path) -> String {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(i) = name.rfind('.')
        && i > 0
        && i + 1 < name.len()
    {
        return name[..i].to_string();
    }
    name
}

#[derive(Debug, Clone)]
pub(crate) struct AnalysisUnit {
    pub(crate) src: PathBuf,
    pub(crate) deps: Vec<PathBuf>,
    pub(crate) manual: bool,
    pub(crate) unmatched: Vec<(String, &'static str)>,
}

fn expand_analysis_pats(
    cfg: &Config,
    known: &HashMap<String, PathBuf>,
    pats: &[String],
    mut unmatched: Option<&mut Vec<(String, &'static str)>>,
) -> Result<Vec<PathBuf>, &'static str> {
    let mut out = Vec::new();
    for pat in pats {
        let s = pat.as_str();
        let (base, s_in): (&Path, &str) = if let Some((name, rest)) = split_input_prefix(s) {
            let Some(in_root) = known.get(name) else {
                if let Some(u) = unmatched.as_deref_mut() {
                    u.push((s.to_string(), "no-input"));
                }
                continue;
            };
            if !in_root.is_dir() {
                if let Some(u) = unmatched.as_deref_mut() {
                    u.push((s.to_string(), "no-folder"));
                }
                let resolved = config::py_resolve(&in_root.join(rest))
                    .map_err(|_| "cannot resolve analysis path")?;
                out.push(resolved);
                continue;
            }
            (in_root.as_path(), rest)
        } else {
            (cfg.root.as_path(), s)
        };

        let got: Vec<PathBuf> = if has_glob_magic(s_in) {
            let matched = config::py_glob(base, s_in).map_err(|_| "cannot glob analysis path")?;
            let mut hits = Vec::new();
            for p in matched {
                let fname = p
                    .file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default();
                if fname.starts_with('.') {
                    continue;
                }
                hits.push(config::py_resolve(&p).map_err(|_| "cannot resolve analysis glob hit")?);
            }
            out.extend(hits.iter().cloned());
            hits
        } else {
            let resolved =
                config::py_resolve(&base.join(s_in)).map_err(|_| "cannot resolve analysis path")?;
            out.push(resolved.clone());
            if resolved.exists() {
                vec![resolved]
            } else {
                Vec::new()
            }
        };

        let whole = match s_in.rsplit_once('/') {
            Some((dir_part, last_part)) => {
                (last_part == "*" || last_part == "**")
                    && !has_glob_magic(dir_part)
                    && base.join(dir_part).is_dir()
            }
            None => false,
        };
        if got.is_empty()
            && !whole
            && let Some(u) = unmatched.as_deref_mut()
        {
            u.push((s.to_string(), "nothing"));
        }
    }
    Ok(out)
}

static QMD_FM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---[ \t]*\n(.*?)\n---[ \t]*(?:\n|\z)").unwrap());
static QMD_OCTAVO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\Aoctavo\s*:\s*\z").unwrap());
static QMD_ITEM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\s*-\s+(.*)\z").unwrap());
static QMD_KV_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\s+(manual|deps)\s*:\s*(.*)\z").unwrap());

/// Port of `octavo/analysis.py::qmd_settings`.
fn qmd_settings(src: &Path) -> (Option<bool>, Vec<String>) {
    let Ok(text) = read_text_universal(src) else {
        return (None, Vec::new());
    };
    let trimmed = text.trim_start_matches('\u{feff}');
    let Some(caps) = QMD_FM_RE.captures(trimmed) else {
        return (None, Vec::new());
    };
    let mut manual: Option<bool> = None;
    let mut deps: Vec<String> = Vec::new();
    let mut inside = false;
    let mut key: Option<&str> = None;

    for raw in caps[1].split('\n') {
        if py_strip(raw).is_empty() || raw.trim_start_matches(is_py_ws).starts_with('#') {
            continue;
        }
        if !raw.chars().next().is_some_and(is_py_ws) {
            inside = QMD_OCTAVO_RE.is_match(raw);
            key = None;
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(item) = QMD_ITEM_RE.captures(raw)
            && key == Some("deps")
        {
            deps.push(
                py_strip(&item[1])
                    .trim_matches(['"', '\''])
                    .to_string(),
            );
            continue;
        }
        let Some(kv) = QMD_KV_RE.captures(raw) else {
            continue;
        };
        let k = kv.get(1).unwrap().as_str();
        let val = py_strip(kv.get(2).unwrap().as_str());
        key = Some(k);
        if k == "manual" {
            let low = val.to_lowercase();
            manual = Some(low == "true" || low == "yes");
        } else if val.starts_with('[') {
            deps = val
                .trim_matches(['[', ']'])
                .split(',')
                .filter(|x| !py_strip(x).is_empty())
                .map(|x| py_strip(x).trim_matches(['"', '\'']).to_string())
                .collect();
        } else if !val.is_empty() {
            deps = vec![val.trim_matches(['"', '\'']).to_string()];
        }
    }
    (manual, deps)
}

fn value_string_list(v: Option<&Value>) -> Result<Vec<String>, &'static str> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or("non-string analysis pattern")?;
                out.push(s.to_string());
            }
            Ok(out)
        }
        _ => Err("non-list analysis deps"),
    }
}

fn dedup_preserve_order<T: Eq + std::hash::Hash + Clone>(items: Vec<T>) -> Vec<T> {
    let mut seen = HashSet::with_capacity(items.len());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

/// Port of `octavo/analysis.py::units`.
pub(crate) fn analysis_units(cfg: &Config) -> Result<Vec<AnalysisUnit>, &'static str> {
    let analysis = match cfg.values.get("analysis") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(arr)) => arr,
        _ => return Err("non-list analysis setting"),
    };
    let known = declared_inputs(cfg)?;
    let common_pats = value_string_list(cfg.values.get("analysis_deps"))?;
    let mut missing_common: Vec<(String, &'static str)> = Vec::new();
    let common = expand_analysis_pats(cfg, &known, &common_pats, Some(&mut missing_common))?;

    // Preserve first-seen insertion order like Python's `dict`, updating in-place on override.
    let mut found: Vec<(PathBuf, AnalysisUnit, bool)> = Vec::new();
    let mut index: HashMap<PathBuf, usize> = HashMap::new();

    for item in analysis {
        let (src_pat, dep_pats, manual) = match item {
            Value::String(s) => (s.as_str(), Vec::new(), false),
            Value::Object(m) => {
                let Some(src) = m.get("src").and_then(Value::as_str) else {
                    return Err("invalid analysis entry");
                };
                let manual = match m.get("manual") {
                    None => false,
                    Some(Value::Bool(b)) => *b,
                    _ => return Err("invalid analysis manual flag"),
                };
                let deps = value_string_list(m.get("deps"))?;
                (src, deps, manual)
            }
            _ => return Err("invalid analysis entry"),
        };

        let explicit = !has_glob_magic(src_pat);
        let mut missing: Vec<(String, &'static str)> = Vec::new();
        let extra = expand_analysis_pats(cfg, &known, &dep_pats, Some(&mut missing))?;
        let src_list = [src_pat.to_string()];
        for p in expand_analysis_pats(cfg, &known, &src_list, None)? {
            if let Some(&idx) = index.get(&p)
                && (found[idx].2 || !explicit)
            {
                continue;
            }
            let mut m_flag = manual;
            let mut d = extra.clone();
            let mut gone = missing.clone();
            if !explicit {
                let (own_manual, own_deps) = qmd_settings(&p);
                if let Some(om) = own_manual {
                    m_flag = om;
                }
                if !own_deps.is_empty() {
                    let expanded = expand_analysis_pats(cfg, &known, &own_deps, Some(&mut gone))?;
                    d.extend(expanded);
                }
            }
            let mut all_deps = Vec::with_capacity(common.len() + d.len());
            all_deps.extend(common.iter().cloned());
            all_deps.extend(d);
            let mut all_unmatched = Vec::with_capacity(missing_common.len() + gone.len());
            all_unmatched.extend(missing_common.iter().cloned());
            all_unmatched.extend(gone);
            let unit = AnalysisUnit {
                src: p.clone(),
                deps: dedup_preserve_order(all_deps),
                manual: m_flag,
                unmatched: dedup_preserve_order(all_unmatched),
            };
            if let Some(&idx) = index.get(&p) {
                found[idx] = (p, unit, explicit);
            } else {
                index.insert(p.clone(), found.len());
                found.push((p, unit, explicit));
            }
        }
    }

    Ok(found.into_iter().map(|(_, u, _)| u).collect())
}

/// Port of `octavo/analysis.py::orphan_results`.
pub(crate) fn orphan_results(cfg: &Config, values_dir: &Path) -> Result<Vec<String>, &'static str> {
    let analysis = match cfg.values.get("analysis") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(arr)) => arr,
        _ => return Err("non-list analysis setting"),
    };
    if analysis.is_empty() {
        return Ok(Vec::new());
    }
    let stems: HashSet<String> = analysis_units(cfg)?
        .into_iter()
        .map(|u| py_stem(&u.src))
        .collect();
    let orphans = val_loader::files(values_dir)
        .into_iter()
        .filter(|p| !stems.contains(&py_stem(p)))
        .map(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect();
    Ok(orphans)
}

fn has_unported_str_value(v: &Value) -> bool {
    match v {
        Value::Object(_) => true,
        Value::Array(items) => items
            .iter()
            .any(|x| matches!(x, Value::Object(_) | Value::Array(_))),
        _ => false,
    }
}

pub(crate) fn render_values_warning(msg: &val_loader::Msg, lang: &str) -> String {
    let prefix = format!("{}{} ", tr("[values]", lang), tr("[warning]", lang));
    format!("{prefix}{}", tr_slots(&msg.text, lang, &msg.slots))
}

/// What `octavo values` works out from the values files and the manuscripts. Shared by the
/// `--json` output and the text output (`run_values_text`).
struct ValuesReport {
    values_dir: String,
    /// `(name, rendered text, source file, note)` in the order the values files give them.
    values: Vec<(String, String, String, String)>,
    /// Warnings from loading the values files, already in the display language.
    warnings: Vec<String>,
    /// Name -> the labels (document names, `name(appendix)`) of the places that use it.
    referenced: Map<String, Value>,
    missing: Vec<String>,
    unused: Vec<String>,
    orphans: Vec<String>,
    placeholder: Vec<String>,
    /// How many `*.json` files the values folder has (`valmod.files`).
    files: usize,
}

/// Labels of the places a name is used in (`refs.get(k, [])` in Python).
fn referenced_labels(refs: &Map<String, Value>, name: &str) -> Vec<String> {
    match refs.get(name) {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn values_report(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<ValuesReport, &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let values_dir_str = cfg
        .values
        .get("values_dir")
        .and_then(Value::as_str)
        .ok_or("missing values_dir")?;
    let values_dir = Path::new(values_dir_str);
    let value_float_format = cfg
        .values
        .get("value_float_format")
        .and_then(Value::as_str)
        .ok_or("non-string value_float_format")?
        .to_string();
    let value_thousands_sep = cfg
        .values
        .get("value_thousands_sep")
        .is_some_and(py_truthy);

    let loaded = val_loader::load_ordered_strict(values_dir)
        .map_err(|()| "unreadable or invalid values JSON")?;
    let vals = loaded.values;
    let warn_msgs = loaded.warnings;

    for (_, v) in &vals {
        if has_unported_str_value(&v.value) {
            return Err("complex JSON value in values file");
        }
    }

    let val_cfg = prep_values::Config {
        values_dir: values_dir.to_path_buf(),
        value_thousands_sep,
        value_float_format,
    };

    let mut refs: Map<String, Value> = Map::new();
    for (name, src, is_appendix) in cfg.sources() {
        let label = if is_appendix {
            format!("{name}({})", tr("appendix", lang))
        } else {
            name
        };
        let text = read_text_universal(&src)?;
        for k in prep_values::referenced(&text) {
            let entry = refs.entry(k).or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(list) = entry {
                list.push(Value::String(label.clone()));
            }
        }
    }

    let val_names: HashSet<&str> = vals.iter().map(|(k, _)| k.as_str()).collect();
    let mut missing: Vec<String> = refs
        .keys()
        .filter(|k| !val_names.contains(k.as_str()))
        .cloned()
        .collect();
    missing.sort();

    let mut unused: Vec<String> = vals
        .iter()
        .filter(|(k, _)| !refs.contains_key(k))
        .map(|(k, _)| k.clone())
        .collect();
    unused.sort();

    let orphans = orphan_results(&cfg, values_dir)?;
    let placeholder = val_loader::placeholder_files(values_dir);
    let files = val_loader::files(values_dir).len();
    let warnings: Vec<String> = warn_msgs
        .iter()
        .map(|m| render_values_warning(m, lang))
        .collect();

    let values = vals
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                prep_values::render(v, "", &val_cfg),
                v.source.clone(),
                v.note.clone(),
            )
        })
        .collect();

    Ok(ValuesReport {
        values_dir: values_dir_str.to_string(),
        values,
        warnings,
        referenced: refs,
        missing,
        unused,
        orphans,
        placeholder,
        files,
    })
}

fn run_values(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let r = values_report(config_arg, cwd, lang)?;

    let mut vals_obj = Map::with_capacity(r.values.len());
    for (k, text, source, note) in &r.values {
        let mut entry = Map::new();
        entry.insert("text".into(), Value::String(text.clone()));
        entry.insert("source".into(), Value::String(source.clone()));
        entry.insert("note".into(), Value::String(note.clone()));
        vals_obj.insert(k.clone(), Value::Object(entry));
    }

    let exit_code = if r.missing.is_empty() { 0 } else { 1 };

    let mut top = Map::new();
    top.insert("values_dir".into(), Value::String(r.values_dir));
    top.insert("values".into(), Value::Object(vals_obj));
    top.insert("referenced".into(), Value::Object(r.referenced));
    top.insert(
        "missing".into(),
        Value::Array(r.missing.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "unused".into(),
        Value::Array(r.unused.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "orphans".into(),
        Value::Array(r.orphans.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "placeholder".into(),
        Value::Array(r.placeholder.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "warnings".into(),
        Value::Array(r.warnings.into_iter().map(Value::String).collect()),
    );

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, exit_code))
}

/// `octavo check values` / `octavo values` without `--json`: port of `cli.py::cmd_values`'s
/// text branch (and `cmd_check` for `values`). Every line is `print`ed in Python, so each one
/// ends with a newline; the `'\n' + …` lines start with one blank line.
fn run_values_text(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
    unused_flag: bool,
) -> Result<(String, u8), &'static str> {
    let r = values_report(config_arg, cwd, lang)?;
    let sep = if lang == "ja" { "、" } else { ", " };
    let mut out = String::new();

    for w in &r.warnings {
        let _ = writeln!(out, "{w}");
    }
    if !r.placeholder.is_empty() {
        let slots = slot_map(&[
            ("files", Value::String(r.placeholder.join(sep))),
            ("n", Value::from(r.placeholder.len())),
        ]);
        let _ = writeln!(
            out,
            "{} {}",
            tr("[placeholder]", lang),
            tr_slots(
                "{files} {n|is|are} still the starter values octavo wrote.",
                lang,
                &slots
            )
        );
        let _ = writeln!(
            out,
            "  {}\n",
            tr(
                "Building now would put fake numbers in the text -> octavo analysis run",
                lang
            )
        );
    }
    let slots = slot_map(&[
        ("n", Value::from(r.values.len())),
        ("path", Value::String(r.values_dir.clone())),
        ("files", Value::from(r.files)),
    ]);
    let _ = writeln!(
        out,
        "{}\n",
        tr_slots(
            "{n} {n|value|values} in {path} ({files} {files|file|files})",
            lang,
            &slots
        )
    );

    let mut sorted = r.values.clone();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, text, source, note) in &sorted {
        let labels = referenced_labels(&r.referenced, k);
        let where_ = if labels.is_empty() {
            "—".to_string()
        } else {
            labels.join(sep)
        };
        let note = if note.is_empty() {
            String::new()
        } else {
            format!("  « {note} »")
        };
        let _ = writeln!(
            out,
            "  {k:<24} {text:>14}   {source} -> {where_}{note}"
        );
    }

    if !r.missing.is_empty() {
        let _ = writeln!(
            out,
            "\n{}",
            tr("in the text but with no value (left as they are):", lang)
        );
        for k in &r.missing {
            let labels = referenced_labels(&r.referenced, k).join(sep);
            let _ = writeln!(out, "  {{{{{k}}}}}  {labels}");
        }
        let _ = writeln!(
            out,
            "  -> {}",
            tr(
                "run the analysis with octavo analysis run, and check the spelling of the names",
                lang
            )
        );
    }

    if unused_flag && !r.unused.is_empty() {
        let _ = writeln!(out, "\n{}", tr("values nothing uses:", lang));
        for k in &r.unused {
            let _ = writeln!(out, "  {k}");
        }
    }

    // `_say_orphans`
    if !r.orphans.is_empty() {
        let _ = writeln!(out, "\n{}", tr("value files with no matching .qmd:", lang));
        for name in &r.orphans {
            let _ = writeln!(out, "  {name}");
        }
        let _ = writeln!(
            out,
            "  -> {}",
            tr(
                "if you deleted or renamed the .qmd, delete this too (stale numbers keep reaching the text). If you wrote it by hand, leave it",
                lang
            )
        );
    }

    if r.missing.is_empty() {
        let _ = writeln!(out, "\n{}", tr("every {{…}} in the text resolves", lang));
    }

    let code = if r.missing.is_empty() { 0 } else { 1 };
    Ok((out, code))
}

pub(crate) fn slot_map(items: &[(&str, Value)]) -> Map<String, Value> {
    items
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

// ---------------------------------------------------------------- `octavo analysis --json`

pub(crate) const STAMP_NAME: &str = ".analysis-stamp.json";

static CHUNK_LANG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*`{3,}\s*\{\s*([A-Za-z]+)").unwrap());
static ENGINE_FM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---[ \t]*\n(.*?)\n---").unwrap());
static ENGINE_JUPYTER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(?:engine:\s*jupyter|jupyter:)").unwrap());

pub(crate) fn analysis_key(cfg: &Config, src: &Path) -> String {
    match src.strip_prefix(&cfg.root) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => src.to_string_lossy().replace('\\', "/"),
    }
}

pub(crate) fn mtime_secs(p: &Path) -> Option<f64> {
    let meta = fs::metadata(p).ok()?;
    let modified = meta.modified().ok()?;
    let secs = match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    };
    Some(secs)
}

pub(crate) fn unit_newest(u: &AnalysisUnit) -> f64 {
    let mut best = if u.src.exists() {
        mtime_secs(&u.src).unwrap_or(0.0)
    } else {
        0.0
    };
    for p in &u.deps {
        if p.exists()
            && let Some(ts) = mtime_secs(p)
            && ts > best
        {
            best = ts;
        }
    }
    best
}

pub(crate) fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub(crate) fn digest_paths(paths: &[&Path]) -> String {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    for p in paths {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        h.update(name.as_bytes());
        h.update(b"\0");
        match fs::File::open(p) {
            Ok(mut f) => loop {
                match f.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => h.update(&buf[..n]),
                    Err(_) => {
                        h.update(b"\0missing");
                        break;
                    }
                }
            },
            Err(_) => {
                h.update(b"\0missing");
            }
        }
        h.update(b"\0");
    }
    let digest = h.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub(crate) fn unit_digest(u: &AnalysisUnit) -> String {
    let mut sorted_deps: Vec<&Path> = u.deps.iter().map(PathBuf::as_path).collect();
    sorted_deps.sort_by_key(|p| path_str(p));
    let mut all = Vec::with_capacity(1 + sorted_deps.len());
    all.push(u.src.as_path());
    all.extend(sorted_deps);
    digest_paths(&all)
}

pub(crate) fn read_stamp(cfg: &Config) -> Map<String, Value> {
    let Some(values_dir) = cfg.values.get("values_dir").and_then(Value::as_str) else {
        return Map::new();
    };
    let path = Path::new(values_dir).join(STAMP_NAME);
    let Ok(bytes) = fs::read(path) else {
        return Map::new();
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn py_to_float(v: Option<&Value>) -> Option<f64> {
    match v {
        None => Some(0.0),
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        Some(Value::String(s)) => py_strip(s).parse::<f64>().ok(),
        _ => None,
    }
}

pub(crate) fn is_stale(cfg: &Config, u: &AnalysisUnit, stamp: &Map<String, Value>) -> bool {
    let k = analysis_key(cfg, &u.src);
    let Some(rec) = stamp.get(&k).and_then(Value::as_object) else {
        return true;
    };
    let Some(recorded) = py_to_float(rec.get("newest")) else {
        return true;
    };
    if unit_newest(u) <= recorded + 1e-6 {
        return false;
    }
    match rec.get("hash").and_then(Value::as_str) {
        Some(h) if !h.is_empty() => h != unit_digest(u),
        _ => true,
    }
}

/// Port of `octavo/analysis.py::engine`.
pub(crate) fn qmd_engine(src: &Path) -> &'static str {
    let Ok(bytes) = fs::read(src) else {
        return "r";
    };
    let decoded = String::from_utf8_lossy(&bytes);
    let text = if decoded.contains('\r') {
        decoded.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        decoded.into_owned()
    };
    let mut has_r = false;
    let mut has_py = false;
    for caps in CHUNK_LANG_RE.captures_iter(&text) {
        let lang = caps[1].to_lowercase();
        if lang == "r" {
            has_r = true;
        } else if lang == "python" {
            has_py = true;
        }
    }
    if !has_py
        && let Some(fm) = ENGINE_FM_RE.captures(&text)
        && ENGINE_JUPYTER_RE.is_match(&fm[1])
    {
        has_py = true;
    }
    if has_py && has_r {
        "r+python"
    } else if has_py {
        "python"
    } else {
        "r"
    }
}

/// Port of `octavo/analysis.py::engines`.
pub(crate) fn analysis_engines(cfg: &Config) -> Result<HashSet<&'static str>, &'static str> {
    let mut out = HashSet::new();
    for u in analysis_units(cfg)? {
        if u.src.is_file() {
            for part in qmd_engine(&u.src).split('+') {
                out.insert(part);
            }
        }
    }
    Ok(out)
}

/// Port of `octavo/analysis.py::quarto_version`.
fn quarto_version() -> Option<String> {
    let exe = crate::analysis::which("quarto")?;
    let output = ProcessCommand::new(exe)
        .arg("--version")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let decoded = String::from_utf8_lossy(&output.stdout);
    let norm = if decoded.contains('\r') {
        decoded.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        decoded.into_owned()
    };
    let first = py_strip(&norm).split('\n').next().unwrap_or("");
    if first.is_empty() {
        None
    } else {
        Some(first.to_string())
    }
}

fn run_analysis(config_arg: Option<&Path>, cwd: Option<&Path>) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let units = analysis_units(&cfg)?;
    let stamp = read_stamp(&cfg);

    let mut rows = Vec::with_capacity(units.len());
    let mut stale_count = 0usize;
    for u in &units {
        let exists = u.src.is_file();
        let stale = if exists {
            is_stale(&cfg, u, &stamp)
        } else {
            true
        };
        if stale {
            stale_count += 1;
        }
        let k = analysis_key(&cfg, &u.src);
        let rec = stamp.get(&k).and_then(Value::as_object);
        let rendered_at = rec
            .and_then(|m| m.get("rendered_at"))
            .cloned()
            .unwrap_or(Value::Null);
        let unmatched: Vec<Value> = u
            .unmatched
            .iter()
            .map(|(dep, why)| {
                let mut m = Map::new();
                m.insert("dep".into(), Value::String(dep.clone()));
                m.insert("why".into(), Value::String((*why).to_string()));
                Value::Object(m)
            })
            .collect();

        let mut row = Map::new();
        row.insert("key".into(), Value::String(k));
        row.insert("src".into(), Value::String(path_str(&u.src)));
        row.insert("exists".into(), Value::Bool(exists));
        row.insert("stale".into(), Value::Bool(stale));
        row.insert("manual".into(), Value::Bool(u.manual));
        row.insert("deps".into(), Value::Number((u.deps.len() as u64).into()));
        row.insert("unmatched".into(), Value::Array(unmatched));
        row.insert(
            "engine".into(),
            if exists {
                Value::String(qmd_engine(&u.src).to_string())
            } else {
                Value::Null
            },
        );
        row.insert("rendered_at".into(), rendered_at);
        rows.push(Value::Object(row));
    }

    let mut top = Map::new();
    top.insert(
        "quarto".into(),
        quarto_version().map_or(Value::Null, Value::String),
    );
    top.insert("units".into(), Value::Array(rows));
    top.insert("stale".into(), Value::Number((stale_count as u64).into()));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}

// ---------------------------------------------------------------- `octavo checkbib --json`

fn calculate_ratio(matches: usize, length: usize) -> f64 {
    if length > 0 {
        (2.0 * matches as f64) / (length as f64)
    } else {
        1.0
    }
}

/// Exact port of CPython's `difflib.get_close_matches(word, possibilities, n=1, cutoff=0.75)`.
pub(crate) fn difflib_close_match(word: &str, possibilities: &[&str], cutoff: f64) -> Option<String> {
    let b: Vec<char> = word.chars().collect();
    let lb = b.len();

    let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
    let mut fullbcount: HashMap<char, usize> = HashMap::new();
    for (i, &ch) in b.iter().enumerate() {
        b2j.entry(ch).or_default().push(i);
        *fullbcount.entry(ch).or_insert(0) += 1;
    }
    if lb >= 200 {
        let ntest = lb / 100 + 1;
        b2j.retain(|_, idxs| idxs.len() <= ntest);
    }

    let mut best: Option<(f64, &str)> = None;
    let empty: [usize; 0] = [];

    for &cand in possibilities {
        let a: Vec<char> = cand.chars().collect();
        let la = a.len();
        if calculate_ratio(la.min(lb), la + lb) < cutoff {
            continue;
        }
        // quick_ratio
        let mut avail: HashMap<char, usize> = HashMap::new();
        let mut qmatches = 0usize;
        for &ch in &a {
            let numb = match avail.get(&ch) {
                Some(&n) => n,
                None => fullbcount.get(&ch).copied().unwrap_or(0),
            };
            avail.insert(ch, numb.saturating_sub(1));
            if numb > 0 {
                qmatches += 1;
            }
        }
        if calculate_ratio(qmatches, la + lb) < cutoff {
            continue;
        }

        // get_matching_blocks (matching CPython's SequenceMatcher with isjunk=None)
        let mut queue: Vec<(usize, usize, usize, usize)> = vec![(0, la, 0, lb)];
        let mut blocks: Vec<(usize, usize, usize)> = Vec::new();
        while let Some((alo, ahi, blo, bhi)) = queue.pop() {
            let mut besti = alo;
            let mut bestj = blo;
            let mut bestsize = 0usize;
            let mut j2len: HashMap<usize, usize> = HashMap::new();
            for (i, ch) in a.iter().enumerate().take(ahi).skip(alo) {
                let mut newj2len: HashMap<usize, usize> = HashMap::new();
                let indices = b2j.get(ch).map_or(&empty[..], Vec::as_slice);
                for &j in indices {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let prev = if j > 0 {
                        j2len.get(&(j - 1)).copied().unwrap_or(0)
                    } else {
                        0
                    };
                    let k = prev + 1;
                    newj2len.insert(j, k);
                    if k > bestsize {
                        besti = i + 1 - k;
                        bestj = j + 1 - k;
                        bestsize = k;
                    }
                }
                j2len = newj2len;
            }
            while besti > alo && bestj > blo && a[besti - 1] == b[bestj - 1] {
                besti -= 1;
                bestj -= 1;
                bestsize += 1;
            }
            while besti + bestsize < ahi
                && bestj + bestsize < bhi
                && a[besti + bestsize] == b[bestj + bestsize]
            {
                bestsize += 1;
            }
            if bestsize > 0 {
                blocks.push((besti, bestj, bestsize));
                if alo < besti && blo < bestj {
                    queue.push((alo, besti, blo, bestj));
                }
                if besti + bestsize < ahi && bestj + bestsize < bhi {
                    queue.push((besti + bestsize, ahi, bestj + bestsize, bhi));
                }
            }
        }
        let matches: usize = blocks.iter().map(|&(_, _, k)| k).sum();
        let score = calculate_ratio(matches, la + lb);
        if score >= cutoff {
            let replace = match best {
                None => true,
                Some((bs, bx)) => score > bs || (score == bs && cand > bx),
            };
            if replace {
                best = Some((score, cand));
            }
        }
    }

    best.map(|(_, s)| s.to_string())
}

static DOI_URL_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\Ahttps?://(?:dx\.)?doi\.org/").unwrap());

/// Port of `octavo/handoff.py::unchecked`.
fn handoff_unchecked(
    cfg: &Config,
    entries: &bib::Entries,
    cited: &BTreeSet<String>,
) -> Result<Vec<(String, String, String)>, &'static str> {
    let inbox = cfg.root.join("literature").join("priorwork");
    if !inbox.is_dir() {
        return Ok(Vec::new());
    }
    let mut card_files: Vec<PathBuf> = fs::read_dir(&inbox)
        .map_err(|_| "cannot read priorwork inbox")?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".cards.json"))
        })
        .collect();
    card_files.sort();
    if card_files.is_empty() {
        return Ok(Vec::new());
    }

    let mut by_doi: HashMap<String, String> = HashMap::new();
    for (k, v) in entries {
        let Some(e) = v.as_object() else {
            continue;
        };
        let raw_doi = e.get("doi").and_then(Value::as_str).unwrap_or("");
        let lower = py_strip(raw_doi).to_lowercase();
        let doi = DOI_URL_PREFIX_RE.replace(&lower, "").into_owned();
        if !doi.is_empty() && !by_doi.contains_key(&doi) {
            by_doi.insert(doi, k.clone());
        }
    }

    let mut cards_by_key: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for p in card_files {
        let Ok(bytes) = fs::read(&p) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if m.get("format").and_then(Value::as_str) != Some("priorwork-cards") {
            continue;
        }
        let fname = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let survey = match m.get("survey").and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => fname.split('.').next().unwrap_or("").to_string(),
        };
        let Some(papers) = m.get("papers").and_then(Value::as_array) else {
            continue;
        };
        for c_val in papers {
            let Some(c) = c_val.as_object() else {
                continue;
            };
            let Some(ckey) = c.get("key").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                continue;
            };
            let evidence = match c.get("evidence").and_then(Value::as_str) {
                Some(s) if !s.is_empty() => s.to_string(),
                _ => "unchecked".to_string(),
            };
            let doi = py_strip(c.get("doi").and_then(Value::as_str).unwrap_or("")).to_lowercase();
            let mut keys: Vec<String> = vec![ckey.to_string()];
            if !doi.is_empty()
                && let Some(mapped) = by_doi.get(&doi)
                && mapped != ckey
            {
                keys.push(mapped.clone());
            }
            for k in keys {
                cards_by_key
                    .entry(k)
                    .or_default()
                    .push((evidence.clone(), survey.clone()));
            }
        }
    }

    let rank = |ev: &str| match ev {
        "unchecked" => 0usize,
        "abstract" => 1usize,
        "fulltext" => 2usize,
        _ => 0usize,
    };

    let mut out = Vec::new();
    for k in cited {
        let Some(cs) = cards_by_key.get(k) else {
            continue;
        };
        if cs.is_empty() || cs.iter().any(|(ev, _)| ev == "fulltext") {
            continue;
        }
        // Python `max` returns the first element with the highest key.
        let mut best_idx = 0usize;
        let mut best_rank = rank(&cs[0].0);
        for (i, (ev, _)) in cs.iter().enumerate().skip(1) {
            let r = rank(ev);
            if r > best_rank {
                best_rank = r;
                best_idx = i;
            }
        }
        out.push((k.clone(), cs[best_idx].0.clone(), cs[best_idx].1.clone()));
    }
    Ok(out)
}

/// The report `octavo checkbib --json` prints (as a value), its exit code, and whether
/// `zotero_collection` is set (the text report mentions Zotero then).
fn checkbib_top(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(Map<String, Value>, u8, bool), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let bib_file_str = cfg
        .values
        .get("bib_file")
        .and_then(Value::as_str)
        .ok_or("missing bib_file")?;
    let bib_path = Path::new(bib_file_str);

    // TOML cannot represent tuple keys `(key, issue)`, so refuse if a non-empty `bib_accepted`
    // is configured (let Python handle it).
    let accepted_map: HashMap<(String, String), String> = match cfg.values.get("bib_accepted") {
        None | Some(Value::Null) => HashMap::new(),
        Some(Value::Object(m)) if m.is_empty() => HashMap::new(),
        _ => return Err("non-empty bib_accepted"),
    };

    let entries = bib::parse(bib_path);

    let cfg_lang = cfg
        .values
        .get("lang")
        .and_then(Value::as_str)
        .unwrap_or("ja");
    let cfg_envs = cfg.values.get("theorem_envs").and_then(Value::as_object);
    let envs = crossref::theorem_envs(cfg_envs, cfg_lang).ok_or("invalid theorem_envs")?;
    let kind_strings = crossref::kinds_of(Some(&envs));
    let kind_refs: Vec<&str> = kind_strings.iter().map(String::as_str).collect();

    let mut per_doc: Map<String, Value> = Map::new();
    let mut cited: BTreeSet<String> = BTreeSet::new();
    for (_, src, _) in cfg.sources() {
        let text = read_text_universal(&src)?;
        let keys = md::cited_keys(&text, Some(&kind_refs));
        per_doc.insert(
            cfg.rel(&src),
            Value::Array(keys.iter().cloned().map(Value::String).collect()),
        );
        cited.extend(keys);
    }

    let mut entries_out: Map<String, Value> = Map::new();
    for (k, v) in &entries {
        let Some(e) = v.as_object() else {
            continue;
        };
        let mut row = Map::new();
        row.insert("key".into(), Value::String(k.clone()));
        row.insert(
            "type".into(),
            Value::String(
                e.get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ),
        );
        row.insert(
            "authors".into(),
            Value::String(bib::narrative_authors(e, "en")),
        );
        row.insert("year".into(), Value::String(bib::year(e)));
        row.insert(
            "title".into(),
            Value::String(
                e.get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ),
        );
        entries_out.insert(k.clone(), Value::Object(row));
    }

    let missing: Vec<String> = cited
        .iter()
        .filter(|k| !entries.contains_key(*k))
        .cloned()
        .collect();
    let priorwork: Vec<String> = missing
        .iter()
        .filter(|k| k.starts_with("PRIORWORK:"))
        .cloned()
        .collect();
    let unchecked = handoff_unchecked(&cfg, &entries, &cited)?;

    let entry_keys: Vec<&str> = entries.keys().map(String::as_str).collect();
    let mut suggestions: Map<String, Value> = Map::new();
    for k in &missing {
        if let Some(near) = difflib_close_match(k, &entry_keys, 0.75) {
            suggestions.insert(k.clone(), Value::String(near));
        }
    }

    let duplicates: Vec<Value> = bib::duplicates(&entries)
        .into_iter()
        .map(|(a, b)| Value::Array(vec![Value::String(a), Value::String(b)]))
        .collect();

    let (bad, accepted) = bib::problems(&entries, &cited, &accepted_map, lang);
    let problems_out: Vec<Value> = bad
        .into_iter()
        .map(|(k, w, d)| {
            let mut m = Map::new();
            m.insert("key".into(), Value::String(k));
            m.insert("issue".into(), Value::String(tr(w, lang).to_string()));
            m.insert("detail".into(), Value::String(d));
            m.insert("accepted".into(), Value::Bool(false));
            m.insert("reason".into(), Value::String(String::new()));
            Value::Object(m)
        })
        .collect();
    let accepted_out: Vec<Value> = accepted
        .into_iter()
        .map(|(k, w, d)| {
            let reason = bib::accepted_reason(&accepted_map, &k, w)
                .unwrap_or("")
                .to_string();
            let mut m = Map::new();
            m.insert("key".into(), Value::String(k));
            m.insert("issue".into(), Value::String(tr(w, lang).to_string()));
            m.insert("detail".into(), Value::String(d));
            m.insert("accepted".into(), Value::Bool(true));
            m.insert("reason".into(), Value::String(reason));
            Value::Object(m)
        })
        .collect();

    let mut unused: Vec<String> = entries
        .keys()
        .filter(|k| !cited.contains(*k))
        .cloned()
        .collect();
    unused.sort();

    let exit_code = if missing.is_empty() { 0 } else { 1 };

    let mut top = Map::new();
    top.insert("bib_file".into(), Value::String(bib_file_str.to_string()));
    top.insert(
        "entry_count".into(),
        Value::Number((entries.len() as u64).into()),
    );
    top.insert("entries".into(), Value::Object(entries_out));
    top.insert(
        "cited".into(),
        Value::Array(cited.into_iter().map(Value::String).collect()),
    );
    top.insert("cited_by_doc".into(), Value::Object(per_doc));
    top.insert(
        "missing".into(),
        Value::Array(missing.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "priorwork".into(),
        Value::Array(priorwork.into_iter().map(Value::String).collect()),
    );
    top.insert(
        "unchecked".into(),
        Value::Array(
            unchecked
                .into_iter()
                .map(|(k, ev, sv)| {
                    Value::Array(vec![
                        Value::String(k),
                        Value::String(ev),
                        Value::String(sv),
                    ])
                })
                .collect(),
        ),
    );
    top.insert("suggestions".into(), Value::Object(suggestions));
    top.insert("duplicates".into(), Value::Array(duplicates));
    top.insert("problems".into(), Value::Array(problems_out));
    top.insert("accepted".into(), Value::Array(accepted_out));
    top.insert(
        "unused".into(),
        Value::Array(unused.into_iter().map(Value::String).collect()),
    );

    let zotero_set = cfg
        .values
        .get("zotero_collection")
        .is_some_and(py_truthy);
    Ok((top, exit_code, zotero_set))
}

fn run_checkbib(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let (top, code, _) = checkbib_top(config_arg, cwd, lang)?;
    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, code))
}

/// `octavo checkbib` / `octavo check cites` without `--json`: port of `check.py::run` (`--list`
/// and `--unused` as `cmd_checkbib` passes them). Reads the same report as the `--json` output.
fn run_checkbib_text(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
    show_list: bool,
    show_unused: bool,
) -> Result<(String, u8), &'static str> {
    let (top, _, zotero_set) = checkbib_top(config_arg, cwd, lang)?;
    let top_v = Value::Object(top.clone());
    let mut out = String::new();

    let bib_file = json_str(&top_v, "bib_file");
    let entry_count = top.get("entry_count").and_then(Value::as_u64).unwrap_or(0);
    if entry_count == 0 {
        let _ = writeln!(
            out,
            "{}",
            tr_slots(
                "the bibliography is unreadable or empty: {path}",
                lang,
                &slot_map(&[("path", Value::String(bib_file))])
            )
        );
        return Ok((out, 1));
    }

    let name = Path::new(&bib_file)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "{name}: {}",
        tr_slots(
            "{n} {n|entry|entries}",
            lang,
            &slot_map(&[("n", Value::from(entry_count))])
        )
    );
    let cited = json_strs(&top_v, "cited");
    if let Some(per_doc) = top.get("cited_by_doc").and_then(Value::as_object) {
        for (fname, keys) in per_doc {
            let n = keys.as_array().map_or(0, Vec::len);
            let _ = writeln!(
                out,
                "  {fname}: {}",
                tr_slots("{n} {n|citation|citations}", lang, &slot_map(&[("n", Value::from(n))]))
            );
        }
    }
    let _ = writeln!(
        out,
        "{}",
        tr_slots(
            "total (without duplicates): {n}",
            lang,
            &slot_map(&[("n", Value::from(cited.len()))])
        )
    );

    let missing = json_strs(&top_v, "missing");
    let priorwork = json_strs(&top_v, "priorwork");
    let suggestions = top.get("suggestions").and_then(Value::as_object);
    let entries = top.get("entries").and_then(Value::as_object);
    let problems = json_rows(&top_v, "problems");
    let accepted = json_rows(&top_v, "accepted");
    let unused = json_strs(&top_v, "unused");
    let duplicates = top
        .get("duplicates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let unchecked = top
        .get("unchecked")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !unchecked.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[note]", lang),
            tr_slots(
                "{n} cited {n|paper was|papers were} checked by Priorwork only against the abstract or not at all — read {n|it|them} before leaning on {n|it|them}:",
                lang,
                &slot_map(&[("n", Value::from(unchecked.len()))])
            )
        );
        for row in &unchecked {
            let cols: Vec<&str> = row
                .as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("")).collect())
                .unwrap_or_default();
            let (k, ev, survey) = (
                cols.first().copied().unwrap_or(""),
                cols.get(1).copied().unwrap_or(""),
                cols.get(2).copied().unwrap_or(""),
            );
            let _ = writeln!(out, "   {k:<28} {ev}  ({survey})");
        }
    }

    if !priorwork.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[Priorwork]", lang),
            tr_slots(
                "{n} {n|paper is|papers are} not in the .bib yet: add {n|it|them} to Zotero, octavo bib pull, then octavo priorwork resolve",
                lang,
                &slot_map(&[("n", Value::from(priorwork.len()))])
            )
        );
        for k in &priorwork {
            let _ = writeln!(out, "   {}", k.strip_prefix("PRIORWORK:").unwrap_or(k));
        }
    }

    let plain: Vec<&String> = missing.iter().filter(|k| !priorwork.contains(k)).collect();
    if !plain.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[fatal]", lang),
            tr_slots(
                "{n} {n|key is|keys are} not in the .bib — {n|it typesets|they typeset} as ??",
                lang,
                &slot_map(&[("n", Value::from(plain.len()))])
            )
        );
        for k in &plain {
            let near = suggestions
                .and_then(|m| m.get(k.as_str()))
                .and_then(Value::as_str)
                .unwrap_or("");
            if near.is_empty() {
                let _ = writeln!(out, "   {k}");
            } else {
                let _ = writeln!(
                    out,
                    "   {k}   {}",
                    tr_slots("did you mean: {key}", lang, &slot_map(&[("key", Value::String(near.to_string()))]))
                );
            }
        }
        if zotero_set {
            let _ = writeln!(
                out,
                "   {}",
                tr(
                    "octavo bib tidy looks for them in Zotero and adds them to the main collection",
                    lang
                )
            );
        }
    }

    if !duplicates.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[careful]", lang),
            tr_slots(
                "{n} {n|pair looks|pairs look} like the same reference twice",
                lang,
                &slot_map(&[("n", Value::from(duplicates.len()))])
            )
        );
        for pair in &duplicates {
            let cols: Vec<&str> = pair
                .as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("")).collect())
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "   {}  /  {}",
                cols.first().copied().unwrap_or(""),
                cols.get(1).copied().unwrap_or("")
            );
        }
    }

    if !problems.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[bib flaws]", lang),
            tr_slots(
                "{n} — fix {n|it|them} in Zotero and export again",
                lang,
                &slot_map(&[("n", Value::from(problems.len()))])
            )
        );
        for p in &problems {
            let _ = writeln!(
                out,
                "   {:<28} {}  {}",
                json_str(p, "key"),
                json_str(p, "issue"),
                json_str(p, "detail")
            );
        }
    }
    if !accepted.is_empty() {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[accepted]", lang),
            tr_slots(
                "{n} — listed in bib_accepted as not worth fixing",
                lang,
                &slot_map(&[("n", Value::from(accepted.len()))])
            )
        );
        for p in &accepted {
            let _ = writeln!(
                out,
                "   {:<28} {}  … {}",
                json_str(p, "key"),
                json_str(p, "issue"),
                json_str(p, "reason")
            );
        }
    }

    let row_of = |k: &str| entries.and_then(|m| m.get(k)).and_then(Value::as_object);
    let row_str = |row: &Map<String, Value>, field: &str| {
        row.get(field).and_then(Value::as_str).unwrap_or("").to_string()
    };

    if show_unused {
        let _ = writeln!(
            out,
            "\n{} {}",
            tr("[unused]", lang),
            tr_slots(
                "{n} {n|is|are} in the .bib but never cited ({n|it does|they do} not reach the output)",
                lang,
                &slot_map(&[("n", Value::from(unused.len()))])
            )
        );
        for k in unused.iter().take(60) {
            let (authors, year) = row_of(k).map_or((String::new(), String::new()), |r| {
                (row_str(r, "authors"), row_str(r, "year"))
            });
            let _ = writeln!(out, "   {k:<28} {authors} {year}");
        }
        if unused.len() > 60 {
            let _ = writeln!(
                out,
                "   {}",
                tr_slots(
                    "… and {n} more",
                    lang,
                    &slot_map(&[("n", Value::from(unused.len() - 60))])
                )
            );
        }
    }

    if show_list {
        let _ = writeln!(out, "\n{}", tr("References cited:", lang));
        for k in &cited {
            match row_of(k) {
                Some(r) => {
                    let title: String = row_str(r, "title").chars().take(44).collect();
                    let _ = writeln!(
                        out,
                        "   {k:<28} {:<26} {}  {title}",
                        row_str(r, "authors"),
                        row_str(r, "year")
                    );
                }
                None => {
                    let _ = writeln!(out, "   {k:<28} ?");
                }
            }
        }
    }

    let problem_count = missing.len() + problems.len();
    let _ = writeln!(
        out,
        "\n{}",
        if problem_count == 0 {
            tr("nothing wrong", lang).to_string()
        } else {
            tr_slots(
                "{n} to deal with",
                lang,
                &slot_map(&[("n", Value::from(problem_count))])
            )
        }
    );
    let code = if missing.is_empty() { 0 } else { 1 };
    Ok((out, code))
}

fn json_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn json_strs(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn json_rows(v: &Value, key: &str) -> Vec<Value> {
    v.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
}

// ---------------------------------------------------------------- `octavo migrate --json`

static SYNTAX_FENCE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\s*(```|~~~)").unwrap());
static SYNTAX_COMMENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
static SYNTAX_SESSION_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.session(?:\s[^}]*)?)\}\s*\z").unwrap()
});
static SYNTAX_SLIDE_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.slide(?:\s[^}]*)?)\}\s*\z").unwrap()
});
static SYNTAX_DIV_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(:{3,})\s*(?:\{([^}]*)\}|([A-Za-z][\w.-]*))\s*\z").unwrap()
});
static SYNTAX_DIV_CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A:{3,}\s*\z").unwrap());
static SYNTAX_NO_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\.no-title(?:\s|$)").unwrap());
static SYNTAX_SESSION_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)#([\w.:-]+)").unwrap());
static SYNTAX_SESSION_DROP_CLASS: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?:^|\s)\.session(?=\s|$)").unwrap());
static SYNTAX_SESSION_DROP_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)#[\w.:-]+").unwrap());
static SYNTAX_SESSION_DROP_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:^|\s)(?:title|subtitle|date|author|institute)=(?:"[^"]*"|\S+)"#).unwrap()
});
static SYNTAX_SLIDE_DROP_CLASS: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?:^|\s)\.(?:slide|no-title)(?=\s|$)").unwrap());
static SYNTAX_SLIDE_DROP_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:^|\s)title=(?:"[^"]*"|\S+)"#).unwrap());
static SYNTAX_HANDOUT_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?<![\w-])(\.?)(handout-only|only-handout|no-handout|not-handout)(?![\w-])")
        .unwrap()
});
static SYNTAX_SPAN_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\]\{)([^}]*)(\})").unwrap());
static SECTION_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^<!-- octavo:section ([\w-]+) -->\s*$").unwrap());
static MULTI_NL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());

fn attr_value(attr: &str, key: &str) -> Option<String> {
    let pat = format!(
        r#"(?:^|\s){}=(?:"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+))"#,
        regex::escape(key)
    );
    let re = Regex::new(&pat).ok()?;
    let caps = re.captures(attr)?;
    let raw = caps
        .get(1)
        .or_else(|| caps.get(2))
        .or_else(|| caps.get(3))?
        .as_str();
    Some(raw.replace("\\\"", "\""))
}

fn syntax_session_line(attr: &str) -> Option<String> {
    let rest1 = SYNTAX_SESSION_DROP_CLASS.replace_all(attr, " ");
    let rest2 = SYNTAX_SESSION_DROP_ID.replace_all(&rest1, " ");
    let rest3 = SYNTAX_SESSION_DROP_KV.replace_all(&rest2, " ");
    if !py_strip(&rest3).is_empty() {
        return None;
    }
    let title = attr_value(attr, "title").unwrap_or_default();
    if title.contains('}') || title.contains('{') {
        return None;
    }
    let mut attrs: Vec<String> = Vec::new();
    if let Some(m) = SYNTAX_SESSION_ID.captures(attr) {
        attrs.push(format!("#{}", &m[1]));
    }
    for k in ["subtitle", "date", "author", "institute"] {
        if let Some(v) = attr_value(attr, k) {
            if v.contains('"') {
                return None;
            }
            attrs.push(format!("{k}=\"{v}\""));
        }
    }
    if attrs.is_empty() {
        Some(format!("\\session{{{title}}}"))
    } else {
        Some(format!("\\session{{{title}}} {{{}}}", attrs.join(" ")))
    }
}

fn syntax_newslide(attr: &str) -> Option<String> {
    let rest1 = SYNTAX_SLIDE_DROP_CLASS.replace_all(attr, " ");
    let rest2 = SYNTAX_SLIDE_DROP_TITLE.replace_all(&rest1, " ");
    if !py_strip(&rest2).is_empty() {
        return None;
    }
    if SYNTAX_NO_TITLE.is_match(attr) {
        return Some("\\newslide{}".to_string());
    }
    let Some(title) = attr_value(attr, "title") else {
        return Some("\\newslide".to_string());
    };
    let trimmed = py_strip(&title);
    if trimmed.is_empty() {
        return Some("\\newslide".to_string());
    }
    if title.contains('{') || title.contains('}') {
        return None;
    }
    Some(format!("\\newslide{{{trimmed}}}"))
}

fn syntax_empty_until_close(lines: &[&str], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < lines.len() && py_strip(lines[j]).is_empty() {
        j += 1;
    }
    if j < lines.len() && SYNTAX_DIV_CLOSE.is_match(lines[j]) {
        Some(j)
    } else {
        None
    }
}

fn syntax_hidden_lines(text: &str) -> HashSet<usize> {
    let mut out = HashSet::new();
    let mut fence: Option<&str> = None;
    for (i, line) in text.split('\n').enumerate() {
        if let Some(caps) = SYNTAX_FENCE_LINE.captures(line) {
            let mark = caps.get(1).unwrap().as_str();
            fence = if fence == Some(mark) {
                None
            } else {
                fence.or(Some(mark))
            };
            out.insert(i);
        } else if fence.is_some() {
            out.insert(i);
        }
    }
    for m in SYNTAX_COMMENT_RE.find_iter(text) {
        let a = text[..m.start()].bytes().filter(|&b| b == b'\n').count();
        let extra = m.as_str().bytes().filter(|&b| b == b'\n').count();
        for ln in a..=a + extra {
            out.insert(ln);
        }
    }
    out
}

fn fix_handout_classes(s: &str) -> String {
    SYNTAX_HANDOUT_RE
        .replace_all(s, |caps: &fancy_regex::Captures<'_>| {
            let dot = caps.get(1).unwrap().as_str();
            let repl = match caps.get(2).unwrap().as_str() {
                "handout-only" | "only-handout" => "no-slides",
                "no-handout" | "not-handout" => "slides-only",
                other => other,
            };
            format!("{dot}{repl}")
        })
        .into_owned()
}

/// Port of `octavo/syntax.py::plan` (returns whether any changes would be made).
fn syntax_has_changes(text: &str, handout_ok: bool) -> bool {
    let lines: Vec<&str> = text.split('\n').collect();
    let hidden = syntax_hidden_lines(text);

    for (i, &line) in lines.iter().enumerate() {
        if hidden.contains(&i) {
            continue;
        }
        if let Some(caps) = SYNTAX_SESSION_OPEN.captures(line) {
            let attr = caps.name("attr").unwrap().as_str();
            if syntax_session_line(attr).is_none() {
                continue;
            }
            return true;
        }
        if let Some(caps) = SYNTAX_SLIDE_MARK.captures(line) {
            let close = syntax_empty_until_close(&lines, i);
            let attr = caps.name("attr").unwrap().as_str();
            if close.is_some() && syntax_newslide(attr).is_some() {
                return true;
            }
            continue;
        }
        let stripped = py_strip(line);
        let is_div = SYNTAX_DIV_OPEN.is_match(stripped) && !SYNTAX_DIV_CLOSE.is_match(stripped);
        let is_span = SYNTAX_SPAN_ATTR.is_match(line);
        if (!is_div && !is_span) || !SYNTAX_HANDOUT_RE.is_match(line).unwrap_or(false) {
            continue;
        }
        if !handout_ok {
            continue;
        }
        let changed = if is_div {
            fix_handout_classes(line)
        } else {
            SYNTAX_SPAN_ATTR
                .replace_all(line, |caps: &regex::Captures<'_>| {
                    format!("{}{}{}", &caps[1], fix_handout_classes(&caps[2]), &caps[3])
                })
                .into_owned()
        };
        if changed != line {
            return true;
        }
    }
    false
}

/// Port of `octavo/syntax.py::plan_all` (returns relative paths of files with changes).
fn syntax_plan_files(cfg: &Config) -> Result<Vec<String>, &'static str> {
    let mut files = Vec::new();
    for doc in &cfg.documents {
        let handout_ok =
            doc.profile == "handout" && !doc.outputs().iter().any(|o| o == "poster");
        let mut paths: Vec<&Path> = vec![doc.src.as_path()];
        if let Some(ref apx) = doc.appendix
            && apx.is_file()
        {
            paths.push(apx.as_path());
        }
        for p in paths {
            let text = read_text_universal(p)?;
            if syntax_has_changes(&text, handout_ok) {
                files.push(cfg.rel(p));
            }
        }
    }
    Ok(files)
}

fn points_at_agents(text: &str) -> bool {
    let first = text
        .split('\n')
        .map(py_strip)
        .find(|ln| !ln.is_empty())
        .unwrap_or("");
    first == "@AGENTS.md"
}

fn check_old_config(root: &Path) -> bool {
    root.join("octavo.config.py").is_file() && !root.join("octavo.toml").exists()
}

fn check_migrate_instructions(root: &Path) -> Result<bool, &'static str> {
    if root.join("AGENTS.md").is_file() {
        return Ok(false);
    }
    let claude = root.join("CLAUDE.md");
    if !claude.is_file() {
        return Ok(false);
    }
    let text = read_text_universal(&claude)?;
    Ok(!points_at_agents(&text))
}

fn relocate_plan_names(cfg: &Config) -> Result<Vec<String>, &'static str> {
    let mut names = Vec::new();
    let docs_dir = cfg.root.join("docs");
    for doc in &cfg.documents {
        if doc.derived || !doc.src.is_file() {
            continue;
        }
        if doc.src.strip_prefix(&cfg.root).is_err() {
            continue;
        }
        if docs_dir.join(&doc.name).exists() {
            continue;
        }
        // Python's `relocate.plan` reads the file as UTF-8.
        let _ = read_text_universal(&doc.src)?;
        names.push(doc.name.clone());
    }
    Ok(names)
}

pub(crate) fn instruction_file(root: &Path) -> Result<Option<PathBuf>, &'static str> {
    let agents = root.join("AGENTS.md");
    if agents.is_file() {
        return Ok(Some(agents));
    }
    let claude = root.join("CLAUDE.md");
    if claude.is_file() {
        let text = read_text_universal(&claude)?;
        if !points_at_agents(&text) {
            return Ok(Some(claude));
        }
    }
    Ok(None)
}

fn section_fingerprint(text: &str, root_name: &str) -> String {
    let norm = if text.contains('\r') {
        text.replace("\r\n", "\n")
    } else {
        text.to_string()
    };
    let mut trimmed = norm.trim_end_matches(is_py_ws).to_string();
    if !root_name.is_empty() {
        trimmed = trimmed
            .replace(&format!("\"{root_name}\""), "\"@@NAME@@\"")
            .replace(&format!("「{root_name}」"), "「@@NAME@@」");
    }
    hex_sha256(trimmed.as_bytes())
}

fn load_claude_section_template(name: &str, root: &Path) -> Result<Option<String>, &'static str> {
    let rel = format!("claude/en/{name}.md");
    Ok(templates::read_template(&rel, Some(root)).ok())
}

struct RulesStatus {
    file_name: String,
    changed: Vec<String>,
    edited: Vec<String>,
}

/// Port of `octavo/scaffold.py::rules_update` + `rules_edited`.
/// Returns `Some(RulesStatus)` when an instruction file exists.
fn rules_update_and_edited(root: &Path) -> Result<Option<RulesStatus>, &'static str> {
    let Some(p) = instruction_file(root)? else {
        return Ok(None);
    };
    let file_name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let old = read_text_universal(&p)?;
    let marks: Vec<(usize, String, String)> = SECTION_LINE_RE
        .captures_iter(&old)
        .map(|c| {
            let m = c.get(0).unwrap();
            (
                m.start(),
                m.as_str().trim_end_matches(is_py_ws).to_string(),
                c[1].to_string(),
            )
        })
        .collect();
    if marks.is_empty() {
        return Ok(Some(RulesStatus {
            file_name,
            changed: Vec::new(),
            edited: Vec::new(),
        }));
    }

    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut changed: Vec<String> = Vec::new();

    for (i, (start, marker_line, name)) in marks.iter().enumerate() {
        let end = marks.get(i + 1).map_or(old.len(), |&(s, _, _)| s);
        let part = &old[*start..end];
        let Some(raw_tpl) = load_claude_section_template(name, root)? else {
            continue;
        };
        let rendered = MULTI_NL_RE
            .replace_all(&raw_tpl.replace("@@NAME@@", &root_name), "\n\n")
            .into_owned();
        if !rendered.starts_with(marker_line.as_str()) {
            continue;
        }
        let tail = if i + 1 < marks.len() { "\n\n" } else { "\n" };
        let frag = format!("{}{tail}", rendered.trim_end_matches('\n'));
        if frag.trim_end_matches(is_py_ws) != part.trim_end_matches(is_py_ws) {
            changed.push(name.clone());
        }
    }

    let mut edited: Vec<String> = Vec::new();
    for (i, (start, _, name)) in marks.iter().enumerate() {
        if !changed.contains(name) {
            continue;
        }
        let end = marks.get(i + 1).map_or(old.len(), |&(s, _, _)| s);
        let part = &old[*start..end];
        let mark = section_fingerprint(part, &root_name);
        if !cli_json_known::is_known_rule_section(name, &mark) {
            edited.push(name.clone());
        }
    }

    Ok(Some(RulesStatus {
        file_name,
        changed,
        edited,
    }))
}

fn helper_fingerprint(data: &[u8]) -> String {
    let mut norm = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i] == b'\r' && i + 1 < data.len() && data[i + 1] == b'\n' {
            norm.push(b'\n');
            i += 2;
        } else {
            norm.push(data[i]);
            i += 1;
        }
    }
    hex_sha256(&norm)
}

fn load_helper_template_bytes(rel: &str, root: &Path) -> Result<Vec<u8>, &'static str> {
    templates::read_template_bytes(rel, Some(root)).ok_or("missing helper template")
}

/// Port of `octavo/helpers.py::status`.
fn helpers_status(cfg: &Config) -> Result<Vec<(&'static str, PathBuf, &'static str)>, &'static str> {
    const HELPERS: &[(&str, &str, &str)] = &[
        ("octavo.R", "r", "analysis/common/analysis/octavo.R"),
        (
            "octavo_helper.py",
            "python",
            "analysis/python/analysis/octavo_helper.py",
        ),
    ];
    let used = analysis_engines(cfg)?;
    let mut out = Vec::with_capacity(HELPERS.len());
    for &(name, hlang, template) in HELPERS {
        let path = cfg.root.join("analysis").join(name);
        let new_bytes = load_helper_template_bytes(template, &cfg.root)?;
        if !path.is_file() {
            let state = if used.contains(hlang) {
                "missing"
            } else {
                "unused"
            };
            out.push((name, path, state));
            continue;
        }
        let mine_bytes = fs::read(&path).map_err(|_| "cannot read analysis helper")?;
        let mine = helper_fingerprint(&mine_bytes);
        let current = helper_fingerprint(&new_bytes);
        let state = if mine == current {
            "current"
        } else if cli_json_known::is_known_helper(name, &mine) {
            "old"
        } else {
            "edited"
        };
        out.push((name, path, state));
    }
    Ok(out)
}

fn run_migrate(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let cfg = load_config(config_arg, cwd)?;
    let root = cfg.root.as_path();
    let mut updates: Vec<Value> = Vec::new();
    let mut notes: Vec<Value> = Vec::new();

    let mut add = |key: &str, args: &[&str], label: String, detail: String| {
        let mut m = Map::new();
        m.insert("key".into(), Value::String(key.to_string()));
        m.insert(
            "args".into(),
            Value::Array(args.iter().map(|s| Value::String((*s).to_string())).collect()),
        );
        m.insert("label".into(), Value::String(label));
        m.insert("detail".into(), Value::String(detail));
        updates.push(Value::Object(m));
    };

    if check_old_config(root) {
        add(
            "config",
            &["--toml"],
            tr("Turn octavo.config.py into octavo.toml", lang).to_string(),
            String::new(),
        );
    }
    if check_migrate_instructions(root)? {
        add(
            "instructions",
            &[],
            tr("Move the rules from CLAUDE.md to AGENTS.md", lang).to_string(),
            String::new(),
        );
    }
    let moves = relocate_plan_names(&cfg)?;
    if !moves.is_empty() {
        add(
            "docs",
            &["--docs"],
            tr("Move the manuscripts into docs/", lang).to_string(),
            moves.join(", "),
        );
    }
    let syntax_files = syntax_plan_files(&cfg)?;
    if !syntax_files.is_empty() {
        add(
            "syntax",
            &["--syntax"],
            tr("Rewrite the older notation in the manuscripts", lang).to_string(),
            syntax_files.join(", "),
        );
    }
    if let Some(RulesStatus {
        file_name,
        changed,
        edited,
    }) = rules_update_and_edited(root)?
        && !changed.is_empty()
    {
        if changed.iter().any(|n| !edited.contains(n)) {
            let mut slots = Map::new();
            slots.insert("file".into(), Value::String(file_name.clone()));
            add(
                "rules",
                &["--rules"],
                tr_slots(
                    "Replace Octavo's sections of {file} with the current ones",
                    lang,
                    &slots,
                ),
                changed.join(", "),
            );
        }
        if !edited.is_empty() {
            let mut slots = Map::new();
            slots.insert("file".into(), Value::String(file_name));
            slots.insert("names".into(), Value::String(edited.join(", ")));
            slots.insert("n".into(), Value::Number((edited.len() as u64).into()));
            notes.push(Value::String(tr_slots(
                "{file}: the {names} {n|section has|sections have} your own edits, so {n|it is|they are} not counted; octavo migrate --rules --dry-run shows what replacing {n|it|them} would change",
                lang,
                &slots,
            )));
        }
    }
    let helper_states = helpers_status(&cfg)?;
    let old_helpers: Vec<&str> = helper_states
        .iter()
        .filter(|&&(_, _, st)| st == "old" || st == "missing")
        .map(|&(name, _, _)| name)
        .collect();
    if !old_helpers.is_empty() {
        add(
            "helper",
            &["--helper"],
            tr("Update the analysis helper", lang).to_string(),
            old_helpers.join(", "),
        );
    }
    for (_, path, st) in helper_states {
        if st == "edited" {
            let mut slots = Map::new();
            slots.insert("file".into(), Value::String(cfg.rel(&path)));
            notes.push(Value::String(tr_slots(
                "{file}: an edited copy of the analysis helper, so it is left as it is",
                lang,
                &slots,
            )));
        }
    }

    let mut top = Map::new();
    top.insert("updates".into(), Value::Array(updates));
    top.insert("notes".into(), Value::Array(notes));

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parse_args_accepts_only_read_only_json_queries() {
        assert_eq!(
            parse_args(&v(&["documents", "--json"])),
            Some(Command::Documents { config: None })
        );
        assert_eq!(
            parse_args(&v(&["documents", "--config", "sub/octavo.toml", "--json"])),
            Some(Command::Documents {
                config: Some(PathBuf::from("sub/octavo.toml"))
            })
        );
        assert_eq!(
            parse_args(&v(&["documents", "-c", "sub", "--json"])),
            Some(Command::Documents {
                config: Some(PathBuf::from("sub"))
            })
        );
        assert_eq!(parse_args(&v(&["documents"])), None);
        assert_eq!(parse_args(&v(&["documents", "--json", "--help"])), None);

        assert_eq!(
            parse_args(&v(&["config", "--json"])),
            Some(Command::Config {
                config: None,
                doc: None
            })
        );
        assert_eq!(
            parse_args(&v(&["config", "show", "--doc", "paper", "--json"])),
            Some(Command::Config {
                config: None,
                doc: Some("paper".into())
            })
        );
        assert_eq!(
            parse_args(&v(&["config", "--doc=talk", "-cdir", "--json"])),
            Some(Command::Config {
                config: Some(PathBuf::from("dir")),
                doc: Some("talk".into())
            })
        );
        assert_eq!(parse_args(&v(&["config", "set", "lang", "en", "--json"])), None);
        assert_eq!(parse_args(&v(&["config", "unset", "lang", "--json"])), None);
        assert_eq!(parse_args(&v(&["config", "--doc", "paper"])), None);

        assert_eq!(
            parse_args(&v(&["values", "--json"])),
            Some(Command::Values { config: None })
        );
        assert_eq!(
            parse_args(&v(&["values", "--unused", "--json", "--config=proj"])),
            Some(Command::Values {
                config: Some(PathBuf::from("proj"))
            })
        );
        assert_eq!(parse_args(&v(&["values", "--diff", "--json"])), None);
        assert_eq!(
            parse_args(&v(&["values"])),
            Some(Command::ValuesText {
                config: None,
                unused: false
            })
        );
        assert_eq!(
            parse_args(&v(&["values", "--unused", "-c", "proj"])),
            Some(Command::ValuesText {
                config: Some(PathBuf::from("proj")),
                unused: true
            })
        );
        assert_eq!(parse_args(&v(&["values", "--diff"])), None);
        assert_eq!(
            parse_args(&v(&["check", "values"])),
            Some(Command::ValuesText {
                config: None,
                unused: false
            })
        );
        assert_eq!(
            parse_args(&v(&["check", "values", "--unused", "--config=p"])),
            Some(Command::ValuesText {
                config: Some(PathBuf::from("p")),
                unused: true
            })
        );
        assert_eq!(parse_args(&v(&["check", "values", "--json"])), None);
        assert_eq!(parse_args(&v(&["check", "values", "--diff"])), None);
        assert_eq!(
            parse_args(&v(&["check", "cites"])),
            Some(Command::CheckbibText {
                config: None,
                list: false,
                unused: false
            })
        );
        assert_eq!(
            parse_args(&v(&["check", "cites", "--list", "-c", "p"])),
            Some(Command::CheckbibText {
                config: Some(PathBuf::from("p")),
                list: true,
                unused: false
            })
        );
        assert_eq!(parse_args(&v(&["check", "cites", "--json"])), None);
        assert_eq!(
            parse_args(&v(&["check", "lint"])),
            Some(Command::LintText { config: None })
        );
        assert_eq!(parse_args(&v(&["check", "lint", "--json"])), None);
        assert_eq!(
            parse_args(&v(&["check"])),
            Some(Command::Check {
                config: None,
                strict: false,
                verbose: false,
                anonymous: false,
                json: false,
            })
        );
        assert_eq!(
            parse_args(&v(&["check", "--strict", "--verbose", "--anonymous", "--json"])),
            Some(Command::Check {
                config: None,
                strict: true,
                verbose: true,
                anonymous: true,
                json: true,
            })
        );
        assert_eq!(parse_args(&v(&["check", "--unknown"])), None);

        assert_eq!(
            parse_args(&v(&["analysis", "--json"])),
            Some(Command::Analysis { config: None })
        );
        assert_eq!(
            parse_args(&v(&["analysis", "status", "-c", "sub", "--json"])),
            Some(Command::Analysis {
                config: Some(PathBuf::from("sub"))
            })
        );
        assert_eq!(parse_args(&v(&["analysis", "run", "--json"])), None);
        assert_eq!(parse_args(&v(&["analysis", "prose", "a.qmd", "--json"])), None);
        assert_eq!(parse_args(&v(&["analysis", "missing", "--json"])), None);
        assert_eq!(parse_args(&v(&["analysis", "install", "--json"])), None);
        assert_eq!(parse_args(&v(&["analysis", "status"])), None);

        assert_eq!(
            parse_args(&v(&["checkbib", "--json"])),
            Some(Command::Checkbib { config: None })
        );
        assert_eq!(
            parse_args(&v(&["checkbib", "--list", "--unused", "--config=p", "--json"])),
            Some(Command::Checkbib {
                config: Some(PathBuf::from("p"))
            })
        );
        assert_eq!(
            parse_args(&v(&["checkbib"])),
            Some(Command::CheckbibText {
                config: None,
                list: false,
                unused: false
            })
        );

        assert_eq!(
            parse_args(&v(&["migrate", "--json"])),
            Some(Command::Migrate { config: None })
        );
        assert_eq!(
            parse_args(&v(&["migrate", "-c", "p", "--json"])),
            Some(Command::Migrate {
                config: Some(PathBuf::from("p"))
            })
        );
        assert_eq!(parse_args(&v(&["migrate", "--docs", "--json"])), None);
        assert_eq!(parse_args(&v(&["migrate"])), None);
    }

    #[test]
    fn py_json_dumps_matches_python_formatting() {
        let mut m = Map::new();
        m.insert("int".into(), json!(1523));
        m.insert("float_whole".into(), json!(1523.0));
        m.insert("float_frac".into(), json!(0.1));
        m.insert("float_small".into(), json!(1e-5));
        m.insert("float_big".into(), json!(1e16));
        m.insert("ja".into(), json!("日本語\n\"\\\x01"));
        m.insert("list".into(), json!([true, false, null]));
        assert_eq!(
            py_json_dumps(&Value::Object(m)),
            "{\"int\": 1523, \"float_whole\": 1523.0, \"float_frac\": 0.1, \"float_small\": 1e-05, \"float_big\": 1e+16, \"ja\": \"日本語\\n\\\"\\\\\\u0001\", \"list\": [true, false, null]}"
        );
    }

    #[test]
    fn py_stem_matches_pathlib() {
        assert_eq!(py_stem(Path::new("a.qmd")), "a");
        assert_eq!(py_stem(Path::new("a.b.qmd")), "a.b");
        assert_eq!(py_stem(Path::new(".hidden")), ".hidden");
        assert_eq!(py_stem(Path::new(".hidden.qmd")), ".hidden");
        assert_eq!(py_stem(Path::new("foo.")), "foo.");
        assert_eq!(py_stem(Path::new("..a")), ".");
        assert_eq!(py_stem(Path::new("...")), "...");
    }

    #[test]
    fn end_to_end_documents_config_values_and_japanese_i18n() {
        let dir = std::env::temp_dir().join(format!("octavo-cli-json-e2e-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("docs/paper")).unwrap();
        fs::create_dir_all(dir.join("docs/course")).unwrap();
        fs::create_dir_all(dir.join("assets/values")).unwrap();
        fs::create_dir_all(dir.join("analysis")).unwrap();

        fs::write(
            dir.join("octavo.toml"),
            r#"
lang = "ja"
[[analysis]]
src = "analysis/*.qmd"
[documents.docs]
src = "docs/*/"
"#,
        )
        .unwrap();
        fs::write(dir.join("docs/paper/main.typ"), "").unwrap();
        fs::write(
            dir.join("docs/paper/paper.md"),
            "---\noutputs: [pdf]\n---\n\nN={{n_obs}}, p={{p_val}}, missing={{ghost}}\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/paper/appendix.md"),
            "Appendix has {{p_val}} and {{ghost}}.\n",
        )
        .unwrap();
        fs::write(
            dir.join("docs/course/course.md"),
            "---\noutputs: [pdf, slides]\nsessions: true\n---\n\n::: {.session #s1 title=\"Intro\"}\n:::\n\nBody 1\n\n::: {.session title=\"Two\"}\n:::\n\nBody 2\n\n# References\n",
        )
        .unwrap();
        fs::write(dir.join("analysis/main.qmd"), "# analysis\n").unwrap();
        fs::write(
            dir.join("assets/values/main.json"),
            r#"{"_placeholder": true, "n_obs": 1523, "p_val": {"value": 0.042, "fmt": ".3f", "note": "main"}, "unused_k": 1}"#,
        )
        .unwrap();
        fs::write(
            dir.join("assets/values/orphan.json"),
            r#"{"n_obs": 9999}"#,
        )
        .unwrap();
        fs::write(dir.join("assets/values/bad_list.json"), "[1, 2]").unwrap();

        // documents --json
        let (doc_out, doc_rc) =
            run_with(&Command::Documents { config: None }, Some(&dir), "en").unwrap();
        assert_eq!(doc_rc, 0);
        let doc_json: Value = serde_json::from_str(&doc_out).unwrap();
        let docs = doc_json["documents"].as_array().unwrap();
        assert_eq!(docs.len(), 2);
        let course = docs.iter().find(|d| d["name"] == "course").unwrap();
        assert_eq!(course["handouts"], json!(true));
        assert_eq!(course["parts"][0]["name"], json!("course-s1"));
        assert_eq!(course["parts"][0]["start_line"], json!(6));
        assert_eq!(course["parts"][0]["end_line"], json!(10));
        assert_eq!(course["parts"][1]["name"], json!("course-02"));
        assert_eq!(course["parts"][1]["title"], json!("Two"));
        assert_eq!(course["parts"][1]["start_line"], json!(11));
        assert_eq!(course["parts"][1]["end_line"], json!(15));

        // config --json in Japanese
        let (cfg_ja, cfg_rc) = run_with(
            &Command::Config {
                config: None,
                doc: None,
            },
            Some(&dir),
            "ja",
        )
        .unwrap();
        assert_eq!(cfg_rc, 0);
        let cfg_json: Value = serde_json::from_str(&cfg_ja).unwrap();
        assert_eq!(cfg_json["settings"][0]["section_label"], json!("原稿全般"));
        assert_eq!(cfg_json["settings"][0]["label"], json!("文書の言語"));

        // values --json in Japanese (missing key => rc 1, appendix label translated, warnings translated)
        let (val_ja, val_rc) =
            run_with(&Command::Values { config: None }, Some(&dir), "ja").unwrap();
        assert_eq!(val_rc, 1);
        let val_json: Value = serde_json::from_str(&val_ja).unwrap();
        assert_eq!(val_json["missing"], json!(["ghost"]));
        assert_eq!(val_json["unused"], json!(["unused_k"]));
        assert_eq!(val_json["orphans"], json!(["bad_list.json", "orphan.json"]));
        assert_eq!(val_json["placeholder"], json!(["main.json"]));
        assert_eq!(val_json["values"]["n_obs"]["text"], json!("9,999"));
        assert_eq!(val_json["values"]["p_val"]["text"], json!("0.042"));
        assert_eq!(val_json["referenced"]["p_val"], json!(["paper", "paper(付録)"]));
        assert_eq!(
            val_json["warnings"],
            json!([
                "[値][警告] bad_list.json の中身が辞書でない（無視する）",
                "[値][警告] n_obs が main.json と orphan.json の両方にある（orphan.json を採る）"
            ])
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn end_to_end_analysis_checkbib_migrate_en_and_ja() {
        let dir =
            std::env::temp_dir().join(format!("octavo-cli-json2-e2e-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("papers/p1")).unwrap();
        fs::create_dir_all(dir.join("lectures")).unwrap();
        fs::create_dir_all(dir.join("analysis")).unwrap();
        fs::create_dir_all(dir.join("assets/values")).unwrap();
        fs::create_dir_all(dir.join("data/derived")).unwrap();
        fs::create_dir_all(dir.join("literature/priorwork")).unwrap();

        fs::write(
            dir.join("octavo.toml"),
            r#"
lang = "ja"
bib_file = "literature.bib"

[inputs]
prep = "../missing-prep"

[documents.papers]
src = "papers/*/paper.md"
profile = "paper"
targets = ["typst"]

[documents.lectures]
src = "lectures/*.md"
profile = "handout"
targets = ["typst", "typst-slides"]
split_slides = true

[[analysis]]
src = "analysis/*.qmd"
deps = ["data/derived/*", "data/gone/*", "other:x.csv", "prep:z.csv"]

[[analysis]]
src = "analysis/missing.qmd"
manual = true
"#,
        )
        .unwrap();

        let qmd_r = "---\ntitle: R\noctavo:\n  manual: true\n---\n```{r}\nx <- 1\n```\n";
        fs::write(dir.join("analysis/a_r.qmd"), qmd_r).unwrap();
        fs::write(
            dir.join("analysis/b_py.qmd"),
            "---\nengine: jupyter\n---\n```{r}\n1\n```\n",
        )
        .unwrap();

        // Stamp a_r.qmd with old mtime but matching content digest -> fresh!
        let u = AnalysisUnit {
            src: config::py_resolve(&dir.join("analysis/a_r.qmd")).unwrap(),
            deps: vec![config::py_resolve(&dir.join("../missing-prep/z.csv")).unwrap()],
            manual: true,
            unmatched: Vec::new(),
        };
        let stamp = json!({
            "analysis/a_r.qmd": {
                "newest": 1.0,
                "hash": unit_digest(&u),
                "rendered_at": 1700000000.5
            }
        });
        fs::write(
            dir.join("assets/values/.analysis-stamp.json"),
            serde_json::to_string(&stamp).unwrap(),
        )
        .unwrap();

        fs::write(
            dir.join("papers/p1/paper.md"),
            "See @smith2020, @smith202, @PRIORWORK:10.1/x, @noyear, @nolangid, @dup1, @dup2, @cardabs.\n",
        )
        .unwrap();
        fs::write(
            dir.join("lectures/lec.md"),
            "::: {.session #s1 title=\"One\"}\n:::\n\n::: {.handout-only}\nHi\n:::\n",
        )
        .unwrap();
        fs::write(
            dir.join("literature.bib"),
            r#"
@article{smith2020, author = {Smith, Alice}, title = {Good}, date = {2020}, journaltitle = {J}, pages = {1--5}}
@article{noyear, author = {Lee, Bob}, title = {No Year}, journaltitle = {J}, pages = {1--5}}
@article{nolangid, author = {山田 太郎}, title = {研究}, date = {2020}, journaltitle = {誌}, pages = {1--5}}
@article{dup1, author = {Jones, Pat}, title = {Same Title!}, date = {2019}, journaltitle = {J}, pages = {1--5}}
@article{dup2, author = {Jones, Pat}, title = {Same Title?}, date = {2019}, journaltitle = {J}, pages = {1--5}}
@article{cardabs, author = {Kim, Min}, title = {Card}, date = {2021}, journaltitle = {J}, pages = {1--5}, doi = {https://doi.org/10.5555/abs1}}
@misc{unused1, author = {Zero, Z}, title = {Unused}, date = {2018}}
"#,
        )
        .unwrap();
        fs::write(
            dir.join("literature/priorwork/s1.cards.json"),
            r#"{"format":"priorwork-cards","survey":"s1","papers":[{"key":"PRIORWORK:10.5555/abs1","doi":"10.5555/abs1","evidence":"abstract"}]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("CLAUDE.md"),
            "<!-- octavo:section common -->\nCustom edited common.\n",
        )
        .unwrap();
        fs::write(dir.join("analysis/octavo.R"), "# user edited\n").unwrap();

        // analysis --json
        let (ana_out, ana_rc) =
            run_with(&Command::Analysis { config: None }, Some(&dir), "en").unwrap();
        assert_eq!(ana_rc, 0);
        let ana: Value = serde_json::from_str(&ana_out).unwrap();
        assert_eq!(ana["stale"], json!(2));
        let units = ana["units"].as_array().unwrap();
        assert_eq!(units.len(), 3);
        assert_eq!(units[0]["key"], json!("analysis/a_r.qmd"));
        assert_eq!(units[0]["stale"], json!(false));
        assert_eq!(units[0]["manual"], json!(true));
        assert_eq!(units[0]["engine"], json!("r"));
        assert_eq!(units[0]["rendered_at"], json!(1700000000.5));
        assert_eq!(units[1]["key"], json!("analysis/b_py.qmd"));
        assert_eq!(units[1]["stale"], json!(true));
        assert_eq!(units[1]["engine"], json!("r+python"));
        assert_eq!(units[2]["key"], json!("analysis/missing.qmd"));
        assert_eq!(units[2]["exists"], json!(false));
        assert_eq!(units[2]["engine"], Value::Null);

        // checkbib --json in English and Japanese
        let (bib_en, bib_rc) =
            run_with(&Command::Checkbib { config: None }, Some(&dir), "en").unwrap();
        assert_eq!(bib_rc, 1);
        let bj_en: Value = serde_json::from_str(&bib_en).unwrap();
        assert_eq!(bj_en["suggestions"]["smith202"], json!("smith2020"));
        assert_eq!(bj_en["priorwork"], json!(["PRIORWORK:10.1/x"]));
        assert_eq!(bj_en["unchecked"], json!([["cardabs", "abstract", "s1"]]));
        assert_eq!(bj_en["duplicates"], json!([["dup1", "dup2"]]));
        assert_eq!(bj_en["unused"], json!(["unused1"]));

        let (bib_ja, _) =
            run_with(&Command::Checkbib { config: None }, Some(&dir), "ja").unwrap();
        let bj_ja: Value = serde_json::from_str(&bib_ja).unwrap();
        let issues_ja: Vec<&str> = bj_ja["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["issue"].as_str().unwrap())
            .collect();
        assert!(issues_ja.contains(&"年がない（[n.d.] と出る）"));
        assert!(issues_ja.contains(&"日本語の名前に読点がない（名が姓として読まれる）"));
        assert!(issues_ja.contains(&"日本語を含むのに langid がない"));

        // migrate --json in English and Japanese
        let (mig_en, mig_rc) =
            run_with(&Command::Migrate { config: None }, Some(&dir), "en").unwrap();
        assert_eq!(mig_rc, 0);
        let mj_en: Value = serde_json::from_str(&mig_en).unwrap();
        let keys: Vec<&str> = mj_en["updates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, vec!["instructions", "docs", "syntax", "helper"]);
        assert_eq!(
            mj_en["notes"],
            json!([
                "CLAUDE.md: the common section has your own edits, so it is not counted; octavo migrate --rules --dry-run shows what replacing it would change",
                "analysis/octavo.R: an edited copy of the analysis helper, so it is left as it is"
            ])
        );

        let (mig_ja, _) =
            run_with(&Command::Migrate { config: None }, Some(&dir), "ja").unwrap();
        let mj_ja: Value = serde_json::from_str(&mig_ja).unwrap();
        assert_eq!(
            mj_ja["notes"],
            json!([
                "CLAUDE.md: common の節には手が入っているので数えない（差し替えると何が変わるかは octavo migrate --rules --dry-run で見られる）",
                "analysis/octavo.R: 分析のヘルパーに手を入れてあるので、そのままにする"
            ])
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
