//! A replication package in English of an analysis written in Japanese: port of `octavo/translate.py`.
//!
//! Nothing is translated here: strings are matched against data, and a machine's translation would
//! break the analysis. Lines with Japanese are listed in translation files
//! (`analysis/replication/<name>.en.json`), and what a person or an AI has written there is put into
//! the package's copies. `verify` runs the package itself in a temporary folder and compares its
//! numbers with the record; nothing is written into the project.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Output, Stdio};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::analysis::{AnalysisPlan, child_env, decode_text, validate_config, which};
use crate::bundle::{Holder, Stop, copy_file, name_of, sort_paths};
use crate::cli_json::{
    AnalysisUnit, analysis_key, input_env_name, py_json_dumps_indent, py_stem, read_text_universal, slot_map, tr,
    tr_pairs, tr_slots,
};
use crate::config::Config;
use crate::dataset::{NOTE_EN, walk_files, write_text};
use crate::prepare::preprocess::{is_py_ws, py_str, py_strip};
use crate::standalone::{COMMENT, Lang, Part, mask_text, split};

/// Under analysis/; not in the package itself.
pub const SUBDIR: &str = "replication";
pub const HELPERS: [(&str, Lang); 2] = [("octavo.R", Lang::R), ("octavo_helper.py", Lang::Python)];
/// Lent to a trial run, and not in the package.
const ENVIRONMENT: [&str; 3] = [".Rprofile", "renv", ".venv"];
/// The files read for Japanese that is left.
const TEXT_SUFFIXES: [&str; 6] = [".md", ".json", ".tex", ".typ", ".csv", ".txt"];
const TAG: &str = "[translation]";
const VERIFY: &str = "[verify]";

pub fn suffix(p: &Path) -> String {
    name_of(p)[py_stem(p).len()..].to_string()
}

pub fn script_lang(p: &Path) -> Option<Lang> {
    match suffix(p).as_str() {
        ".R" | ".r" => Some(Lang::R),
        ".py" => Some(Lang::Python),
        _ => None,
    }
}

pub fn has_japanese(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}'))
}

/// A text by kind: `prose`, `comments` and `code` (in that order), each line once, in order.
type Lines = [Vec<String>; 3];
/// A translation file: the line, and its translation (empty: to do).
type Table = [Map<String, Value>; 3];
const KINDS: [&str; 3] = ["prose", "comments", "code"];
const PROSE: usize = 0;
const COMMENTS: usize = 1;
const CODE: usize = 2;

fn note(found: &mut Lines, kind: usize, line: &str) {
    // a full-width space counts, though it goes with the others around the line
    let japanese = has_japanese(line);
    let line = py_strip(line);
    if japanese && !found[kind].iter().any(|l| l == line) {
        found[kind].push(line.to_string());
    }
}

/// The code before the comment of a line, if it has one.
fn code_of<'a>(line: &'a str, masked: &str) -> Option<&'a str> {
    let at = masked.chars().position(|c| c == COMMENT)?;
    Some(&line[..line.char_indices().nth(at).map_or(line.len(), |(i, _)| i)])
}

fn note_code(found: &mut Lines, code: &str, lang: Lang) {
    for (line, m) in code.split('\n').zip(mask_text(code, lang).split('\n')) {
        let kind = if code_of(line, m).is_none_or(has_japanese) { CODE } else { COMMENTS };
        note(found, kind, line);
    }
}

fn classify(qmd: &str) -> Lines {
    let mut found = Lines::default();
    for part in split(qmd) {
        match part {
            Part::Prose(lines) => lines.iter().for_each(|l| note(&mut found, PROSE, l)),
            Part::Chunk { lang, opening, lines, .. } => {
                note(&mut found, CODE, opening);
                note_code(&mut found, &lines.join("\n"), lang);
            }
        }
    }
    found
}

