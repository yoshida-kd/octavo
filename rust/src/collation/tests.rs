// Ported from unicode-collation 0.1.3.7 (test/unit.hs),
// Copyright (c) 2021 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::*;
use std::cmp::Ordering;
use std::path::PathBuf;

fn our_collator() -> Collator {
    Collator::root().with_variable_weighting(VariableWeighting::Shifted)
}

#[test]
fn sorting_test_1() {
    let coll = our_collator();
    let mut xs = vec!["hi", "hit", "hít", "hat", "hot", "naïve", "nag", "name"];
    xs.sort_by(|a, b| coll.collate(a, b));
    assert_eq!(xs, vec!["hat", "hi", "hit", "hít", "hot", "nag", "naïve", "name"]);
}

#[test]
fn sorting_test_2() {
    let coll = our_collator();
    let mut xs = vec![
        "ｶ",
        "ヵ",
        "abc",
        "abç",
        "ab\u{FFFE}c",
        "ab©",
        "𝒶bc",
        "abC",
        "𝕒bc",
        "File-3",
        "ガ",
        "が",
        "äbc",
        "カ",
        "か",
        "Abc",
        "file-12",
        "filé-110",
    ];
    xs.sort_by(|a, b| coll.collate(a, b));
    assert_eq!(
        xs,
        vec![
            "ab©",
            "abc",
            "abC",
            "𝒶bc",
            "𝕒bc",
            "Abc",
            "abç",
            "äbc",
            "ab\u{FFFE}c",
            "filé-110",
            "file-12",
            "File-3",
            "か",
            "ヵ",
            "カ",
            "ｶ",
            "が",
            "ガ",
        ]
    );
}

#[test]
fn variable_ordering_tests() {
    let input = [
        "de luge",
        "de Luge",
        "de-luge",
        "de-Luge",
        "de\u{2010}luge",
        "de\u{2010}Luge",
        "death",
        "deluge",
        "deLuge",
        "demark",
    ];
    let cases: &[(VariableWeighting, &[&str])] = &[
        (
            VariableWeighting::NonIgnorable,
            &[
                "de luge",
                "de Luge",
                "de-luge",
                "de-Luge",
                "de\u{2010}luge",
                "de\u{2010}Luge",
                "death",
                "deluge",
                "deLuge",
                "demark",
            ],
        ),
        (
            VariableWeighting::Blanked,
            &[
                "death",
                "de luge",
                "de-luge",
                "de\u{2010}luge",
                "deluge",
                "de Luge",
                "de-Luge",
                "de\u{2010}Luge",
                "deLuge",
                "demark",
            ],
        ),
        (
            VariableWeighting::Shifted,
            &[
                "death",
                "de luge",
                "de-luge",
                "de\u{2010}luge",
                "deluge",
                "de Luge",
                "de-Luge",
                "de\u{2010}Luge",
                "deLuge",
                "demark",
            ],
        ),
        (
            VariableWeighting::ShiftTrimmed,
            &[
                "death",
                "deluge",
                "de luge",
                "de-luge",
                "de\u{2010}luge",
                "deLuge",
                "de Luge",
                "de-Luge",
                "de\u{2010}Luge",
                "demark",
            ],
        ),
    ];

    for (w, expected) in cases {
        let coll = Collator::root().with_variable_weighting(*w);
        let mut xs = input.to_vec();
        xs.sort_by(|a, b| coll.collate(a, b));
        assert_eq!(xs, *expected, "weighting {w:?}");
    }
}

#[test]
fn localized_collations() {
    assert_eq!(Collator::from_tag("und").collate("cha", "cza"), Ordering::Less);
    assert_eq!(
        Collator::from_tag("es-u-co-trad").collate("cha", "cza"),
        Ordering::Greater
    );
    assert_eq!(Collator::from_tag("se").collate("ö", "z"), Ordering::Greater);
    assert_eq!(Collator::from_tag("tr").collate("ö", "z"), Ordering::Less);

    let fr_ca = Collator::from_tag("fr-CA-u-kb-true");
    let mut xs = vec![
        "déjà", "Meme", "deja", "même", "dejà", "bpef", "bœg", "Boef", "Mémé", "bœf", "boef",
        "bnef", "pêche", "pèché", "pêché", "pêche", "pêché",
    ];
    xs.sort_by(|a, b| fr_ca.collate(a, b));
    assert_eq!(
        xs,
        vec![
            "bnef", "boef", "Boef", "bœf", "bœg", "bpef", "deja", "dejà", "déjà", "Meme", "même",
            "Mémé", "pêche", "pêche", "pèché", "pêché", "pêché",
        ]
    );

    assert_eq!(
        Collator::from_tag("fr-u-kb-true").collate("coté", "côte"),
        Ordering::Greater
    );
    assert_eq!(
        Collator::from_tag("fr-u-kb-false").collate("coté", "côte"),
        Ordering::Less
    );
    assert_eq!(
        Collator::from_tag("fr-u-kb").collate("coté", "côte"),
        Ordering::Greater
    );
    assert_eq!(
        Collator::from_tag("fr").collate("coté", "côte"),
        Ordering::Less
    );
    assert_eq!(
        Collator::from_tag("en-u-ka-shifted").collate("de-luge", "de Luge"),
        Ordering::Less
    );
    assert_eq!(
        Collator::from_tag("en-u-ka-noignore").collate("de-luge", "de Luge"),
        Ordering::Greater
    );

    let de_phone = Collator::from_tag("de-u-co-phonebk");
    let mut names = vec![
        "Übelacker",
        "Üxküll",
        "Uell",
        "Ülle",
        "Udet",
        "Uffenbach",
        "Ueve",
    ];
    names.sort_by(|a, b| de_phone.collate(a, b));
    assert_eq!(
        names,
        vec![
            "Udet",
            "Übelacker",
            "Uell",
            "Ülle",
            "Ueve",
            "Üxküll",
            "Uffenbach",
        ]
    );

    assert_eq!(
        Collator::from_tag("zh-u-co-pinyin").collate("\u{963F}", "\u{5475}"),
        Ordering::Less
    );
    assert_eq!(
        Collator::from_tag("zh-u-co-stroke").collate("\u{963F}", "\u{5475}"),
        Ordering::Greater
    );
}

