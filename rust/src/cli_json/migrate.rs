//! `octavo migrate --json`: what of a project can be brought up to date.

use super::*;

pub(super) static SYNTAX_FENCE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\s*(```|~~~)").unwrap());
pub(super) static SYNTAX_COMMENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
pub(crate) static SYNTAX_SESSION_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.session(?:\s[^}]*)?)\}\s*\z").unwrap()
});
pub(crate) static SYNTAX_SLIDE_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A:{3,}\s*\{(?P<attr>(?:[^}]*\s)?\.slide(?:\s[^}]*)?)\}\s*\z").unwrap()
});
pub(crate) static SYNTAX_DIV_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(:{3,})\s*(?:\{([^}]*)\}|([A-Za-z][\w.-]*))\s*\z").unwrap()
});
pub(crate) static SYNTAX_DIV_CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A:{3,}\s*\z").unwrap());
pub(super) static SYNTAX_NO_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\.no-title(?:\s|$)").unwrap());
pub(super) static SYNTAX_SESSION_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)#([\w.:-]+)").unwrap());
pub(super) static SYNTAX_SESSION_DROP_CLASS: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?:^|\s)\.session(?=\s|$)").unwrap());
pub(super) static SYNTAX_SESSION_DROP_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)#[\w.:-]+").unwrap());
pub(super) static SYNTAX_SESSION_DROP_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:^|\s)(?:title|subtitle|date|author|institute)=(?:"[^"]*"|\S+)"#).unwrap()
});
pub(super) static SYNTAX_SLIDE_DROP_CLASS: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?:^|\s)\.(?:slide|no-title)(?=\s|$)").unwrap());
pub(super) static SYNTAX_SLIDE_DROP_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:^|\s)title=(?:"[^"]*"|\S+)"#).unwrap());
pub(super) static SYNTAX_HANDOUT_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?<![\w-])(\.?)(handout-only|only-handout|no-handout|not-handout)(?![\w-])")
        .unwrap()
});
pub(crate) static SYNTAX_SPAN_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\]\{)([^}]*)(\})").unwrap());
pub(super) static SECTION_LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^<!-- octavo:section ([\w-]+) -->\s*$").unwrap());
pub(super) static MULTI_NL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());

pub(super) fn attr_value(attr: &str, key: &str) -> Option<String> {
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

pub(crate) fn syntax_session_line(attr: &str) -> Option<String> {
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

pub(crate) fn syntax_newslide(attr: &str) -> Option<String> {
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

pub(crate) fn syntax_empty_until_close(lines: &[&str], i: usize) -> Option<usize> {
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

pub(crate) fn syntax_hidden_lines(text: &str) -> HashSet<usize> {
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

pub(crate) fn fix_handout_classes(s: &str) -> String {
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

pub(super) fn points_at_agents(text: &str) -> bool {
    let first = text
        .split('\n')
        .map(py_strip)
        .find(|ln| !ln.is_empty())
        .unwrap_or("");
    first == "@AGENTS.md"
}

pub(crate) fn check_old_config(root: &Path) -> bool {
    root.join("octavo.config.py").is_file() && !root.join("octavo.toml").exists()
}

pub(crate) fn check_migrate_instructions(root: &Path) -> Result<bool, &'static str> {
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

pub(super) fn relocate_plan_names(cfg: &Config) -> Result<Vec<String>, &'static str> {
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

pub(super) fn section_fingerprint(text: &str, root_name: &str) -> String {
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

pub(super) fn load_claude_section_template(name: &str, root: &Path) -> Result<Option<String>, &'static str> {
    let rel = format!("claude/en/{name}.md");
    Ok(templates::read_template(&rel, Some(root)).ok())
}

pub(crate) struct RulesStatus {
    pub(crate) file_name: String,
    /// The file as it is, and with its sections replaced
    pub(crate) old: String,
    pub(crate) new: String,
    pub(crate) changed: Vec<String>,
    pub(super) edited: Vec<String>,
}

/// Port of `octavo/scaffold.py::rules_update` + `rules_edited`.
/// Returns `Some(RulesStatus)` when an instruction file exists.
pub(crate) fn rules_update_and_edited(root: &Path) -> Result<Option<RulesStatus>, &'static str> {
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
            new: old.clone(),
            old,
            changed: Vec::new(),
            edited: Vec::new(),
        }));
    }

    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut changed: Vec<String> = Vec::new();
    let mut new = String::with_capacity(old.len());

    for (i, (start, marker_line, name)) in marks.iter().enumerate() {
        let end = marks.get(i + 1).map_or(old.len(), |&(s, _, _)| s);
        let part = &old[*start..end];
        if i == 0 {
            new.push_str(&old[..*start]);
        }
        new.push_str(part); // unless it is replaced below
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
            new.truncate(new.len() - part.len());
            new.push_str(&frag);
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
        old,
        new,
        changed,
        edited,
    }))
}

pub(crate) fn helper_fingerprint(data: &[u8]) -> String {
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

pub(crate) fn load_helper_template_bytes(rel: &str, root: &Path) -> Result<Vec<u8>, &'static str> {
    templates::read_template_bytes(rel, Some(root)).ok_or("missing helper template")
}

/// (name, language, template) (`helpers.HELPERS`)
pub(crate) const HELPERS: &[(&str, &str, &str)] = &[
    ("octavo.R", "r", "analysis/common/analysis/octavo.R"),
    (
        "octavo_helper.py",
        "python",
        "analysis/python/analysis/octavo_helper.py",
    ),
];

pub(crate) fn helpers_status(cfg: &Config) -> Result<Vec<(&'static str, PathBuf, &'static str)>, &'static str> {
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

pub(super) fn run_migrate(
    config_arg: Option<&Path>,
    cwd: Option<&Path>,
    lang: &str,
) -> Result<(String, u8), &'static str> {
    let at = match (config_arg, cwd) {
        (Some(p), Some(dir)) => Some(dir.join(p)),
        (p, dir) => p.or(dir).map(Path::to_path_buf),
    };
    let old = crate::configmove::load(at.as_deref()).map_err(|_| "the old settings file is not plain values")?;
    let read;
    let cfg = match &old {
        Some(old) => &old.cfg,
        None => {
            read = load_config(config_arg, cwd)?;
            &read
        }
    };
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
    let moves = relocate_plan_names(cfg)?;
    if !moves.is_empty() {
        add(
            "docs",
            &["--docs"],
            tr("Move the manuscripts into docs/", lang).to_string(),
            moves.join(", "),
        );
    }
    let syntax_files: Vec<String> = crate::migrate::plan_all(cfg, lang)?
        .iter()
        .flat_map(|(_, plans)| plans)
        .filter(|p| !p.changes.is_empty())
        .map(|p| cfg.rel(&p.path))
        .collect();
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
        ..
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
    let helper_states = helpers_status(cfg)?;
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
    if let Some(old) = &old {
        old.note(lang);
    }

    let mut out = py_json_dumps(&Value::Object(top));
    out.push('\n');
    Ok((out, 0))
}