/// `analysis/x/y.qmd` -> `analysis/replication/x/y.en.json`, `analysis/x/y.R` -> `…/x/y.R.en.json`.
fn table_path(cfg: &Config, rel: &str) -> PathBuf {
    let rel = Path::new(rel.strip_prefix("analysis/").unwrap_or(rel));
    let name = if suffix(rel) == ".qmd" { py_stem(rel) } else { name_of(rel) };
    cfg.root.join("analysis").join(SUBDIR).join(rel.with_file_name(format!("{name}.en.json")))
}

fn read_table(path: &Path) -> Result<Table, Stop> {
    let mut table = Table::default();
    if path.is_file() {
        let bad = |why: String| {
            let slots = [("file", path.to_string_lossy().into_owned()), ("why", why)];
            let slots: Vec<(&str, &str)> = slots.iter().map(|(k, v)| (*k, v.as_str())).collect();
            Stop::Said(tr_pairs("cannot read {file}: {why}", crate::i18n::language(), &slots))
        };
        let got: Value = serde_json::from_str(&read_text_universal(path)?).map_err(|e| bad(e.to_string()))?;
        let got = got.as_object().ok_or_else(|| bad("{…}".into()))?;
        for (i, kind) in KINDS.iter().enumerate() {
            if let Some(rows) = got.get(*kind).filter(|r| !matches!(r, Value::Null)) {
                let rows = rows.as_object().ok_or_else(|| bad(format!("{kind}: {{…}}")))?;
                table[i] = rows.iter().filter(|(_, v)| v.is_string()).map(|(k, v)| (k.clone(), v.clone())).collect();
            }
        }
    }
    Ok(table)
}

fn write_table(path: &Path, table: &Table) -> Result<(), Stop> {
    let body = KINDS.iter().zip(table).map(|(k, rows)| (k.to_string(), Value::Object(rows.clone()))).collect();
    let text = py_json_dumps_indent(&Value::Object(body)) + "\n";
    if !path.is_file() || read_text_universal(path)? != text {
        path.parent().map_or(Ok(()), fs::create_dir_all)?;
        write_text(path, &text)?;
    }
    Ok(())
}

/// The lines that have a translation.
fn translated(table: &Table) -> HashMap<&str, &str> {
    let rows = table.iter().flat_map(|rows| rows.iter().filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))));
    rows.filter(|(_, v)| !py_strip(v).is_empty()).collect()
}