#[test]
fn bcp47_lang_parsing_and_roundtrip() {
    let pairs = vec![
        (
            "en",
            Lang {
                language: "en".into(),
                ..Default::default()
            },
        ),
        (
            "en with garbage following",
            Lang {
                language: "en".into(),
                ..Default::default()
            },
        ),
        (
            "en--with garbage following",
            Lang {
                language: "en".into(),
                ..Default::default()
            },
        ),
        (
            "en-US",
            Lang {
                language: "en".into(),
                region: Some("US".into()),
                ..Default::default()
            },
        ),
        (
            "sr_Latn_RS",
            Lang {
                language: "sr".into(),
                script: Some("Latn".into()),
                region: Some("RS".into()),
                ..Default::default()
            },
        ),
        (
            "es-419",
            Lang {
                language: "es".into(),
                region: Some("419".into()),
                ..Default::default()
            },
        ),
        (
            "de-CH-1996",
            Lang {
                language: "de".into(),
                region: Some("CH".into()),
                variants: vec!["1996".into()],
                ..Default::default()
            },
        ),
        (
            "en-u-kr-latin-digit",
            Lang {
                language: "en".into(),
                extensions: vec![("u".into(), vec![("kr".into(), "latin-digit".into())])],
                ..Default::default()
            },
        ),
    ];

    for (tag, expected) in pairs {
        let parsed = parse_lang(tag).unwrap_or_else(|e| panic!("failed to parse {tag:?}: {e}"));
        assert_eq!(parsed, expected, "tag={tag:?}");
        let rendered = render_lang(&expected);
        assert_eq!(
            parse_lang(&rendered).map(|l| render_lang(&l)),
            Ok(rendered),
            "roundtrip failed for {tag:?}"
        );
    }
}

#[test]
fn lang_fallback_behavior() {
    assert_eq!(Collator::from_tag("de").options.lang, None);
    assert_eq!(Collator::from_tag("dt-AT").options.lang, None);
    assert_eq!(
        Collator::from_tag("es-ES").options.lang,
        Some(Lang {
            language: "es".into(),
            ..Default::default()
        })
    );
    assert_eq!(
        Collator::from_tag("de-DE-u-co-phonebk").options.lang,
        Some(Lang {
            language: "de".into(),
            extensions: vec![("u".into(), vec![("co".into(), "phonebk".into())])],
            ..Default::default()
        })
    );
    assert_eq!(
        Collator::from_tag("es-u-co-nonexist-kb").options.lang,
        Some(Lang {
            language: "es".into(),
            ..Default::default()
        })
    );
}

#[test]
fn uca_conformance_tests() {
    let Ok(citeproc_src) = std::env::var("OCTAVO_CITEPROC_SRC") else {
        eprintln!("collation conformance: not checked (OCTAVO_CITEPROC_SRC not set)");
        return;
    };
    let uc_dir = PathBuf::from(&citeproc_src)
        .parent()
        .map(|p| p.join("unicode-collation-0.1.3.7"))
        .unwrap_or_default();
    let shifted_path = uc_dir.join("test/uca-collation-test/CollationTest_SHIFTED_SHORT.txt");
    let non_ign_path = uc_dir.join("test/uca-collation-test/CollationTest_NON_IGNORABLE_SHORT.txt");
    if !shifted_path.is_file() || !non_ign_path.is_file() {
        eprintln!(
            "collation conformance: not checked ({} missing)",
            shifted_path.display()
        );
        return;
    }

    for (weighting, path) in [
        (VariableWeighting::NonIgnorable, non_ign_path),
        (VariableWeighting::Shifted, shifted_path),
    ] {
        let content = std::fs::read_to_string(&path).expect("read conformance file");
        let coll = Collator::root().with_variable_weighting(weighting);
        let mut prev: Option<(usize, String, SortKey)> = None;
        let mut count = 0usize;
        for (idx, line) in content.lines().enumerate() {
            let lineno = idx + 1;
            let trimmed = line.trim();
            if trimmed.is_empty()
                || !trimmed
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_hexdigit)
            {
                continue;
            }
            let mut s = String::new();
            let mut skip = false;
            for tok in trimmed.split_whitespace() {
                if !tok.bytes().all(|b| b.is_ascii_hexdigit()) {
                    break;
                }
                let cp = u32::from_str_radix(tok, 16).unwrap();
                match char::from_u32(cp) {
                    Some('\u{FFFD}') | None => {
                        skip = true;
                        break;
                    }
                    Some(c) => s.push(c),
                }
            }
            if skip || s.is_empty() {
                continue;
            }
            let sk = coll.sort_key(&s);
            if let Some((prev_line, ref prev_s, ref prev_sk)) = prev {
                assert!(
                    prev_sk <= &sk,
                    "UCA conformance failed ({weighting:?}) at line {prev_line} -> {lineno}:\n  {prev_s:?} ({})\n  {s:?} ({})",
                    prev_sk.render(),
                    sk.render()
                );
            }
            prev = Some((lineno, s, sk));
            count += 1;
        }
        assert!(count > 100000, "expected >100k conformance entries, got {count}");
    }
}
