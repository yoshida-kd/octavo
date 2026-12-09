// Ported from citeproc 0.13.0.1 (Citeproc.Locale and Citeproc.Data),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::element::p_locale;
use super::types::{CiteprocError, Locale};
use super::unicode::{Lang, render_lang};
use flate2::read::GzDecoder;
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::OnceLock;

const LOCALES_GZ: &[u8] = include_bytes!("locales.bin.gz");

pub fn parse_locale(xml: &str) -> Result<Locale, CiteprocError> {
    let opts = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml.trim_start(), opts)
        .map_err(|e| CiteprocError::XmlError(e.to_string()))?;
    p_locale(doc.root_element())
}

fn primary_dialect_region(lang: &str) -> Option<Option<&'static str>> {
    match lang {
        "af" => Some(Some("ZA")),
        "ar" => Some(None),
        "bg" => Some(Some("BG")),
        "ca" => Some(Some("AD")),
        "cs" => Some(Some("CZ")),
        "cy" => Some(Some("GB")),
        "da" => Some(Some("DK")),
        "de" => Some(Some("DE")),
        "el" => Some(Some("GR")),
        "en" => Some(Some("US")),
        "es" => Some(Some("ES")),
        "et" => Some(Some("EE")),
        "eu" => Some(None),
        "fa" => Some(Some("IR")),
        "fi" => Some(Some("FI")),
        "fr" => Some(Some("FR")),
        "he" => Some(Some("IL")),
        "hr" => Some(Some("HR")),
        "hu" => Some(Some("HU")),
        "id" => Some(Some("ID")),
        "is" => Some(Some("IS")),
        "it" => Some(Some("IT")),
        "ja" => Some(Some("JP")),
        "km" => Some(Some("KH")),
        "ko" => Some(Some("KR")),
        "la" => Some(None),
        "lt" => Some(Some("LT")),
        "lv" => Some(Some("LV")),
        "mn" => Some(Some("MN")),
        "nb" => Some(Some("NO")),
        "nl" => Some(Some("NL")),
        "nn" => Some(Some("NO")),
        "pl" => Some(Some("PL")),
        "pt" => Some(Some("PT")),
        "ro" => Some(Some("RO")),
        "ru" => Some(Some("RU")),
        "sk" => Some(Some("SK")),
        "sl" => Some(Some("SI")),
        "sr" => Some(Some("RS")),
        "sv" => Some(Some("SE")),
        "th" => Some(Some("TH")),
        "tr" => Some(Some("TR")),
        "uk" => Some(Some("UA")),
        "vi" => Some(Some("VN")),
        "zh" => Some(Some("CN")),
        _ => None,
    }
}

/// Retrieves the "primary dialect" corresponding to a language, e.g. `"lt-LT"` for `"lt"`.
pub fn get_primary_dialect(lang: &Lang) -> Option<Lang> {
    let mb_region = primary_dialect_region(&lang.language)?;
    let mut out = lang.clone();
    out.region = mb_region.map(str::to_string);
    Some(out)
}

static EMBEDDED_LOCALE_XMLS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
static PARSED_LOCALES: OnceLock<BTreeMap<String, OnceLock<Result<Locale, CiteprocError>>>> =
    OnceLock::new();

fn embedded_locale_xmls() -> &'static BTreeMap<String, String> {
    EMBEDDED_LOCALE_XMLS.get_or_init(|| {
        let mut dec = GzDecoder::new(LOCALES_GZ);
        let mut buf = Vec::new();
        dec.read_to_end(&mut buf)
            .expect("decompress embedded locales.bin.gz");
        let mut pos = 0usize;
        let read_u32 = |buf: &[u8], pos: &mut usize| -> u32 {
            let v = u32::from_le_bytes(buf[*pos..*pos + 4].try_into().unwrap());
            *pos += 4;
            v
        };
        let count = read_u32(&buf, &mut pos) as usize;
        let mut map = BTreeMap::new();
        for _ in 0..count {
            let code_len = buf[pos] as usize;
            pos += 1;
            let code = std::str::from_utf8(&buf[pos..pos + code_len])
                .unwrap()
                .to_string();
            pos += code_len;
            let xml_len = read_u32(&buf, &mut pos) as usize;
            let xml = std::str::from_utf8(&buf[pos..pos + xml_len])
                .unwrap()
                .to_string();
            pos += xml_len;
            map.insert(code, xml);
        }
        map
    })
}

fn parsed_locale_slots() -> &'static BTreeMap<String, OnceLock<Result<Locale, CiteprocError>>> {
    PARSED_LOCALES.get_or_init(|| {
        embedded_locale_xmls()
            .keys()
            .map(|k| (k.clone(), OnceLock::new()))
            .collect()
    })
}

fn lookup_embedded_locale(code: &str) -> Option<Result<Locale, CiteprocError>> {
    let slot = parsed_locale_slots().get(code)?;
    let res = slot.get_or_init(|| {
        let xml = embedded_locale_xmls().get(code).unwrap();
        parse_locale(xml)
    });
    Some(res.clone())
}

/// Retrieves the locale defined for the specified language.
/// Implements the locale fallback algorithm described in the CSL 1.0.1 spec.
pub fn get_locale(lang: &Lang) -> Result<Locale, CiteprocError> {
    let to_code = |l: &Lang| -> String {
        match l.region {
            Some(ref r) => format!("{}-{r}", l.language),
            None => l.language.clone(),
        }
    };
    if let Some(res) = lookup_embedded_locale(&to_code(lang)) {
        return res;
    }
    if let Some(prim) = get_primary_dialect(lang)
        && let Some(res) = lookup_embedded_locale(&to_code(&prim))
    {
        return res;
    }
    Err(CiteprocError::LocaleNotFound(render_lang(lang)))
}
