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
    assert_eq!(parse_args(&v(&["documents"])), Some(Command::DocumentsText { config: None }));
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
    assert_eq!(parse_args(&v(&["check", "values", "--json"])), Some(Command::Values { config: None }));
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
    assert_eq!(parse_args(&v(&["check", "cites", "--json"])), Some(Command::Checkbib { config: None }));
    assert_eq!(
        parse_args(&v(&["check", "lint"])),
        Some(Command::LintText { config: None })
    );
    assert_eq!(parse_args(&v(&["check", "lint", "--json"])), Some(Command::Lint { config: None }));
    assert_eq!(parse_args(&v(&["lint", "--json"])), Some(Command::Lint { config: None }));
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

#[test]
fn split_input_prefix_ignores_drive_letters() {
    assert_eq!(split_input_prefix("C:/data/x.csv"), None);
    assert_eq!(split_input_prefix("prep:data/x.csv"), Some(("prep", "data/x.csv")));
    assert_eq!(split_input_prefix("http://example.invalid/a"), None);
}

#[test]
fn qmd_engine_is_read_from_chunks() {
    let dir = std::env::temp_dir().join(format!("octavo-engine-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let q = dir.join("x.qmd");
    for (text, want) in [
        ("```{r}\n1\n```\n", "r"),
        ("```{python}\n1\n```\n", "python"),
        ("```{r}\n1\n```\n```{python}\n2\n```\n", "r+python"),
        ("---\njupyter: python3\n---\ntext\n", "python"),
        ("text\n", "r"),
    ] {
        fs::write(&q, text).unwrap();
        assert_eq!(qmd_engine(&q), want, "{text}");
    }
    let _ = fs::remove_dir_all(&dir);
}