fn apply_table(text: &str, table: &Table) -> String {
    let done = translated(table);
    let line = |l: &str| match done.get(py_strip(l)) {
        Some(new) => format!("{}{new}", &l[..l.len() - l.trim_start_matches(is_py_ws).len()]),
        None => l.to_string(),
    };
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

fn lossy(p: &Path) -> Result<String, Stop> {
    Ok(decode_text(&fs::read(p)?))
}

fn say(out: &mut Vec<String>, tag: &str, text: &str, lang: &str) {
    out.push(format!("{} {text}", tr(tag, lang)));
}

/// Put the translations into the package's `.qmd`, `.R` and `.py` files, and add the lines without one to
/// the translation files. `without`: files that leave the package again.
pub fn localize(cfg: &Config, dest: &Path, without: &[&str], out: &mut Vec<String>, lang: &str) -> Result<(), Stop> {
    let mut files = Vec::new();
    walk_files(&dest.join("analysis"), &mut files);
    files.retain(|p| !without.contains(&name_of(p).as_str()) && (suffix(p) == ".qmd" || script_lang(p).is_some()));
    sort_paths(&mut files);
    for path in files {
        let rel = path.strip_prefix(dest).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let text = lossy(&path)?;
        let found = match script_lang(&path) {
            None => classify(&text),
            Some(lang) => {
                let mut found = Lines::default();
                note_code(&mut found, &text, lang);
                found
            }
        };
        let table_file = table_path(cfg, &rel);
        let mut table = read_table(&table_file)?;
        let lines: HashSet<&str> = found.iter().flatten().map(String::as_str).collect();
        let unused = table.iter().flat_map(Map::keys).filter(|o| !lines.contains(o.as_str())).count();
        let known: HashSet<String> = table.iter().flat_map(Map::keys).cloned().collect();
        let mut fresh = false;
        for (k, lines) in found.iter().enumerate() {
            for line in lines.iter().filter(|l| !known.contains(*l)) {
                table[k].insert(line.clone(), Value::String(String::new()));
                fresh = true;
            }
        }
        if fresh {
            write_table(&table_file, &table)?;
        }
        write_text(&path, &apply_table(&text, &table))?;
        if lines.is_empty() && unused == 0 {
            continue;
        }
        let done = translated(&table);
        let left = |k: usize| Value::from(found[k].iter().filter(|o| !done.contains_key(o.as_str())).count());
        let table_name = Value::String(cfg.rel(&table_file));
        let slots = slot_map(&[
            ("file", Value::String(rel)),
            ("n", Value::from(lines.iter().filter(|l| done.contains_key(**l)).count())),
            ("total", Value::from(lines.len())),
            ("prose", left(PROSE)),
            ("comments", left(COMMENTS)),
            ("code", left(CODE)),
            ("table", table_name.clone()),
        ]);
        let why = "{file}: {n} of {total} Japanese lines translated; to do: {prose} prose, {comments} comments, {code} in code ({table})";
        say(out, TAG, &tr_slots(why, lang, &slots), lang);
        if unused > 0 {
            let slots = slot_map(&[("table", table_name), ("n", Value::from(unused))]);
            let why = "{table}: {n} {n|entry is|entries are} no longer in the .qmd";
            say(out, TAG, &tr_slots(why, lang, &slots), lang);
        }
    }
    Ok(())
}

/// The settings without their Japanese comments; the values stay.
fn clean_config(text: &str) -> String {
    let mut out = Vec::new();
    for (line, m) in text.split('\n').zip(mask_text(text, Lang::Python).split('\n')) {
        match code_of(line, m) {
            Some(code) if has_japanese(&line[code.len()..]) => {
                if !py_strip(code).is_empty() {
                    out.push(code.trim_end_matches(is_py_ws));
                }
            }
            _ => out.push(line),
        }
    }
    out.join("\n")
}

fn package_table(cfg: &Config) -> PathBuf {
    cfg.root.join("analysis").join(SUBDIR).join("package.en.json")
}

pub fn localize_config(cfg: &Config, path: &Path, out: &mut Vec<String>, lang: &str) -> Result<(), Stop> {
    let text = clean_config(&read_text_universal(path)?);
    let lines: Vec<&str> = text.split('\n').filter(|l| has_japanese(l)).map(py_strip).collect();
    let table_file = package_table(cfg);
    let mut table = read_table(&table_file)?;
    let mut fresh = false;
    for line in &lines {
        if !table[CODE].contains_key(*line) {
            table[CODE].insert(line.to_string(), Value::String(String::new()));
            fresh = true;
        }
    }
    if fresh {
        write_table(&table_file, &table)?;
    }
    write_text(path, &apply_table(&text, &table))?;
    let left = lines.iter().filter(|l| table[CODE][**l].as_str().is_none_or(|v| py_strip(v).is_empty())).count();
    if left > 0 {
        let slots = slot_map(&[
            ("file", Value::String(name_of(path))),
            ("n", Value::from(left)),
            ("table", Value::String(cfg.rel(&table_file))),
        ]);
        let why = "{file}: {n} {n|setting has|settings have} Japanese values; to do in {table}";
        say(out, TAG, &tr_slots(why, lang, &slots), lang);
    }
    Ok(())
}

/// The Japanese texts Octavo itself wrote, in English in the package.
pub fn english_records(cfg: &Config, dest: &Path) -> Result<(), Stop> {
    static NOTES: LazyLock<[(Regex, &str); 2]> = LazyLock::new(|| {
        [
            (
                Regex::new(r"(octavo\.R|octavo_helper\.py) の ov_table\(\) が作ったファイル。手で直さない。").unwrap(),
                "Written by ov_table() in ${1}. Do not edit by hand.",
            ),
            (
                Regex::new(r"(\S+) が (\S+) から作ったファイル。手で直さない（\S+ を直す）。").unwrap(),
                "Written by ${1} from ${2}. Do not edit by hand (edit ${2}).",
            ),
        ]
    });
    let dir = cfg.values.get("table_dir").and_then(Value::as_str).ok_or("table_dir")?;
    let mut files = Vec::new();
    walk_files(&dest.join(cfg.rel(Path::new(dir))), &mut files);
    for p in files.iter().filter(|p| TEXT_SUFFIXES.contains(&suffix(p).as_str())) {
        let text = lossy(p)?;
        let mut new = text.clone();
        for (re, english) in NOTES.iter() {
            new = re.replace_all(&new, *english).into_owned();
        }
        if new != text {
            write_text(p, &new)?;
        }
    }
    let requirements = dest.join("requirements.txt");
    if requirements.is_file() {
        write_text(&requirements, &clean_config(&read_text_universal(&requirements)?))?;
    }
    let hashes = dest.join("data").join("HASHES.json");
    if hashes.is_file()
        && let Ok(Value::Object(mut got)) = serde_json::from_str(&read_text_universal(&hashes)?)
        && got.get("_note").is_some_and(|n| has_japanese(&py_str(n)))
    {
        got.insert("_note".into(), Value::String(NOTE_EN.into()));
        write_text(&hashes, &(py_json_dumps_indent(&Value::Object(got)) + "\n"))?;
    }
    Ok(())
}

/// The files Octavo does not translate that still have Japanese, with how many lines. Data and
/// literature are right as they are.
pub fn others_in_japanese(dest: &Path) -> Result<Vec<(String, usize)>, Stop> {
    let mut files = Vec::new();
    walk_files(dest, &mut files);
    sort_paths(&mut files);
    let mut found = Vec::new();
    for p in files {
        let rel = p.strip_prefix(dest).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        let top = rel.split('/').next().unwrap_or_default();
        if !TEXT_SUFFIXES.contains(&suffix(&p).as_str()) || matches!(top, "analysis" | "data" | "inputs") || rel == "README.md" {
            continue;
        }
        let n = lossy(&p)?.split('\n').filter(|l| has_japanese(l)).count();
        if n > 0 {
            found.push((rel, n));
        }
    }
    Ok(found)
}

/// The package's title: a Japanese one by its translation in package.en.json.
pub fn title(cfg: &Config, value: String) -> Result<String, Stop> {
    if !has_japanese(&value) {
        return Ok(value);
    }
    let path = package_table(cfg);
    let mut table = read_table(&path)?;
    if !table[PROSE].contains_key(&value) {
        table[PROSE].insert(value.clone(), Value::String(String::new()));
        write_table(&path, &table)?;
    }
    let done = py_strip(table[PROSE][&value].as_str().unwrap_or_default());
    Ok(if done.is_empty() { value } else { done.to_string() })
}

// ---------------------------------------------------------------- running the package

fn user_values(path: &Path) -> Result<Option<Map<String, Value>>, Stop> {
    let Some(got) = fs::read_to_string(path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
        return Ok(None);
    };
    match got {
        Value::Object(m) => Ok(Some(m.into_iter().filter(|(k, _)| !k.starts_with('_')).collect())),
        _ => Err("a values file that is not a dictionary".into()),
    }
}

/// Equal as Python has it: 1, 1.0 and true are, and a missing value is None.
fn same(a: &Value, b: &Value) -> bool {
    let number = |v: &Value| match v {
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        v => v.as_f64(),
    };
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, x)| y.get(k).is_some_and(|y| same(x, y)))
        }
        _ => match (a.as_i64(), b.as_i64(), number(a), number(b)) {
            (Some(x), Some(y), _, _) => x == y,
            (_, _, Some(x), Some(y)) => x == y,
            _ => a == b,
        },
    }
}

