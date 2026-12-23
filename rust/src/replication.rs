//! `octavo bundle --replication`: what is needed to make the results again, handed in after
//! acceptance. Port of `octavo/bundle.py::replication`. Raw data, and the files of declared inputs,
//! go in only with `--with-raw-data`: they may not be ours to share.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::audit::{fmt_commas, session_info};
use crate::build::templates;
use crate::bundle::{Package, Stop, copy_file, name_of, sort_paths};
use crate::cli_json::{AnalysisUnit, analysis_key, analysis_units, qmd_engine, slot_map, tr, tr_pairs, tr_slots};
use crate::config::{self, Config, fnmatch_regex};
use crate::dataset::{self, walk_files, write_text};
use crate::inputs;
use crate::prepare::preprocess::{py_str, py_truthy};
use crate::standalone::{self, Converted, Dirs, Lang, uses_helper};
use crate::translate::{self, HELPERS, SUBDIR, script_lang, suffix};

const TAG: &str = "[replication]";
const STANDALONE: &str = "[standalone]";
/// What Quarto writes beside a `.qmd`.
const RENDERED: [&str; 7] = [".pdf", ".docx", ".html", ".pptx", ".odt", ".epub", ".rtf"];

pub struct Asked {
    pub raw: bool,
    pub standalone: bool,
    pub japanese: bool,
    pub verify: bool,
}

/// The short texts of the package's README; the README itself is a template. In the package's
/// language, not the display's.
struct Notes {
    setup_any: &'static str,
    setup_r: &'static str,
    setup_py: &'static str,
    manual: &'static str,
    packages: &'static str,
    no_record: &'static str,
    no_session: &'static str,
    no_raw: &'static str,
    input_with: &'static str,
    input_without: &'static str,
    input_project: &'static str,
}

const NOTES_JA: Notes = Notes {
    setup_any: "分析が使う R や Python のパッケージを入れる。",
    setup_r: "次の版で R のパッケージを入れる（`renv.lock`）。実行すると、このフォルダに `renv/` と `.Rprofile` ができる。",
    setup_py: "次の版で Python のパッケージを入れる（`requirements.txt`）。仮想環境の中で実行するとよい。",
    manual: "次の分析は上の手順に入れていない。手で実行する印が付いている（時間がかかる、データを取りに行く など）もので、その結果はこのパッケージに入っている。",
    packages: "（パッケージ {n} 件）",
    no_record: "（記録がない）",
    no_session: "（記録がない。`octavo analysis run` を1度実行すると `assets/values/*.json` に `_session` として残る）",
    no_raw: "（原データは含めていない）",
    input_with: "ほかのプロジェクトやフォルダーから読んだデータ",
    input_without: "ほかのプロジェクトやフォルダーから読んだデータ（ファイルは含めていない）",
    input_project: "。出所の記録として、それを作った分析とハッシュ値",
};

const NOTES_EN: Notes = Notes {
    setup_any: "Install the R or Python packages the analysis uses.",
    setup_r: "Install the R packages at the recorded versions (`renv.lock`). This adds `renv/` and `.Rprofile` to this folder.",
    setup_py: "Install the Python packages at the recorded versions (`requirements.txt`), best in a virtual environment.",
    manual: "These analyses are not in the steps above. They are marked to be run by hand (they take long or fetch data, for instance), and their results are in this package.",
    packages: " ({n} packages)",
    no_record: "(none recorded)",
    no_session: "(none recorded — run `octavo analysis run` once and it is kept in `assets/values/*.json` as `_session`)",
    no_raw: " (raw data not included)",
    input_with: "data read from another project or folder",
    input_without: "data read from another project or folder (the files are not included)",
    input_project: "; the analysis that made it and its fingerprints, for the record",
};

fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{} bytes", fmt_commas(bytes as i64));
    }
    let mut n = bytes as f64 / 1024.0;
    let mut unit = "KB";
    for next in ["MB", "GB"] {
        if n < 1024.0 {
            break;
        }
        n /= 1024.0;
        unit = next;
    }
    let text = format!("{n:.1}");
    let (whole, part) = text.split_once('.').unwrap_or((&text, "0"));
    format!("{}.{part} {unit}", fmt_commas(whole.parse().unwrap_or(0)))
}

/// `PurePath.match`: the pattern's parts against the path's last ones.
fn matches(rel: &str, patterns: &[Vec<regex::Regex>]) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    patterns.iter().any(|pat| {
        pat.len() <= parts.len() && pat.iter().rev().zip(parts.iter().rev()).all(|(re, part)| re.is_match(part))
    })
}

fn exclusions(cfg: &Config) -> Result<Vec<Vec<regex::Regex>>, Stop> {
    let bad = "replication_exclude";
    let list = match cfg.values.get("replication_exclude").filter(|v| py_truthy(v)) {
        None => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(bad.into()),
    };
    let mut out = Vec::new();
    for pat in list {
        let pat = pat.as_str().filter(|p| !p.is_empty() && !p.starts_with('/')).ok_or(bad)?;
        let parts: Vec<_> = pat.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
        if parts.is_empty() || cfg!(windows) {
            return Err(bad.into());
        }
        out.push(parts.into_iter().map(fnmatch_regex).collect::<Result<_, _>>()?);
    }
    Ok(out)
}

struct Copier<'a> {
    dest: &'a Path,
    res: &'a mut Package,
    exclude: Vec<Vec<regex::Regex>>,
}

impl Copier<'_> {
    fn one(&mut self, src: &Path, rel: &str) -> Result<(), Stop> {
        if src.is_file() {
            let out = self.dest.join(rel);
            out.parent().map_or(Ok(()), fs::create_dir_all)?;
            copy_file(src, &out)?;
            self.res.files.push(out);
        }
        Ok(())
    }

    /// The files under a folder but hidden and excluded ones; how many.
    fn tree(&mut self, src: &Path, rel_root: &str, skip: &dyn Fn(&Path) -> bool) -> Result<usize, Stop> {
        let mut files = Vec::new();
        walk_files(src, &mut files);
        sort_paths(&mut files);
        let mut n = 0;
        for p in files {
            let rel = p.strip_prefix(src).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            if rel.split('/').any(|x| x.starts_with('.')) || skip(&p) {
                continue;
            }
            let rel = format!("{rel_root}/{rel}");
            if !matches(&rel, &self.exclude) {
                self.one(&p, &rel)?;
                n += 1;
            }
        }
        Ok(n)
    }

    fn say(&mut self, text: &str, lang: &str) {
        self.res.say(TAG, text, lang);
    }
}

/// What Quarto made by running: it can be made again.
fn made_by_quarto(p: &Path, base: &Path, pycache: bool) -> bool {
    let rel = p.strip_prefix(base).unwrap_or(p);
    let folders = rel.parent().into_iter().flat_map(Path::components).map(|c| c.as_os_str().to_string_lossy());
    folders.into_iter().any(|x| x.ends_with("_files") || x.ends_with("_cache") || (pycache && x == "__pycache__"))
        || (RENDERED.contains(&suffix(p).as_str()) && p.with_extension("qmd").is_file())
}

