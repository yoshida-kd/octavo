//! `octavo checkbib`.

use super::*;

pub(super) fn calculate_ratio(matches: usize, length: usize) -> f64 {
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

pub(super) static DOI_URL_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\Ahttps?://(?:dx\.)?doi\.org/").unwrap());

pub(super) fn handoff_unchecked(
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
pub(crate) fn checkbib_top(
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

    let accepted_map = bib::accepted_of(&cfg.values)?;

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

pub(super) fn run_checkbib(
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
pub(crate) fn run_checkbib_text(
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

pub(super) fn json_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

pub(super) fn json_strs(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

pub(super) fn json_rows(v: &Value, key: &str) -> Vec<Value> {
    v.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
}
