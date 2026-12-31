use super::*;

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "octavo-build-test-{label}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn refuses_unknown_and_non_typst_targets() {
    let dir = temp_dir("refuse");
    fs::write(dir.join("octavo.toml"), "lang = \"en\"\n").unwrap();
    fs::write(dir.join("draft.md"), "# Title\n\nBody.\n").unwrap();
    let cfg = dir.join("octavo.toml");

    assert_eq!(
        requests(&cfg, "paper", "unknown-target", false, false, true, true, "2026-01-02"),
        Err(Refused)
    );
    for non_typst in ["latex", "tex", "docx", "word", "beamer"] {
        assert_eq!(
            requests(&cfg, "paper", non_typst, false, false, true, true, "2026-01-02"),
            Err(Refused),
            "expected refusal for {non_typst}"
        );
    }
    assert_eq!(
        requests(&cfg, "no-such-doc", "typst", false, false, true, true, "2026-01-02"),
        Err(Refused)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn aliases_today_handout_anonymous_native_citations_and_figure_ext() {
    let dir = temp_dir("opts");
    fs::write(
        dir.join("octavo.toml"),
        r#"
lang = "en"
typst_citations = "native"

[figure_ext]
typst-slides-handout = ".svg"

[theorem_envs]
case = "Study"
claim = { name = { ja = "主張", en = "Claim" }, counter = "case" }
hint = { name = "Hint", numbered = false }
"#,
    )
    .unwrap();
    fs::write(dir.join("slides.md"), "---\ntitle: Talk\n---\n\n# Slide 1\n\nHello.\n").unwrap();
    let cfg = dir.join("octavo.toml");

    let reqs = requests(
        &cfg,
        "slides",
        "slides-handout",
        false,
        true,
        false,
        true,
        "2025-07-04",
    )
    .expect("should build requests");

    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].0, "session");
    assert_eq!(reqs[1].0, "preprocess");

    for (_, req) in &reqs {
        assert_eq!(req["today"], json!("2025-07-04"));
        assert_eq!(req["backend"]["name"], json!("typst-slides-handout"));
        assert_eq!(req["backend"]["figure_ext"], json!(".svg"));
        assert_eq!(req["backend"]["uses_citeproc"], json!(false));
        assert_eq!(req["ctx"]["anonymous"], json!(true));
        assert_eq!(req["ctx"]["citations"], json!(false));
        let keep: Vec<&str> = req["ctx"]["keep_classes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(!keep.contains(&"screen"));
        assert!(keep.contains(&"anonymous"));
        assert!(keep.contains(&"slides"));
        assert!(keep.contains(&"slides-handout"));
        assert!(keep.contains(&"typst-slides-handout"));

        let envs = req["ctx"]["envs"].as_array().unwrap();
        assert_eq!(envs[0][0], json!("case"));
        assert_eq!(envs[0][1]["word"], json!("Study"));
        assert_eq!(envs[0][1]["counter"], json!("case"));
        let claim = envs.iter().find(|e| e[0] == json!("claim")).unwrap();
        assert_eq!(claim[1]["word"], json!("Claim"));
        assert_eq!(claim[1]["counter"], json!("case"));
        let hint = envs.iter().find(|e| e[0] == json!("hint")).unwrap();
        assert_eq!(hint[1]["word"], json!("Hint"));
        assert_eq!(hint[1]["counter"], Value::Null);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn appendix_layout_comment_stripping() {
    let typst = config::backend_attrs("typst").unwrap();
    assert!(!includes_appendix("// #include \"appendix.typ\"\n", typst));
    assert!(includes_appendix("#include \"appendix.typ\"\n", typst));
    let latex = config::backend_attrs("latex").unwrap();
    assert!(!includes_appendix("50\\% % \\input{appendix}\n", latex));
    assert!(includes_appendix("\\input{appendix.tex}\n", latex));
    assert!(!splits_appendix("// octavo-part\n"));
    assert!(splits_appendix("#let p = octavo-part\n"));
}

#[test]
fn build_typst_handout_slides_speaker_script_and_put_text() {
    let dir = temp_dir("slides-notes");
    fs::write(
        dir.join("octavo.toml"),
        r#"
lang = "en"
csl = "chicago-author-date"

[documents.talk]
src = "talk.md"
profile = "slides"
targets = ["typst-slides", "typst-slides-handout", "typst-notes"]
"#,
    )
    .unwrap();
    fs::write(
        dir.join("talk.md"),
        "---\ntitle: My Talk\nauthor: Alice\ndate: today\n---\n\n# Intro\n\n## Slide 1\n\nHello.\n\n::: {.screen-only}\nSecret.\n:::\n\n::: notes\nSpeaker note one.\n:::\n",
    )
    .unwrap();
    fs::write(dir.join("literature.bib"), "").unwrap();
    let cfg = dir.join("octavo.toml");

    let handout = build_typst(
        &cfg,
        "talk",
        "typst-slides-handout",
        false,
        true,
        false,
        true,
        "2026-05-01",
    )
    .expect("slides-handout build");
    assert!(handout.ok);
    assert_eq!(handout.outputs.len(), 1);
    let htext = fs::read_to_string(&handout.outputs[0]).unwrap();
    assert!(!htext.contains("Secret."));
    assert!(htext.contains("author: none"));
    assert!(htext.contains("date: [May 1, 2026]"));
    // report lines follow the display language: the tag in it, the English text only in English
    let anon = format!("{} ", tag("anonymous"));
    assert!(handout.report.iter().any(|l| l.starts_with(&anon)));

    let notes = build_typst(
        &cfg,
        "talk",
        "typst-notes",
        false,
        false,
        false,
        true,
        "2026-05-01",
    )
    .expect("typst-notes build");
    assert!(notes.ok);
    let ntext = fs::read_to_string(&notes.outputs[0]).unwrap();
    assert!(ntext.contains("#octavo-script(json(\"talk.notes.json\")"));
    assert!(ntext.contains("Speaker note one."));
    let script = if crate::i18n::language() == "en" {
        "[script] 1 note under the slides of ".to_string()
    } else {
        format!("{} ", tag("script"))
    };
    assert!(notes.report.iter().any(|l| l.starts_with(&script)));

    // put_text returns false when content is unchanged
    assert!(!put_text(&notes.outputs[0], &ntext).unwrap());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn build_typst_csl_download_refusal_and_offline_error() {
    let dir = temp_dir("csl-missing");
    fs::write(
        dir.join("octavo.toml"),
        "lang = \"en\"\ncsl = \"definitely-not-a-cached-csl-xyz-999\"\n",
    )
    .unwrap();
    fs::write(dir.join("handout.md"), "# Section\n\nBody.\n").unwrap();
    fs::write(dir.join("literature.bib"), "").unwrap();
    let cfg = dir.join("octavo.toml");

    // Online: there is no such style to fetch (or no network), and the report says so
    let res = build_typst(&cfg, "handout", "typst", false, false, true, false, "2026-05-01")
        .expect("a style that cannot be fetched should not refuse");
    assert!(!res.ok && res.report[0].contains("definitely-not-a-cached-csl-xyz-999"));

    // Offline: returns ok=false with [stopped] message
    let res = build_typst(&cfg, "handout", "typst", false, false, true, true, "2026-05-01")
        .expect("offline missing CSL should return ok=false, not refuse");
    assert!(!res.ok);
    assert!(res.report[0].contains("definitely-not-a-cached-csl-xyz-999"));

    // Non-Typst refused; typst-poster builds natively
    assert!(build_typst(&cfg, "handout", "latex", false, false, false, true, "2026-05-01").is_err());
    let poster = build_typst(&cfg, "handout", "typst-poster", false, false, false, true, "2026-05-01")
        .expect("typst-poster should build natively");
    assert!(poster.ok);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn renders_report_messages_in_english_and_japanese() {
    let m_plural = json!({
        "tag": "conditional",
        "text": "dropped {n} {n|block that does|blocks that do} not belong in this output",
        "slots": {"n": 2},
    });
    assert_eq!(
        render_msg_value_in(&m_plural, "en"),
        "[conditional] dropped 2 blocks that do not belong in this output"
    );
    assert_eq!(
        render_msg_value_in(&m_plural, "ja"),
        "[条件付き] 用途に合わないブロック 2 個を落とした"
    );

    let m_fig = json!({
        "tag": "figure",
        "text": "{label} -> {path}",
        "slots": {"label": "fig-trend", "path": "../assets/figures/trend.pdf"},
    });
    assert_eq!(
        render_msg_value_in(&m_fig, "en"),
        "[figure] fig-trend -> ../assets/figures/trend.pdf"
    );
    assert_eq!(
        render_msg_value_in(&m_fig, "ja"),
        "[図] fig-trend -> ../assets/figures/trend.pdf"
    );

    let m_compound = json!({
        "tag": "values][warning",
        "text": "{name} is not in {dir}/ (left as it is)",
        "slots": {"name": "{{n_obs}}", "dir": "values"},
    });
    assert_eq!(
        render_msg_value_in(&m_compound, "en"),
        "[values][warning] {{n_obs}} is not in values/ (left as it is)"
    );
    assert_eq!(
        render_msg_value_in(&m_compound, "ja"),
        "[値][警告] {{n_obs}} が values/ にない（そのまま残した）"
    );
}

#[test]
fn line_map_sidecars_only_on_typeset_failure_and_removed_on_success() {
    let dir = temp_dir("linemap-e2e");
    fs::write(
        dir.join("octavo.toml"),
        "lang = \"en\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
    )
    .unwrap();
    fs::write(dir.join("literature.bib"), "").unwrap();

    let fonts = std::sync::Arc::new(crate::typeset::fonts());
    let mut pstate = crate::preview::PreviewState::new(fonts);
    let opts = crate::preview::BuildOpts {
        anonymous: false,
        citations: false,
        offline: true,
    };

    // 1. Paper with raw typst (including blank lines), code block, math block, and appendix.md
    let paper_dir = dir.join("docs/paper");
    fs::create_dir_all(&paper_dir).unwrap();
    fs::write(
        paper_dir.join("main.typ"),
        "#include \"body.typ\"\n#include \"appendix.typ\"\n",
    )
    .unwrap();
    let paper_md_ok = "\
---
title: Paper
outputs: [pdf]
---

# Intro {#sec-intro}

First paragraph
on two lines.

```{=typst}
#let ok = 1
```

Last paragraph.
";
    let paper_md_err = "\
---
title: Paper
outputs: [pdf]
---

# Intro {#sec-intro}

First paragraph
on two lines.

```{=typst}
#let ok = 1


#nosuchfunc()
```

```python
code_line_1 = 1
code_line_2 = 2
```

$$
x + y = z
$$ {#eq-xyz}

Last paragraph.
";
    let apx_md_ok = "# Extra {#sec-extra}\n\nAppendix tail.\n";
    let apx_md_err = "\
# Extra {#sec-extra}

```{=typst}
#apx_nosuchfunc()
```

Appendix tail.
";
    let paper_src = paper_dir.join("paper.md");
    let apx_src = paper_dir.join("appendix.md");
    fs::write(&paper_src, paper_md_ok).unwrap();
    fs::write(&apx_src, apx_md_ok).unwrap();

    let cfg_path = dir.join("octavo.toml");
    let lookup = |typ_path: &Path, needle: &str, md: &str, expected_src: &Path| {
        let typ_bytes = fs::read(typ_path).unwrap();
        let typ_text = String::from_utf8(typ_bytes.clone()).unwrap();
        assert!(!typ_text.contains("/*ol:"));
        let side_path = crate::linemap::sidecar_path(typ_path);
        let side: Value = serde_json::from_str(&fs::read_to_string(&side_path).unwrap()).unwrap();
        assert_eq!(
            py_resolve(Path::new(side["source"].as_str().unwrap())).unwrap(),
            py_resolve(expected_src).unwrap()
        );
        assert_eq!(
            side["sha256"].as_str().unwrap(),
            crate::linemap::sha256_hex(&typ_bytes)
        );
        let t = typ_text
            .split('\n')
            .enumerate()
            .find_map(|(i, l)| l.contains(needle).then_some(i + 1))
            .unwrap_or_else(|| panic!("missing {needle:?} in {typ_text}"));
        let entries = side["lines"].as_array().unwrap();
        let start = entries
            .iter()
            .filter(|e| e[0].as_u64().unwrap() as usize <= t)
            .max_by_key(|e| e[0].as_u64().unwrap())
            .unwrap_or_else(|| panic!("no entry <= {t} in {entries:?}"));
        let md_line = start[1].as_u64().unwrap() as usize + (t - start[0].as_u64().unwrap() as usize);
        let got_md = md.split('\n').nth(md_line - 1).unwrap();
        assert!(
            got_md.contains(needle),
            "needle {needle:?} at typ line {t} mapped to md line {md_line} ({got_md:?})"
        );
    };

    // Successful build writes NO sidecar
    let base_cfg = config::load(Some(&cfg_path)).unwrap();
    let paper_doc = base_cfg.document("paper").unwrap();
    let r_apx_ok = crate::preview::build_and_compile_one(
        &mut pstate, &base_cfg, &paper_doc, "typst", true, false, false, opts, "2026-05-01",
    )
    .unwrap();
    assert!(r_apx_ok.ok);
    let apx_typ = r_apx_ok.outputs[0].clone();
    let r_ok = crate::preview::build_and_compile_one(
        &mut pstate, &base_cfg, &paper_doc, "typst", false, true, false, opts, "2026-05-01",
    )
    .unwrap();
    assert!(r_ok.ok);
    let body_typ = r_ok.outputs[0].clone();
    assert!(!crate::linemap::sidecar_path(&body_typ).exists());
    assert!(!crate::linemap::sidecar_path(&apx_typ).exists());

    // Failing body build writes exact sidecar
    fs::write(&paper_src, paper_md_err).unwrap();
    let r_err = crate::preview::build_and_compile_one(
        &mut pstate, &base_cfg, &paper_doc, "typst", false, true, false, opts, "2026-05-01",
    )
    .unwrap();
    assert!(!r_err.ok);
    lookup(&body_typ, "#let ok = 1", paper_md_err, &paper_src);
    lookup(&body_typ, "#nosuchfunc()", paper_md_err, &paper_src);
    lookup(&body_typ, "code_line_2 = 2", paper_md_err, &paper_src);
    lookup(&body_typ, "x + y = z", paper_md_err, &paper_src);
    lookup(&body_typ, "Last paragraph.", paper_md_err, &paper_src);

    // Preview mode failing build keeps /*o:N*/ and writes accurate sidecar
    let r_prev_err = crate::preview::build_and_compile_one(
        &mut pstate, &base_cfg, &paper_doc, "typst", false, true, true, opts, "2026-05-01",
    )
    .unwrap();
    assert!(!r_prev_err.ok);
    let prev_text = fs::read_to_string(&body_typ).unwrap();
    assert!(prev_text.contains("/*o:"));
    assert!(!prev_text.contains("/*ol:"));
    lookup(&body_typ, "#nosuchfunc()", paper_md_err, &paper_src);
    lookup(&body_typ, "Last paragraph.", paper_md_err, &paper_src);

    // Fixing the error removes the stale sidecar
    fs::write(&paper_src, paper_md_ok).unwrap();
    let r_fixed = crate::preview::build_and_compile_one(
        &mut pstate, &base_cfg, &paper_doc, "typst", false, true, false, opts, "2026-05-01",
    )
    .unwrap();
    assert!(r_fixed.ok);
    assert!(!crate::linemap::sidecar_path(&body_typ).exists());

    // Failing appendix build writes appendix sidecar pointing to appendix.md
    fs::write(&apx_src, apx_md_err).unwrap();
    let r_apx_err = crate::preview::build_and_compile_one(
        &mut pstate, &base_cfg, &paper_doc, "typst", true, true, false, opts, "2026-05-01",
    )
    .unwrap();
    assert!(!r_apx_err.ok);
    lookup(&apx_typ, "#apx_nosuchfunc()", apx_md_err, &apx_src);
    lookup(&apx_typ, "Appendix tail.", apx_md_err, &apx_src);

    // Failing build whose source contains literal `/*ol:` writes no sidecar (and removes stale)
    fs::write(&apx_src, "# Extra\n\nHas /*ol:1*/\n\n```{=typst}\n#bad()\n```\n").unwrap();
    let r_unmappable = crate::preview::build_and_compile_one(
        &mut pstate, &base_cfg, &paper_doc, "typst", true, true, false, opts, "2026-05-01",
    )
    .unwrap();
    assert!(!r_unmappable.ok);
    assert!(!crate::linemap::sidecar_path(&apx_typ).exists());

    // 2. Slides and speaker script (typst-slides + typst-notes) on error
    let talk_dir = dir.join("docs/talk");
    fs::create_dir_all(&talk_dir).unwrap();
    let talk_md = "\
---
title: Talk
outputs: [slides, script]
---

# First Slide

Slide bullet text.

```{=typst}
#slide_nosuchfunc()
```

::: notes
Speaker note line.
:::
";
    let talk_src = talk_dir.join("talk.md");
    fs::write(&talk_src, talk_md).unwrap();
    let base_cfg2 = config::load(Some(&cfg_path)).unwrap();
    let talk_doc = base_cfg2.document("talk").unwrap();

    let r_slides_err = crate::preview::build_and_compile_one(
        &mut pstate, &base_cfg2, &talk_doc, "typst-slides", false, true, false, opts, "2026-05-01",
    )
    .unwrap();
    assert!(!r_slides_err.ok);
    lookup(&r_slides_err.outputs[0], "Slide bullet text.", talk_md, &talk_src);
    lookup(&r_slides_err.outputs[0], "#slide_nosuchfunc()", talk_md, &talk_src);

    let talk_notes_err = "\
---
title: Talk
outputs: [slides, script]
---

# First Slide

Slide bullet text.

::: notes
Speaker note line.

```{=typst}
#note_nosuchfunc()
```
:::
";
    fs::write(&talk_src, talk_notes_err).unwrap();
    let r_notes_err = crate::preview::build_and_compile_one(
        &mut pstate, &base_cfg2, &talk_doc, "typst-notes", false, true, false, opts, "2026-05-01",
    )
    .unwrap();
    assert!(!r_notes_err.ok);
    lookup(&r_notes_err.outputs[0], "Speaker note line.", talk_notes_err, &talk_src);
    lookup(&r_notes_err.outputs[0], "#note_nosuchfunc()", talk_notes_err, &talk_src);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fonts_have_no_proportional_bizud_and_end_with_platform_fallbacks() {
    let mut names: Vec<String> = FONTS
        .iter()
        .flat_map(|(latin, cjk)| std::iter::once(*latin).chain(cjk.iter().copied()))
        .map(str::to_string)
        .collect();
    let re = Regex::new(r#""(BIZ [^"]+)""#).unwrap();
    for tmpl in [
        "paper/ja/main.typ",
        "paper/en/main.typ",
        "slides/typst-slides.typ",
        "slides/typst-notes.typ",
    ] {
        let text = templates::read_template(tmpl, None).unwrap();
        for cap in re.captures_iter(&text) {
            names.push(cap[1].to_string());
        }
    }
    assert!(names.iter().any(|n| n.starts_with("BIZ UD")));
    assert!(!names.iter().any(|n| n.starts_with("BIZ UDP")));

    assert!(font_expr("en", "sans").starts_with("(\"Inter\", "));
    assert!(font_expr("ja", "sans").contains("covers: \"latin-in-cjk\""));

    let mac: &[&str] = &["Hiragino Mincho ProN", "Hiragino Kaku Gothic ProN"];
    let win: &[&str] = &["Yu Mincho", "Yu Gothic"];
    for &(_, cjk) in FONTS {
        assert!(cjk.iter().any(|n| mac.contains(n)), "missing macOS fallback in {cjk:?}");
        assert!(cjk.iter().any(|n| win.contains(n)), "missing Windows fallback in {cjk:?}");
        let tail = &cjk[cjk.len() - 2..];
        assert!(
            tail.iter().all(|n| mac.contains(n) || win.contains(n)),
            "platform fallbacks must be at the end: {cjk:?}"
        );
    }
}

#[test]
fn typst_notes_keeps_the_same_classes_as_slides() {
    let dir = temp_dir("notes-keep");
    fs::write(
        dir.join("octavo.toml"),
        "[documents.deck]\nsrc = \"deck.md\"\nprofile = \"slides\"\n\
         targets = [\"typst-slides\", \"typst-notes\"]\n",
    )
    .unwrap();
    fs::write(dir.join("deck.md"), "## Slide\n\nBody.\n").unwrap();
    let cfg = dir.join("octavo.toml");
    let classes = |target: &str| -> BTreeSet<String> {
        let reqs = requests(&cfg, "deck", target, false, false, false, true, "2026-05-01").unwrap();
        reqs[0].1["ctx"]["keep_classes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    };
    let mut slides = classes("typst-slides");
    let mut notes = classes("typst-notes");
    slides.remove("typst-slides");
    notes.remove("typst-notes");
    notes.remove("script");
    assert_eq!(slides, notes);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn slide_bib_defaults_and_legacy_values() {
    let dir = temp_dir("slide-bib");
    fs::create_dir_all(dir.join("docs/notes")).unwrap();
    fs::create_dir_all(dir.join("docs/talk")).unwrap();
    fs::write(
        dir.join("octavo.toml"),
        "lang = \"ja\"\n\n[documents.docs]\nsrc = \"docs/*/\"\n",
    )
    .unwrap();
    fs::write(
        dir.join("docs/notes/notes.md"),
        "---\ntitle: Notes\noutputs: [pdf, slides]\nsessions: true\n---\n\n# One\n\nBody.\n",
    )
    .unwrap();
    fs::write(
        dir.join("docs/talk/talk.md"),
        "---\ntitle: Talk\noutputs: [slides]\n---\n\n## Slide\n\nBody.\n",
    )
    .unwrap();
    let cfg = config::load(Some(&dir.join("octavo.toml"))).unwrap();
    assert_eq!(slide_bib_mode(&cfg, &cfg.document("notes").unwrap()), "slide");
    assert_eq!(slide_bib_mode(&cfg, &cfg.document("talk").unwrap()), "off");
    assert_eq!(config::slide_bib(&json!(true)).as_deref(), Some("slide"));
    assert_eq!(config::slide_bib(&json!(false)).as_deref(), Some("off"));
    assert_eq!(config::slide_bib(&json!("both")).as_deref(), Some("both"));
    assert_eq!(config::slide_bib(&json!("none")).as_deref(), Some("off"));
    let _ = fs::remove_dir_all(&dir);
}