/// The README's "setting up" and "running it again".
fn steps(cfg: &Config, units: &[AnalysisUnit], dest: &Path, notes: &Notes) -> (String, String) {
    let us: Vec<(String, &AnalysisUnit)> =
        units.iter().map(|u| (analysis_key(cfg, &u.src), u)).filter(|(k, _)| dest.join(k).is_file()).collect();
    let engines: BTreeSet<&str> = us.iter().filter(|(_, u)| u.src.is_file()).map(|(_, u)| qmd_engine(&u.src)).collect();
    let mut blocks = Vec::new();
    if (engines.is_empty() || engines.iter().any(|e| e.split('+').any(|x| x == "r"))) && dest.join("renv.lock").is_file() {
        blocks.push(format!(
            "{}\n\n    Rscript -e 'install.packages(\"renv\")'\n    Rscript -e 'renv::activate()'\n    Rscript -e 'renv::restore(prompt = FALSE)'",
            notes.setup_r
        ));
    }
    if engines.iter().any(|e| e.contains("python")) && dest.join("requirements.txt").is_file() {
        blocks.push(format!("{}\n\n    pip install -r requirements.txt", notes.setup_py));
    }
    let setup = if blocks.is_empty() { notes.setup_any.to_string() } else { blocks.join("\n\n") };
    let list = |manual: bool, line: &dyn Fn(&str) -> String| {
        us.iter().filter(|(_, u)| u.manual == manual).map(|(k, _)| line(k)).collect::<Vec<_>>().join("\n")
    };
    let mut run = list(false, &|k| format!("    quarto render {k}"));
    if run.is_empty() {
        run = "    quarto render analysis/*.qmd".into();
    }
    let by_hand = list(true, &|k| format!("- `{k}`"));
    if !by_hand.is_empty() {
        run += &format!("\n\n{}\n\n{by_hand}", notes.manual);
    }
    (setup, run)
}

// ---------------------------------------------------------------- without the helper

/// The package's `.qmd` files, and its `.R` / `.py` files but the helpers.
fn analysis_files(dest: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let base = dest.join("analysis");
    let mut files = Vec::new();
    walk_files(&base, &mut files);
    sort_paths(&mut files);
    let is_helper = |p: &Path| p.parent() == Some(&base) && HELPERS.iter().any(|(n, _)| name_of(p) == *n);
    let qmds = files.iter().filter(|p| suffix(p) == ".qmd").cloned().collect();
    (qmds, files.into_iter().filter(|p| script_lang(p).is_some() && !is_helper(p)).collect())
}

fn convert(cfg: &Config, dest: &Path, qmd: &Path, lang: &str) -> Result<Converted, Stop> {
    let dir = |k: &str| cfg.values.get(k).and_then(Value::as_str).map(|d| cfg.rel(Path::new(d))).ok_or("a folder");
    let dirs = Dirs { values: dir("values_dir")?, figures: dir("figure_dir")?, tables: dir("table_dir")? };
    let up = qmd.strip_prefix(dest).unwrap_or(qmd).components().count() - 1;
    let text = crate::cli_json::read_text_universal(qmd)?;
    let snippet = |name: &str| {
        templates::read_template(&format!("replication/standalone/{name}"), Some(&cfg.root))
            .map_err(|_| "a template that cannot be read".to_string())
    };
    standalone::convert(&text, &dirs, up, &snippet, lang).map_err(Stop::Python)
}

fn leans_on_helper(p: &Path) -> Result<bool, Stop> {
    Ok(uses_helper(&crate::analysis::decode_text(&fs::read(p)?)))
}

/// The languages whose helper stays after `--standalone`; nothing is rewritten yet.
fn helpers_kept(cfg: &Config, dest: &Path, lang: &str) -> Result<BTreeSet<Lang>, Stop> {
    let (qmds, scripts) = analysis_files(dest);
    let mut keeps = BTreeSet::new();
    for qmd in qmds {
        keeps.extend(convert(cfg, dest, &qmd, lang)?.keeps);
    }
    for p in scripts {
        if leans_on_helper(&p)? {
            keeps.extend(script_lang(&p));
        }
    }
    Ok(keeps)
}