fn copy_folder(src: &Path, dest: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let p = entry?.path();
        let to = dest.join(name_of(&p));
        if p.is_dir() { copy_folder(&p, &to)? } else { copy_file(&p, &to)? }
    }
    Ok(())
}

fn link(src: &Path, dest: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(src, dest);
    #[cfg(windows)]
    let linked = if src.is_dir() {
        std::os::windows::fs::symlink_dir(src, dest)
    } else {
        std::os::windows::fs::symlink_file(src, dest)
    };
    match linked {
        Ok(()) => Ok(()),
        // Windows without the right to make links
        Err(_) if src.is_dir() => copy_folder(src, dest),
        Err(_) => copy_file(src, dest),
    }
}

/// A copy of the package run in a temporary folder. Of the project it sees only the environment.
struct Trial<'a> {
    cfg: &'a Config,
    plan: &'a AnalysisPlan,
    /// Removed at the end.
    _folder: Holder,
    root: PathBuf,
    env: Vec<(String, String)>,
    unset: Vec<&'static str>,
    raw_linked: bool,
    lang: &'a str,
}

impl<'a> Trial<'a> {
    fn new(cfg: &'a Config, plan: &'a AnalysisPlan, package: &Path, plain: bool, lang: &'a str) -> Result<Self, Stop> {
        let folder = Holder::new("octavo-verify-")?;
        let root = folder.0.join("package");
        copy_folder(package, &root)?;
        for name in ENVIRONMENT {
            let src = cfg.root.join(name);
            if src.exists() && !root.join(name).exists() {
                link(&src, &root.join(name))?;
            }
        }
        let at = |p: &Path| p.to_string_lossy().into_owned();
        let ours = ["OCTAVO_ROOT", "OCTAVO_VALUES_DIR", "OCTAVO_FIGURE_DIR", "OCTAVO_TABLE_DIR"];
        let mut env: Vec<(String, String)> =
            child_env(cfg, plan).into_iter().filter(|(k, _)| !ours.contains(&k.as_str())).collect();
        // of the inputs only the copies in the package: seeing the folders here would pass a package
        // that has none
        for inp in crate::inputs::declared(cfg)? {
            env.push((input_env_name(&inp.name), at(&root.join("inputs").join(&inp.name))));
        }
        let mut unset = Vec::new();
        if plain {
            unset.extend(ours);
        } else {
            env.push(("OCTAVO_ROOT".into(), at(&root)));
            for (name, key) in ours[1..].iter().zip(["values_dir", "figure_dir", "table_dir"]) {
                let dir = cfg.values.get(key).and_then(Value::as_str).ok_or("a folder in the settings")?;
                env.push((name.to_string(), at(&root.join(cfg.rel(Path::new(dir))))));
            }
        }
        Ok(Self { cfg, plan, _folder: folder, root, env, unset, raw_linked: false, lang })
    }

