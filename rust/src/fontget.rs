//! Fonts: those inside the binary (`embedded`), and those fetched into the user's cache when the system lacks them, so a
//! PDF is set the same on every machine without installing anything (no package manager, no administrator).
//!
//! What is fetched is what the project needs (`Wants`): Inter always (the layouts' Latin sans), BIZ UDGothic and BIZ UDMincho when
//! there is Japanese in it, the rest of Typst's own set when a document asks for it. `octavo tool-get fonts-ja` and the like
//! fetch them ahead, before going offline.
//!
//! Each file is pinned by URL and SHA-256 (the releases the Debian / Ubuntu packages carry, whose
//! glyph metrics give the same pages). `typeset::fonts()` reads the folder after the system's
//! fonts, so an installed copy still wins. Internal command:
//! `octavo font-cache [--get]` prints one JSON line `{dir, missing, got, error}` for the project it is run in.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::json;
use sha2::{Digest, Sha256};
use typst::foundations::Bytes;
use typst::text::{Font, FontInfo};
use typst_kit::fonts::FontStore;

use crate::config::{self, Config};

/// The fonts of Typst's own set (typst-assets 0.15.1, see its NOTICE) that Octavo carries: the text and math that nothing
/// else can stand in for, and code. The others are fetched when a document asks for them (`FAMILIES`).
const CARRIED: [&[u8]; 10] = [
    include_bytes!("fonts/LibertinusSerif-Regular.otf"),
    include_bytes!("fonts/LibertinusSerif-Bold.otf"),
    include_bytes!("fonts/LibertinusSerif-Italic.otf"),
    include_bytes!("fonts/LibertinusSerif-BoldItalic.otf"),
    include_bytes!("fonts/NewCMMath-Book.otf"),
    include_bytes!("fonts/NewCMMath-Bold.otf"),
    include_bytes!("fonts/DejaVuSansMono.ttf"),
    include_bytes!("fonts/DejaVuSansMono-Bold.ttf"),
    include_bytes!("fonts/DejaVuSansMono-Oblique.ttf"),
    include_bytes!("fonts/DejaVuSansMono-BoldOblique.ttf"),
];

pub fn embedded() -> impl Iterator<Item = (Font, FontInfo)> {
    CARRIED.into_iter().flat_map(|data| Font::iter(Bytes::new(data))).map(|font| {
        let info = font.info().clone();
        (font, info)
    })
}

/// Bump when the set changes: a new folder, so an old set is never mixed with a new one.
const SET: &str = "1";

struct Single {
    url: &'static str,
    name: &'static str,
    sha256: &'static str,
}

struct Member {
    path: &'static str,
    name: &'static str,
    sha256: &'static str,
}

