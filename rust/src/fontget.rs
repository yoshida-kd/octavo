//! The fonts Octavo's layouts name first (`octavo/backends/typst.py::FONTS`: Inter, BIZ UDGothic,
//! BIZ UDMincho), fetched into the user's cache when the system lacks them, so a PDF is set the
//! same on every machine without installing anything (no package manager, no administrator).
//!
//! Each file is pinned by URL and SHA-256 (the releases the Debian / Ubuntu packages carry, whose
//! glyph metrics give the same pages). `typeset::fonts()` reads the folder after the system's
//! fonts, so an installed copy still wins. Internal command:
//! `octavo font-cache [--get]` prints one JSON line `{dir, missing, got, error}`.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::json;
use sha2::{Digest, Sha256};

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

struct Family {
    family: &'static str,
    source: Source,
}

const FAMILIES: &[Family] = &[
    Family {
        family: "Inter",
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
        family: "BIZ UDGothic",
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
        family: "BIZ UDMincho",
        source: Source::Files(&[
            Single { url: "https://github.com/googlefonts/morisawa-biz-ud-mincho/releases/download/v1.05/BIZUDMincho-Regular.ttf",
                     name: "BIZUDMincho-Regular.ttf",
                     sha256: "a8c855817e5cfcc0366926070639f1dc2752693034ea19ddfc50f9a70ffddac2" },
            Single { url: "https://raw.githubusercontent.com/googlefonts/morisawa-biz-ud-mincho/v1.05/OFL.txt",
                     name: "BIZUDMincho-OFL.txt",
                     sha256: "ef0ed524b3bd012f37015e986809eed6f67905456ebfc1ebd7fcc2765282ee01" },
        ]),
    },
];

/// The folder the fonts are kept in: `<cache>/octavo/fonts/<SET>`.
pub fn dir() -> PathBuf {
    crate::build::templates::cache_base_dir().join("fonts").join(SET)
}

/// The families of the set that Typst cannot see (system, `TYPST_FONT_PATHS`, the cache).
pub fn missing(seen: &HashSet<String>) -> Vec<&'static str> {
    FAMILIES
        .iter()
        .filter(|f| !seen.contains(&f.family.to_lowercase()))
        .map(|f| f.family)
        .collect()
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
    for fam in FAMILIES.iter().filter(|f| missing.contains(&f.family)) {
        if let Err(e) = get_family(fam, &dir) {
            return (got, Some(e));
        }
        got.push(fam.family.to_string());
    }
    (got, None)
}

/// The families Typst sees, lower-cased.
pub fn seen() -> HashSet<String> {
    crate::typeset::fonts().book().families().map(|(f, _)| f.to_lowercase()).collect()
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
    let missing = missing(&seen());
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

    #[test]
    fn every_family_of_the_layouts_is_in_the_set() {
        // octavo/backends/typst.py::FONTS names these first (Latin, then Japanese)
        let names: Vec<&str> = FAMILIES.iter().map(|f| f.family).collect();
        assert_eq!(names, ["Inter", "BIZ UDGothic", "BIZ UDMincho"]);
    }

    #[test]
    fn a_family_typst_sees_is_not_missing() {
        let seen: HashSet<String> = ["inter".to_string(), "biz udgothic".to_string()].into();
        assert_eq!(missing(&seen), ["BIZ UDMincho"]);
    }

    #[test]
    fn urls_are_whole() {
        for fam in FAMILIES {
            if let Source::Files(files) = &fam.source {
                for s in files.iter() {
                    assert!(s.url.starts_with("https://") && s.url.contains("/v1.05/"), "{}", s.name);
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