    fn render(&self, rel: &str) -> Result<Output, Stop> {
        let mut cmd = ProcessCommand::new(which("quarto").ok_or("no quarto")?);
        cmd.arg("render").arg(self.root.join(rel));
        if let Some(to) = &self.plan.analysis_to {
            cmd.args(["--to", to]);
        }
        cmd.args(&self.plan.analysis_args).current_dir(&self.root).stdin(Stdio::null());
        for name in &self.unset {
            cmd.env_remove(name);
        }
        Ok(cmd.envs(self.env.iter().map(|(k, v)| (k, v))).output()?)
    }

    /// Run one analysis. If it fails in a package without data/raw, try once more with it, to tell a
    /// package that only needs the raw data from one that lacks something else.
    fn run(&mut self, u: &AnalysisUnit, before: &dyn Fn(), out: &mut Vec<String>) -> Result<bool, Stop> {
        let rel = analysis_key(self.cfg, &u.src);
        let unit = |why: &str| tr_pairs(why, self.lang, &[("unit", &rel)]);
        if !self.root.join(&rel).is_file() {
            say(out, VERIFY, &unit("{unit} is not in the package: only analysis/ goes in"), self.lang);
            return Ok(false);
        }
        before();
        let mut r = self.render(&rel)?;
        let raw = self.cfg.root.join("data").join("raw");
        let spare = self.root.join("data").join("raw");
        let has_raw = || fs::read_dir(&raw).is_ok_and(|mut d| d.next().is_some());
        if !r.status.success() && !self.raw_linked && !spare.exists() && has_raw() {
            fs::create_dir_all(self.root.join("data"))?;
            link(&crate::config::py_resolve(&raw)?, &spare)?;
            before();
            r = self.render(&rel)?;
            if r.status.success() {
                let why = "{unit} needs data/raw, which is not in the package. Readers must get it themselves (--with-raw-data adds it, once you have checked it may be shared)";
                out.push(format!("{}{} {}", tr(VERIFY, self.lang), tr("[note]", self.lang), unit(why)));
            }
            self.raw_linked = true;
        }
        if !r.status.success() {
            let said = decode_text(&r.stdout) + &decode_text(&r.stderr);
            let lines: Vec<&str> = py_strip(&said).split('\n').collect();
            let tail = lines[lines.len().saturating_sub(15)..].join("\n");
            say(out, VERIFY, &format!("{}\n{tail}", unit("failed: {unit}")), self.lang);
            return Ok(false);
        }
        Ok(true)
    }
}