enum Source {
    Files(&'static [Single]),
    /// One archive, of which only these members are kept.
    Zip { url: &'static str, sha256: &'static str, members: &'static [Member] },
}

/// What makes a project need a font.
#[derive(PartialEq, Debug, Clone, Copy)]
enum When {
    Always,
    Japanese,
    /// It is named, or a weight only it has is asked for.
    Asked,
}

struct Family {
    /// As it is told to the user.
    name: &'static str,
    /// What Typst must see: a family (lower case), and one weight of it if the family is there without.
    family: &'static str,
    weight: Option<u16>,
    when: When,
    source: Source,
}

const FAMILIES: &[Family] = &[
    Family {
        name: "Inter",
        family: "inter",
        weight: None,
        when: When::Always,
        source: Source::Zip {
            url: "https://github.com/rsms/inter/releases/download/v4.0/Inter-4.0.zip",
            sha256: "ff970a5d4561a04f102a7cb781adbd6ac4e9b6c460914c7a101f15acb7f7d1a4",
            members: &[
                Member { path: "extras/otf/Inter-Regular.otf", name: "Inter-Regular.otf",
                         sha256: "be6d709dcb730ddaf050cbdae6fe89bd56d5d14dc66885639bbf6f06bd03521b" },
                Member { path: "extras/otf/Inter-Bold.otf", name: "Inter-Bold.otf",
                         sha256: "00fd6f4691ee8884a33b46bf45851b341927c37c30064f558e1befb242971c49" },
                Member { path: "extras/otf/Inter-Italic.otf", name: "Inter-Italic.otf",
                         sha256: "f065eb148431a276995ba88b79e9225e4aa05f05b3bfeb857cf0457dcc1064a9" },
                Member { path: "extras/otf/Inter-BoldItalic.otf", name: "Inter-BoldItalic.otf",
                         sha256: "0c9f737ae44cc19dd2962733f6e1a00aa4a53768efc7dd98cd29d3609db311dd" },
                Member { path: "LICENSE.txt", name: "Inter-LICENSE.txt",
                         sha256: "262481e844521b326f5ecd053e59b98c8b2da78c8ee1bdbb6e8174305e54935a" },
            ],
        },
    },
    Family {
        name: "BIZ UDGothic",
        family: "biz udgothic",
        weight: None,
        when: When::Japanese,
        source: Source::Files(&[
            Single { url: "https://github.com/googlefonts/morisawa-biz-ud-gothic/releases/download/v1.05/BIZUDGothic-Regular.ttf",
                     name: "BIZUDGothic-Regular.ttf",
                     sha256: "709fcd41e3209fb765da750472f55ccdf925653e9fa7e1eb007cb65c8f749c75" },
            Single { url: "https://github.com/googlefonts/morisawa-biz-ud-gothic/releases/download/v1.05/BIZUDGothic-Bold.ttf",
                     name: "BIZUDGothic-Bold.ttf",
                     sha256: "98a528b6b638463041968783cc0f63adaf4cdc26f5398afed68bab712d1113f3" },
            Single { url: "https://raw.githubusercontent.com/googlefonts/morisawa-biz-ud-gothic/v1.05/OFL.txt",
                     name: "BIZUDGothic-OFL.txt",
                     sha256: "e753d7155d53c747d037a445e584c8ecfca6dd79846db610417e282a736b28bc" },
        ]),
    },
    Family {
        name: "BIZ UDMincho",
        family: "biz udmincho",
        weight: None,
        when: When::Japanese,
        source: Source::Files(&[
            Single { url: "https://github.com/googlefonts/morisawa-biz-ud-mincho/releases/download/v1.05/BIZUDMincho-Regular.ttf",
                     name: "BIZUDMincho-Regular.ttf",
                     sha256: "a8c855817e5cfcc0366926070639f1dc2752693034ea19ddfc50f9a70ffddac2" },
            Single { url: "https://raw.githubusercontent.com/googlefonts/morisawa-biz-ud-mincho/v1.05/OFL.txt",
                     name: "BIZUDMincho-OFL.txt",
                     sha256: "ef0ed524b3bd012f37015e986809eed6f67905456ebfc1ebd7fcc2765282ee01" },
        ]),
    },
    Family {
        name: "New Computer Modern",
        family: "new computer modern",
        weight: None,
        when: When::Asked,
        source: Source::Files(&[
            Single { url: concat!("https://raw.githubusercontent.com/typst/typst-assets/v0.15.1/files/fonts/", "NewCM10-Regular.otf"),
                     name: "NewCM10-Regular.otf",
                     sha256: "328698d764ccdf7acf6bc1088aefd83a237f6a1d8b812de1e77ac5e4483bf3d1" },
            Single { url: concat!("https://raw.githubusercontent.com/typst/typst-assets/v0.15.1/files/fonts/", "NewCM10-Bold.otf"),
                     name: "NewCM10-Bold.otf",
                     sha256: "40b0b32b63655fe802679ee4a14adb29c762a4712095d9c84cf7df7852b5152e" },
            Single { url: concat!("https://raw.githubusercontent.com/typst/typst-assets/v0.15.1/files/fonts/", "NewCM10-Italic.otf"),
                     name: "NewCM10-Italic.otf",
                     sha256: "a55d07607eec48889b6e7e7d51d7703c3beb915a39690f34fe01b4e2a744a9d6" },
            Single { url: concat!("https://raw.githubusercontent.com/typst/typst-assets/v0.15.1/files/fonts/", "NewCM10-BoldItalic.otf"),
                     name: "NewCM10-BoldItalic.otf",
                     sha256: "fb53f43500c8ffbcc6dfdea5a519961d475543174ea2a0dcbe16c08510299fdf" },
        ]),
    },
    Family {
        name: "New Computer Modern Math Regular",
        family: "new computer modern math",
        weight: Some(400),
        when: When::Asked,
        source: Source::Files(&[
            Single { url: concat!("https://raw.githubusercontent.com/typst/typst-assets/v0.15.1/files/fonts/", "NewCMMath-Regular.otf"),
                     name: "NewCMMath-Regular.otf",
                     sha256: "d66ac1cc91c55c24d3636ae2df1238076debdff51841f9893fc5419cc2df3df7" },
        ]),
    },
    Family {
        name: "Libertinus Serif Semibold",
        family: "libertinus serif",
        weight: Some(600),
        when: When::Asked,
        source: Source::Files(&[
            Single { url: concat!("https://raw.githubusercontent.com/typst/typst-assets/v0.15.1/files/fonts/", "LibertinusSerif-Semibold.otf"),
                     name: "LibertinusSerif-Semibold.otf",
                     sha256: "a4b3f28e85881db34695c1f005e4c79233a6caf3a2bd286c9b418c025fb99308" },
            Single { url: concat!("https://raw.githubusercontent.com/typst/typst-assets/v0.15.1/files/fonts/", "LibertinusSerif-SemiboldItalic.otf"),
                     name: "LibertinusSerif-SemiboldItalic.otf",
                     sha256: "397f0d7aba35ae6a988948ae046c14c6b1e0d270fcc6e292b8bc29fd625c6101" },
        ]),
    },
];

/// The folder the fonts are kept in: `<cache>/octavo/fonts/<SET>`.
pub fn dir() -> PathBuf {
    crate::build::templates::cache_base_dir().join("fonts").join(SET)
}

/// What a project asks for, from its settings, manuscripts, references and Typst files.
pub struct Wants {
    japanese: bool,
    /// The settings and manuscripts: a font named here is chosen (the layouts name BIZ UD as what to fall back on).
    chosen: String,
    /// The Typst files.
    typst: String,
}

/// A weight of 600, and the usual weight in formulas (Typst sets them a little heavier, in a file of its own).
static SEMIBOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""semibold"|weight:\s*600"#).expect("valid"));
static MATH_REGULAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"equation[^\n]*weight:\s*("regular"|400)"#).expect("valid"));
static NEW_CM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)new computer modern(\s*math)?").expect("valid"));

impl Wants {
    /// Every layout as it comes, in a language or in both.
    pub fn language(japanese: bool) -> Wants {
        Wants { japanese, chosen: String::new(), typst: String::new() }
    }