/// Take the helper out of the package's `.qmd` files. True: nothing needs it any more, and it is gone.
fn make_standalone(cfg: &Config, dest: &Path, res: &mut Package, lang: &str) -> Result<bool, Stop> {
    let (qmds, scripts) = analysis_files(dest);
    let rel = |p: &Path| p.strip_prefix(dest).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let mut keeps = BTreeSet::new();
    for qmd in qmds {
        let rel = rel(&qmd);
        let got = convert(cfg, dest, &qmd, lang)?;
        write_text(&qmd, &got.text)?;
        keeps.extend(got.keeps);
        let slots = slot_map(&[
            ("file", Value::String(rel.clone())),
            ("n", Value::from(got.replaced)),
            ("m", Value::from(got.left.len())),
        ]);
        res.say(STANDALONE, &tr_slots("{file}: replaced {n} {n|call|calls}, left {m}", lang, &slots), lang);
        res.report.extend(got.left.iter().map(|l| format!("  {rel}:{}: {} — {}", l.line, l.call, l.why)));
    }
    for p in scripts {
        if leans_on_helper(&p)? {
            keeps.extend(script_lang(&p));
            let why = "{file} uses the helper; it is left as it is";
            res.say(STANDALONE, &tr_pairs(why, lang, &[("file", &rel(&p))]), lang);
        }
    }
    for (name, of) in HELPERS {
        let helper = dest.join("analysis").join(name);
        if !keeps.contains(&of) && helper.is_file() {
            fs::remove_file(&helper)?;
            res.files.retain(|p| *p != helper);
        }
    }
    if !keeps.is_empty() {
        let why = "some analyses still use the helper, so it stays in the package and they run as they are";
        res.say(STANDALONE, tr(why, lang), lang);
    }
    Ok(keeps.is_empty())
}

// ---------------------------------------------------------------- the package

/// An input, and files of it by their path in it.
type Used = (inputs::Input, BTreeMap<String, PathBuf>);

/// The files of each declared input that `deps` name, by their path in it.
fn input_files(cfg: &Config, units: &[AnalysisUnit]) -> Result<Vec<Used>, Stop> {
    let mut out: Vec<_> = inputs::declared(cfg)?.into_iter().map(|i| (i, BTreeMap::new())).collect();
    for p in units.iter().flat_map(|u| &u.deps) {
        if let Some((rel, files)) =
            out.iter_mut().find_map(|(i, files)| Some((p.strip_prefix(&i.path).ok()?.to_path_buf(), files)))
        {
            files.insert(rel.to_string_lossy().replace('\\', "/"), p.clone());
        }
    }
    Ok(out)
}