fn units(plan: &AnalysisPlan) -> Vec<&AnalysisUnit> {
    plan.units.iter().filter(|u| u.src.is_file()).collect()
}

/// Run the package in a temporary folder and compare its values with the record.
pub fn verify(cfg: &Config, package: &Path, out: &mut Vec<String>, lang: &str) -> Result<bool, Stop> {
    if which("quarto").is_none() {
        say(out, VERIFY, tr("no quarto, so nothing was checked", lang), lang);
        return Ok(false);
    }
    let plan = validate_config(cfg)?;
    let us = units(&plan);
    let mut trial = Trial::new(cfg, &plan, package, false, lang)?;
    let values = trial.root.join(cfg.rel(&plan.values_dir));
    let (mut ok, mut checked) = (true, 0);
    for u in &us {
        let unit = Value::String(analysis_key(cfg, &u.src));
        let slots = |more: &[(&str, Value)]| {
            let mut m = slot_map(&[("unit", unit.clone())]);
            m.extend(slot_map(more));
            m
        };
        if u.manual {
            say(out, VERIFY, &tr_slots("{unit}: not run (manual)", lang, &slots(&[])), lang);
            continue;
        }
        let file = format!("{}.json", py_stem(&u.src));
        let made = values.join(&file);
        let before = || {
            let _ = fs::remove_file(&made);
        };
        if !trial.run(u, &before, out)? {
            ok = false;
            continue;
        }
        checked += 1;
        let (want, got) = (user_values(&plan.values_dir.join(&file))?, user_values(&made)?);
        if want.is_none() && got.is_none() {
            say(out, VERIFY, &tr_slots("{unit}: ran; it records no values", lang, &slots(&[])), lang);
            continue;
        }
        let (want, got) = (want.unwrap_or_default(), got.unwrap_or_default());
        let names: BTreeSet<&str> = want.keys().chain(got.keys()).map(String::as_str).collect();
        let value = |m: &Map<String, Value>, k: &str| m.get(k).cloned().unwrap_or(Value::Null);
        let differ: Vec<&str> = names.iter().copied().filter(|k| !same(&value(&want, k), &value(&got, k))).collect();
        if differ.is_empty() {
            let slots = slots(&[("n", Value::from(want.len()))]);
            say(out, VERIFY, &tr_slots("{unit}: all {n} values match", lang, &slots), lang);
        } else {
            ok = false;
            let slots = slots(&[
                ("n", Value::from(differ.len())),
                ("total", Value::from(names.len())),
                ("names", Value::String(differ[..differ.len().min(12)].join(", "))),
            ]);
            say(out, VERIFY, &tr_slots("{unit}: {n} of {total} values differ: {names}", lang, &slots), lang);
        }
    }
    let manual = us.iter().filter(|u| u.manual).count();
    let slots = slot_map(&[("n", Value::from(checked)), ("total", Value::from(us.len())), ("m", Value::from(manual))]);
    say(out, VERIFY, &tr_slots("checked {n} of {total} analyses; {m} not run (manual)", lang, &slots), lang);
    if checked == 0 {
        say(out, VERIFY, tr("nothing was checked, so this says nothing about the package", lang), lang);
        return Ok(false);
    }
    Ok(ok)
}