    pub fn project(cfg: &Config) -> Wants {
        let mut files: Vec<PathBuf> = cfg.source.iter().cloned().collect();
        files.extend(cfg.sources().into_iter().map(|(_, p, _)| p));
        if let Some(bib) = cfg.values.get("bib_file").and_then(|v| v.as_str()) {
            files.push(cfg.root.join(bib));
        }
        let mut own = Vec::new();
        typst_files(&cfg.root, &mut own);
        if let Some(dir) = crate::build::templates::user_templates_dir() {
            typst_files(&dir, &mut own);
        }
        let read = |files: &[PathBuf]| -> String {
            files.iter().filter_map(|p| fs::read(p).ok()).map(|b| String::from_utf8_lossy(&b).into_owned() + "\n").collect()
        };
        // (a layout copied from Octavo's has the words of both languages in it)
        let (layouts, drawn): (Vec<_>, Vec<_>) = own.into_iter().partition(|p| p.components().any(|c| c.as_os_str() == "templates"));
        let (chosen, drawn) = (read(&files), read(&drawn));
        let kana = |t: &str| {
            t.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}'))
        };
        let ja = |c: &Config| c.values.get("lang").and_then(|v| v.as_str()) == Some("ja");
        let japanese = ja(cfg)
            || cfg.documents.iter().any(|d| cfg.for_document(d).is_ok_and(|c| ja(&c)))
            || kana(&chosen)
            || kana(&drawn);
        Wants { japanese, chosen, typst: drawn + &read(&layouts) }
    }

    fn asks(&self, re: &Regex) -> bool {
        re.is_match(&self.typst) || re.is_match(&self.chosen)
    }