pub fn gather(cfg: &Config, dest: &Path, asked: &Asked, lang: &str) -> Result<Package, Stop> {
    let notes = if asked.japanese { &NOTES_JA } else { &NOTES_EN };
    let setting = |k: &str| cfg.values.get(k).and_then(Value::as_str).map(PathBuf::from).ok_or("a folder in the settings");
    let units = analysis_units(cfg)?;
    let mut res = Package::new();
    fs::create_dir_all(dest)?;
    let mut to = Copier { dest, res: &mut res, exclude: exclusions(cfg)? };
    let nothing = |_: &Path| false;

    // -- the analysis, and what it made
    let analysis = cfg.root.join("analysis");
    let translations = analysis.join(SUBDIR);
    let n = to.tree(&analysis, "analysis", &|p| p.starts_with(&translations) || made_by_quarto(p, &analysis, true))?;
    to.say(&format!("analysis {n}"), lang);
    // in the same places as in the project; figures and tables made by hand are the paper's sources too
    for key in ["values_dir", "figure_dir", "table_dir", "figure_src_dir", "table_src_dir"] {
        let dir = setting(key)?;
        let label = cfg.rel(&dir);
        if Path::new(&label).is_absolute() {
            return Err("a folder outside the project".into());
        }
        let n = to.tree(&dir, &label, &nothing)?;
        to.say(&format!("{label} {n}"), lang);
    }
    let bib = setting("bib_file")?;
    to.one(&bib, &name_of(&bib))?;
    for record in ["renv.lock", "requirements.txt", "_quarto.yml"] {
        to.one(&cfg.root.join(record), record)?;
    }
    if let Some(source) = &cfg.source {
        to.one(source, &name_of(source))?;
    }

    // -- the data; raw data only when asked
    let data = cfg.root.join("data");
    let before = to.res.files.len();
    let n = to.tree(&data.join("derived"), "data/derived", &nothing)?;
    let size: u64 = to.res.files[before..].iter().filter_map(|p| fs::metadata(p).ok()).map(|m| m.len()).sum();
    to.say(&format!("data/derived {n}{}", if n > 0 { format!(" ({})", human_size(size)) } else { String::new() }), lang);
    let careful = tr("(make sure this data may be redistributed)", lang);
    if asked.raw {
        let n = to.tree(&data.join("raw"), "data/raw", &nothing)?;
        to.say(&format!("data/raw {n} {careful}"), lang);
    } else {
        let why = "data/raw is not included (--with-raw-data adds it, once you have checked it may be shared)";
        to.say(tr(why, lang), lang);
    }

    // -- the inputs: data someone else made, so as raw data. Of another Octavo project, the analysis that
    //    made it and its hashes go in for the record
    let used = input_files(cfg, &units)?;
    let mut input_lines = String::new();
    for (inp, files) in &used {
        let name = &inp.name;
        if !inp.path.is_dir() {
            let why = "input {name}: its folder is not there, so nothing of it goes in";
            let text = tr_pairs(why, lang, &[("name", name)]);
            to.res.report.push(format!("{}{} {text}", tr(TAG, lang), tr("[warning]", lang)));
            continue;
        }
        let files: Vec<_> = files.iter().filter(|(_, p)| p.is_file()).collect();
        if asked.raw {
            for (rel, p) in &files {
                let rel = format!("inputs/{name}/{rel}");
                if !matches(&rel, &to.exclude) {
                    to.one(p, &rel)?;
                }
            }
            to.say(&format!("inputs/{name} {} {careful}", files.len()), lang);
        } else {
            let why = "the files of input {name} are not included ({n} named in deps; --with-raw-data adds them, once you have checked they may be shared)";
            let slots = slot_map(&[("name", Value::String(name.clone())), ("n", Value::from(files.len()))]);
            to.say(&tr_slots(why, lang, &slots), lang);
        }
        let is_project = config::find(&inp.path).is_some();
        if is_project {
            let theirs = inp.path.join("analysis");
            to.tree(&theirs, &format!("inputs/{name}/analysis"), &|p| made_by_quarto(p, &theirs, false))?;
            to.one(&inp.path.join("data").join("HASHES.json"), &format!("inputs/{name}/data/HASHES.json"))?;
        }
        input_lines += &format!(
            "{:<21}{}{}",
            format!("\n    inputs/{name}/"),
            if asked.raw { notes.input_with } else { notes.input_without },
            if is_project { notes.input_project } else { "" }
        );
    }
    let manifest = data.join("HASHES.json");
    if used.iter().any(|(_, f)| !f.is_empty()) && manifest.is_file() && dataset::Record::read(cfg).inputs.is_empty() {
        let text = tr("data/HASHES.json does not record the inputs yet: octavo data hash records them", lang);
        to.res.report.push(format!("{}{} {text}", tr(TAG, lang), tr("[note]", lang)));
    }

    // -- the hashes: what was used is told even where the data is not included
    if !manifest.is_file() {
        dataset::write(cfg).map_err(Stop::Python)?;
        to.say(tr("there was no data/HASHES.json, so it was written", lang), lang);
    }
    to.one(&manifest, "data/HASHES.json")?;

    // -- the README, and the translations
    let sessions = session_info(&setting("values_dir")?);
    let line = |(file, v): &(String, serde_json::Map<String, Value>)| {
        let part = |k: &str, none: &str| v.get(k).map_or_else(|| none.to_string(), py_str);
        let packages = match v.get("packages").filter(|p| py_truthy(p)) {
            Some(Value::Object(p)) => p.len(),
            Some(Value::Array(p)) => p.len(),
            _ => 0,
        };
        let packages = if packages > 0 { notes.packages.replace("{n}", &packages.to_string()) } else { String::new() };
        format!("- `{file}`: {} {} / {}{packages}", part("engine", "?"), part("version", ""), part("platform", ""))
    };
    let mut session =
        if sessions.is_empty() { notes.no_session.to_string() } else { sessions.iter().map(line).collect::<Vec<_>>().join("\n") };
    let title = cfg.values.get("meta").and_then(|m| m.get("title")).filter(|t| py_truthy(t)).map(py_str);
    let mut title = title.unwrap_or_else(|| name_of(&cfg.root));
    let config_copy = cfg.source.as_ref().map(|s| dest.join(name_of(s)));
    if !asked.japanese {
        title = translate::title(cfg, title)?;
        // the helper and the settings that --standalone takes out are not translated
        let kept = if asked.standalone { helpers_kept(cfg, dest, lang)? } else { HELPERS.map(|(_, l)| l).into() };
        let without: Vec<&str> = HELPERS.iter().filter(|(_, l)| !kept.contains(l)).map(|(n, _)| *n).collect();
        translate::localize(cfg, dest, &without, &mut res.report, lang)?;
        if let Some(copy) = config_copy.as_ref().filter(|c| c.is_file() && (!kept.is_empty() || !asked.standalone)) {
            translate::localize_config(cfg, copy, &mut res.report, lang)?;
        }
        translate::english_records(cfg, dest)?;
    }
    if asked.verify && !translate::verify(cfg, dest, &mut res.report, lang)? {
        res.ok = false;
    }
    let free = asked.standalone && make_standalone(cfg, dest, &mut res, lang)?;
    if asked.verify && asked.standalone && res.ok && !translate::verify_rewritten(cfg, dest, &mut res.report, lang)? {
        res.ok = false;
    }
    if !asked.japanese {
        let others = translate::others_in_japanese(dest)?;
        if !others.is_empty() {
            let files = others.iter().map(|(name, n)| format!("{name} ({n})")).collect::<Vec<_>>().join(", ");
            let why = "Japanese remains in these files, which Octavo does not translate (they come from the analysis or the settings): {files}";
            let text = tr_pairs(why, lang, &[("files", &files)]);
            res.report.push(format!("{}{} {text}", tr("[translation]", lang), tr("[note]", lang)));
        }
    }
    if let Some(copy) = config_copy.filter(|c| free && c.is_file()) {
        fs::remove_file(&copy)?;
        res.files.retain(|p| *p != copy);
    }
    if free && sessions.is_empty() {
        session = notes.no_record.into();
    }
    let (setup, run) = steps(cfg, &units, dest, notes);
    let page = format!(
        "replication/{}/{}",
        if asked.japanese { "ja" } else { "en" },
        if free { "README-standalone.md" } else { "README.md" }
    );
    let readme = templates::read_template(&page, Some(&cfg.root))?
        .replace("@@TITLE@@", &title)
        .replace("@@SESSION@@", &session)
        .replace("@@SETUP@@", &setup)
        .replace("@@RUN@@", &run)
        .replace("@@RAWNOTE@@", &format!("{}{input_lines}", if asked.raw { "" } else { notes.no_raw }));
    write_text(&dest.join("README.md"), &readme)?;
    res.files.push(dest.join("README.md"));
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_as_python_writes_them() {
        for (n, want) in [(0, "0 bytes"), (1023, "1,023 bytes"), (1024, "1.0 KB"), (1_600_000, "1.5 MB"), (5 << 40, "5,120.0 GB")] {
            assert_eq!(human_size(n), want);
        }
    }

    #[test]
    fn patterns_match_from_the_right() {
        let pats = |p: &[&str]| p.iter().map(|p| p.split('/').map(|x| fnmatch_regex(x).unwrap()).collect()).collect::<Vec<_>>();
        assert!(matches("analysis/a/b.csv", &pats(&["*.csv"])));
        assert!(matches("analysis/a/b.csv", &pats(&["a/*"])));
        assert!(!matches("analysis/a/b.csv", &pats(&["analysis/*"])));
        assert!(!matches("b.csv", &pats(&["a/b.csv"])));
    }
}