/// Run the package after `--standalone` rewrote it. It writes no values any more, so what is looked at
/// is that it runs and that the figures and tables are made again.
pub fn verify_rewritten(cfg: &Config, package: &Path, out: &mut Vec<String>, lang: &str) -> Result<bool, Stop> {
    if which("quarto").is_none() {
        return Ok(false);
    }
    let plan = validate_config(cfg)?;
    let us = units(&plan);
    let mut trial = Trial::new(cfg, &plan, package, true, lang)?;
    let dirs = [&plan.figure_dir, &plan.table_dir].map(|d| trial.root.join(cfg.rel(Path::new(d))));
    let files = || -> BTreeMap<PathBuf, String> {
        let entries = dirs.iter().filter_map(|d| fs::read_dir(d).ok()).flatten().filter_map(Result::ok);
        entries.map(|e| e.path()).filter(|p| p.is_file()).map(|p| (p.clone(), py_stem(&p))).collect()
    };
    let had: BTreeSet<String> = files().into_values().collect();
    // those of an analysis run by hand cannot be made again, so nothing is removed when there is one
    let fresh = !us.iter().any(|u| u.manual);
    if fresh {
        for p in files().keys() {
            fs::remove_file(p)?;
        }
    }
    let (mut ok, mut checked) = (true, 0);
    for u in us.iter().filter(|u| !u.manual) {
        if trial.run(u, &|| (), out)? {
            checked += 1;
            let unit = analysis_key(cfg, &u.src);
            say(out, VERIFY, &tr_pairs("{unit}: the rewritten .qmd runs", lang, &[("unit", &unit)]), lang);
        } else {
            ok = false;
        }
    }
    if fresh && ok {
        let made: BTreeSet<String> = files().into_values().collect();
        let gone: Vec<&str> = had.difference(&made).map(String::as_str).take(12).collect();
        if !gone.is_empty() {
            let why = "not made again by the rewritten analyses: {names} (left over from an older run, or a part of the package that does not run)";
            let text = tr_pairs(why, lang, &[("names", &gone.join(", "))]);
            out.push(format!("{}{} {text}", tr(VERIFY, lang), tr("[note]", lang)));
        }
    }
    Ok(ok && checked > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_are_equal_as_in_python() {
        for (a, b, want) in [
            (json!(1), json!(1.0), true),
            (json!(true), json!(1), true),
            (json!([1, {"a": 2.0}]), json!([1.0, {"a": 2}]), true),
            (json!(null), json!(0), false),
            (json!("1"), json!(1), false),
            (json!(9007199254740993i64), json!(9007199254740992i64), false),
            (json!({"a": null}), json!({}), false),
        ] {
            assert_eq!(same(&a, &b), want, "{a} {b}");
        }
    }

    #[test]
    fn lines_are_sorted_by_how_safe_they_are_to_translate() {
        let qmd = "---\ntitle: \"題\"\n---\n\n本文です。\n\n```{r}\n# 準備\nx <- 1  # 説明\ny <- d[d$k == \"本会議\", ]\n```\n";
        let got = classify(qmd);
        assert_eq!(got[PROSE], ["title: \"題\"", "本文です。"]);
        assert_eq!(got[COMMENTS], ["# 準備", "x <- 1  # 説明"]);
        assert_eq!(got[CODE], ["y <- d[d$k == \"本会議\", ]"]);
    }
}