    fn want(&self, f: &Family) -> bool {
        match f.when {
            When::Always => true,
            When::Japanese => self.japanese || self.chosen.contains(f.name),
            When::Asked if f.weight == Some(600) => self.asks(&SEMIBOLD),
            When::Asked if f.weight == Some(400) => self.asks(&MATH_REGULAR),
            When::Asked => [&self.typst, &self.chosen].iter().any(|t| NEW_CM.captures_iter(t).any(|c| c.get(1).is_none())),
        }
    }
}

/// The Typst files the user wrote (not what a build made, nor packages).
fn typst_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let (name, path) = (e.file_name().to_string_lossy().into_owned(), e.path());
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            if !name.starts_with('.') && !["build", "data", "assets", "renv", "node_modules"].contains(&name.as_str()) {
                typst_files(&path, out);
            }
        } else if name.ends_with(".typ") {
            out.push(path);
        }
    }
}

/// The families, and each with its weights (`family@600`), in lower case.
pub fn seen_in(fonts: &FontStore) -> HashSet<String> {
    let mut out = HashSet::new();
    for (family, infos) in fonts.book().families() {
        let family = family.to_lowercase();
        out.extend(infos.filter_map(|i| fonts.book().info(i)).map(|i| format!("{family}@{}", i.variant.weight.to_number())));
        out.insert(family);
    }
    out
}

/// The fonts `wants` asks for that Typst cannot see (system, `TYPST_FONT_PATHS`, the cache, its own).
pub fn missing(seen: &HashSet<String>, wants: &Wants) -> Vec<&'static str> {
    let has = |f: &Family| match f.weight {
        None => seen.contains(f.family),
        Some(w) => seen.contains(&format!("{}@{w}", f.family)),
    };
    FAMILIES.iter().filter(|f| wants.want(f) && !has(f)).map(|f| f.name).collect()
}

/// `octavo tool-get fonts|fonts-ja|fonts-en`: ahead of going offline. The folder, and whether nothing was missing.
pub fn ahead(which: &str) -> Result<(PathBuf, bool), String> {
    let seen = seen_in(&crate::typeset::fonts());
    let wants = match which {
        "fonts" => Wants { typst: "New Computer Modern\n\"semibold\"\nequation weight: 400".into(), ..Wants::language(true) },
        _ => Wants::language(which == "fonts-ja"),
    };
    let missing = missing(&seen, &wants);
    match get(&missing) {
        (_, Some(why)) => Err(why),
        (got, None) => Ok((dir(), got.is_empty())),
    }
}

pub(crate) fn sha_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    format!("{:x}", h.finalize())
}

pub(crate) fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(300)))
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .header("User-Agent", &format!("octavo/{}", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| format!("{url}: {e}"))
}

/// Write `data` as `dir/name` through a temporary file, so a reader never sees half a font.
fn put(dir: &Path, name: &str, data: &[u8]) -> Result<(), String> {
    let tmp = dir.join(format!(".{name}.{}.part", std::process::id()));
    fs::write(&tmp, data).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, dir.join(name)).map_err(|e| format!("{}: {e}", dir.join(name).display()))
}

pub(crate) fn checked(data: Vec<u8>, sha: &str, what: &str) -> Result<Vec<u8>, String> {
    if sha_hex(&data) == sha {
        Ok(data)
    } else {
        Err(format!("{what}: SHA-256 differs from the pinned one"))
    }
}

/// The members of a zip archive named in `want` (stored or deflated; no zip64, no encryption).
pub(crate) fn unzip(data: &[u8], want: &[&str]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let u16_at = |p: usize| -> Option<usize> { data.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize) };
    let u32_at = |p: usize| -> Option<usize> {
        data.get(p..p + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let bad = || "not a zip archive Octavo can read".to_string();
    // the end of central directory record: the last PK\5\6 (a comment may follow it)
    let eocd = (0..data.len().saturating_sub(21))
        .rev()
        .find(|&p| data[p..p + 4] == [0x50, 0x4b, 0x05, 0x06])
        .ok_or_else(bad)?;
    let count = u16_at(eocd + 10).ok_or_else(bad)?;
    let mut p = u32_at(eocd + 16).ok_or_else(bad)?;
    let mut out = Vec::new();
    for _ in 0..count {
        if data.get(p..p + 4) != Some(&[0x50, 0x4b, 0x01, 0x02][..]) {
            return Err(bad());
        }
        let method = u16_at(p + 10).ok_or_else(bad)?;
        let csize = u32_at(p + 20).ok_or_else(bad)?;
        let usize_ = u32_at(p + 24).ok_or_else(bad)?;
        let nlen = u16_at(p + 28).ok_or_else(bad)?;
        let elen = u16_at(p + 30).ok_or_else(bad)?;
        let clen = u16_at(p + 32).ok_or_else(bad)?;
        let local = u32_at(p + 42).ok_or_else(bad)?;
        let name = String::from_utf8_lossy(data.get(p + 46..p + 46 + nlen).ok_or_else(bad)?).into_owned();
        let p_crc = p + 16;
        p += 46 + nlen + elen + clen;
        if !want.contains(&name.as_str()) {
            continue;
        }
        let start = local + 30 + u16_at(local + 26).ok_or_else(bad)? + u16_at(local + 28).ok_or_else(bad)?;
        let raw = data.get(start..start + csize).ok_or_else(bad)?;
        let bytes = match method {
            0 => raw.to_vec(),
            8 => {
                let mut v = Vec::with_capacity(usize_);
                flate2::read::DeflateDecoder::new(raw).read_to_end(&mut v).map_err(|_| bad())?;
                v
            }
            _ => return Err(bad()),
        };
        let mut crc = flate2::Crc::new();
        crc.update(&bytes);
        if u32_at(p_crc) != Some(crc.sum() as usize) {
            return Err(bad());
        }
        out.push((name, bytes));
    }
    Ok(out)
}

/// Fetch one family into `dir`.
fn get_family(fam: &Family, dir: &Path) -> Result<(), String> {
    match &fam.source {
        Source::Files(files) => {
            for s in files.iter() {
                let data = checked(fetch(s.url, 64 << 20)?, s.sha256, s.name)?;
                put(dir, s.name, &data)?;
            }
        }
        Source::Zip { url, sha256, members } => {
            let zip = checked(fetch(url, 64 << 20)?, sha256, url)?;
            let want: Vec<&str> = members.iter().map(|m| m.path).collect();
            let got = unzip(&zip, &want)?;
            for m in members.iter() {
                let (_, data) = got
                    .iter()
                    .find(|(n, _)| n == m.path)
                    .ok_or_else(|| format!("{url}: no {}", m.path))?;
                put(dir, m.name, &checked(data.clone(), m.sha256, m.name)?)?;
            }
        }
    }
    Ok(())
}

/// Fetch the missing families; returns those fetched, or the first error (those before it kept).
pub fn get(missing: &[&str]) -> (Vec<String>, Option<String>) {
    let dir = dir();
    if let Err(e) = fs::create_dir_all(&dir) {
        return (Vec::new(), Some(format!("{}: {e}", dir.display())));
    }
    let mut got = Vec::new();
    for fam in FAMILIES.iter().filter(|f| missing.contains(&f.name)) {
        if let Err(e) = get_family(fam, &dir) {
            return (got, Some(e));
        }
        got.push(fam.name.to_string());
    }
    (got, None)
}

/// `octavo font-cache [--get]`.
pub fn command(args: &[String]) -> std::process::ExitCode {
    let want_get = match args {
        [] => false,
        [a] if a == "--get" => true,
        _ => {
            eprintln!("usage: octavo font-cache [--get]");
            return std::process::ExitCode::from(2);
        }
    };
    // outside a project: all the layouts use
    let wants = config::load(None).map_or_else(|_| Wants::language(true), |cfg| Wants::project(&cfg));
    let missing = missing(&seen_in(&crate::typeset::fonts()), &wants);
    let (got, error) = if want_get && !missing.is_empty() { get(&missing) } else { (Vec::new(), None) };
    let still: Vec<&str> = missing.iter().copied().filter(|f| !got.iter().any(|g| g == f)).collect();
    println!(
        "{}",
        json!({"dir": dir().to_string_lossy(), "missing": still, "got": got, "error": error})
    );
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wants(japanese: bool, text: &str) -> Vec<&'static str> {
        missing(&seen_in(&own()), &Wants { typst: text.into(), ..Wants::language(japanese) })
    }

    /// A system without any font: only those inside the binary.
    fn own() -> FontStore {
        let mut store = FontStore::new();
        store.extend(embedded());
        store
    }

    #[test]
    fn a_project_gets_the_fonts_of_its_language_and_those_it_names() {
        assert_eq!(wants(false, ""), ["Inter"]);
        assert_eq!(wants(true, ""), ["Inter", "BIZ UDGothic", "BIZ UDMincho"]);
        // named by a layout, to fall back on; chosen in the settings
        assert_eq!(wants(false, "font: (\"Libertinus Serif\", \"BIZ UDMincho\")"), ["Inter"]);
        let w = Wants { chosen: "font = \"BIZ UDGothic\"".into(), ..Wants::language(false) };
        assert_eq!(missing(&seen_in(&own()), &w), ["Inter", "BIZ UDGothic"]);
        assert_eq!(wants(false, "#set text(font: \"New Computer Modern\")"), ["Inter", "New Computer Modern"]);
        assert_eq!(wants(false, "#show math.equation: set text(font: \"New Computer Modern Math\")"), ["Inter"]);
        assert_eq!(wants(false, "#show math.equation: set text(weight: \"regular\")"),
                   ["Inter", "New Computer Modern Math Regular"]);
        assert_eq!(wants(false, "#text(weight: 600)[x]"), ["Inter", "Libertinus Serif Semibold"]);
    }

    #[test]
    fn what_typst_sees_is_not_missing() {
        let seen: HashSet<String> = ["inter".to_string(), "biz udgothic".to_string(), "libertinus serif@600".to_string()].into();
        let w = Wants { typst: "\"semibold\"".into(), ..Wants::language(true) };
        assert_eq!(missing(&seen, &w), ["BIZ UDMincho"]);
    }

    #[test]
    fn the_layouts_own_fonts_are_carried() {
        let seen = seen_in(&own());
        for f in ["libertinus serif@400", "libertinus serif@700", "new computer modern math@450", "new computer modern math@700",
                  "dejavu sans mono@400", "dejavu sans mono@700"] {
            assert!(seen.contains(f), "{f}: {seen:?}");
        }
    }

    #[test]
    fn urls_are_whole() {
        for fam in FAMILIES {
            if let Source::Files(files) = &fam.source {
                for s in files.iter() {
                    assert!(s.url.starts_with("https://") && (s.url.contains("/v1.05/") || s.url.contains("/v0.15.1/")), "{}", s.name);
                }
            }
        }
    }

    #[test]
    fn members_are_read_from_a_zip() {
        // a stored member and a deflated one, written by hand: local headers, central directory, end
        let mut z = Vec::new();
        let mut central = Vec::new();
        let files: [(&str, Vec<u8>, u16); 2] = [
            ("a.txt", b"hello".to_vec(), 0),
            ("b.txt", {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                std::io::Write::write_all(&mut e, b"world world world").unwrap();
                e.finish().unwrap()
            }, 8),
        ];
        let plain: [&[u8]; 2] = [b"hello", b"world world world"];
        for (i, (name, data, method)) in files.iter().enumerate() {
            let off = z.len() as u32;
            z.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0]);
            z.extend_from_slice(&method.to_le_bytes());
            z.extend_from_slice(&[0; 8]);
            z.extend_from_slice(&(data.len() as u32).to_le_bytes());
            z.extend_from_slice(&(plain[i].len() as u32).to_le_bytes());
            z.extend_from_slice(&(name.len() as u16).to_le_bytes());
            z.extend_from_slice(&[0, 0]);
            z.extend_from_slice(name.as_bytes());
            z.extend_from_slice(data);
            central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
            central.extend_from_slice(&method.to_le_bytes());
            let mut crc = flate2::Crc::new();
            crc.update(plain[i]);
            central.extend_from_slice(&[0; 4]);
            central.extend_from_slice(&crc.sum().to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(plain[i].len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&off.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd = z.len() as u32;
        z.extend_from_slice(&central);
        z.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 2, 0, 2, 0]);
        z.extend_from_slice(&(central.len() as u32).to_le_bytes());
        z.extend_from_slice(&cd.to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        let got = unzip(&z, &["b.txt", "a.txt"]).unwrap();
        assert_eq!(got, [("a.txt".to_string(), b"hello".to_vec()),
                         ("b.txt".to_string(), b"world world world".to_vec())]);
    }
}
