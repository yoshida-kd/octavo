// Ported from citeproc 0.13.0.1 (Citeproc.Eval),
// Copyright (c) 2020 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use super::style::merge_locales;
use super::types::*;
use super::unicode::{self, Lang, parse_lang};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

const EN_DASH: char = '\u{2013}';

#[derive(Clone)]
struct Context {
    locale: Locale,
    collate_lang: Option<Lang>,
    abbreviations: Option<Abbreviations>,
    style_options: StyleOptions,
    macros: BTreeMap<String, Vec<Element>>,
    locator: Option<String>,
    label: Option<String>,
    position: Vec<Position>,
    in_substitute: bool,
    in_sort_key: bool,
    in_bibliography: bool,
    substitute_names_form: Option<NamesFormat>,
    name_format: NameFormat,
}

#[derive(Clone, Copy, Debug, Default)]
struct VarCount {
    variables_accessed: i32,
    variables_nonempty: i32,
}

#[derive(Clone, Debug)]
struct LastCitedEntry {
    cite_group: i32,
    note_num: Option<i32>,
    pos_in_group: i32,
    alone_in_citation: bool,
    label: Option<String>,
    locator: Option<String>,
}

struct EvalState<A> {
    var_count: VarCount,
    last_cited_map: BTreeMap<ItemId, LastCitedEntry>,
    note_map: BTreeMap<i32, BTreeSet<ItemId>>,
    ref_map: ReferenceMap<A>,
    reference: Reference<A>,
    used_year_suffix: bool,
    used_identifier: bool,
    used_title: bool,
}

struct Evaluator<A> {
    ctx: Context,
    state: EvalState<A>,
    warnings: BTreeSet<String>,
}

/// Pre-order traversal matching Uniplate `universe` on `Output<A>`.
fn universe_output<'a, A>(out: &'a Output<A>, acc: &mut Vec<&'a Output<A>>) {
    acc.push(out);
    match out {
        Output::Formatted(_, xs) | Output::Linked(_, xs) => {
            for x in xs {
                universe_output(x, acc);
            }
        }
        Output::InNote(x) | Output::Tagged(_, x) => universe_output(x, acc),
        Output::Literal(_) | Output::NullOutput => {}
    }
}

fn universe_vec<A>(out: &Output<A>) -> Vec<&Output<A>> {
    let mut acc = Vec::new();
    universe_output(out, &mut acc);
    acc
}

/// Bottom-up transformation matching Uniplate `transform` on `Output<A>`.
fn transform_output<A, F>(out: Output<A>, f: &F) -> Output<A>
where
    F: Fn(Output<A>) -> Output<A>,
{
    let rebuilt = match out {
        Output::Formatted(fmt, xs) => {
            let xs2 = xs.into_iter().map(|x| transform_output(x, f)).collect();
            Output::Formatted(fmt, xs2)
        }
        Output::Linked(u, xs) => {
            let xs2 = xs.into_iter().map(|x| transform_output(x, f)).collect();
            Output::Linked(u, xs2)
        }
        Output::InNote(x) => Output::InNote(Box::new(transform_output(*x, f))),
        Output::Tagged(t, x) => Output::Tagged(t, Box::new(transform_output(*x, f))),
        other => other,
    };
    f(rebuilt)
}

pub type BibOutputs<A> = Vec<(String, Output<A>)>;
pub type StyleEvalResult<A> = (Vec<Output<A>>, BibOutputs<A>, Vec<String>);

pub fn eval_style<A: CiteprocOutput>(
    style: &Style,
    mblang: Option<&Lang>,
    refs_in: &[Reference<A>],
    citations: &[Citation<A>],
) -> StyleEvalResult<A> {
    let mut all_refs = refs_in.to_vec();
    all_refs.extend(extract_item_data(citations));
    let (refs, ref_map) = make_reference_map(&all_refs);

    let ctx = Context {
        locale: merge_locales(mblang, style),
        collate_lang: mblang.cloned(),
        abbreviations: style.abbreviations.clone(),
        style_options: style.options.clone(),
        macros: style.macros.clone(),
        locator: None,
        label: None,
        position: Vec::new(),
        in_substitute: false,
        in_sort_key: false,
        in_bibliography: false,
        substitute_names_form: None,
        name_format: style.options.name_format.clone(),
    };
    let state = EvalState {
        var_count: VarCount::default(),
        last_cited_map: BTreeMap::new(),
        note_map: BTreeMap::new(),
        ref_map,
        reference: Reference {
            id: ItemId(String::new()),
            ref_type: String::new(),
            disambiguation: None,
            variables: BTreeMap::new(),
        },
        used_year_suffix: false,
        used_identifier: false,
        used_title: false,
    };

    let mut ev = Evaluator {
        ctx,
        state,
        warnings: BTreeSet::new(),
    };
    let (cit_os, bib_os) = ev.run(style, &refs, citations);
    let warnings = ev.warnings.into_iter().collect();
    (cit_os, bib_os, warnings)
}

fn extract_item_data<A: Clone>(citations: &[Citation<A>]) -> Vec<Reference<A>> {
    citations
        .iter()
        .flat_map(|c| c.items.iter())
        .filter_map(|i| i.data.clone())
        .collect()
}

impl<A: CiteprocOutput> Evaluator<A> {
    fn warn(&mut self, msg: impl Into<String>) {
        self.warnings.insert(msg.into());
    }

    fn update_var_count(&mut self, total: i32, nonempty: i32) {
        self.state.var_count.variables_accessed += total;
        self.state.var_count.variables_nonempty += nonempty;
    }

    fn collate_sort_keys(&self, xs: &[SortKeyValue], ys: &[SortKeyValue]) -> Ordering {
        comp_sort_key_values(self.ctx.collate_lang.as_ref(), xs, ys)
    }

    fn assign_citation_numbers(&mut self, sorted_ids: &[ItemId]) {
        for (idx, cite_id) in sorted_ids.iter().enumerate() {
            let num = (idx + 1) as i32;
            if let Some(ref_item) = self.state.ref_map.0.get_mut(cite_id) {
                let label_val = citation_label(ref_item);
                ref_item
                    .variables
                    .entry(Variable::new("citation-label"))
                    .or_insert(label_val);
                ref_item
                    .variables
                    .insert(Variable::new("citation-key"), Val::Text(cite_id.0.clone()));
                ref_item
                    .variables
                    .insert(Variable::new("citation-number"), Val::Num(num));
            }
        }
    }

    fn run(
        &mut self,
        style: &Style,
        refs: &[Reference<A>],
        citations: &[Citation<A>],
    ) -> (Vec<Output<A>>, BibOutputs<A>) {
        // First occurrence index of each cited ItemId
        let mut citation_order: BTreeMap<ItemId, usize> = BTreeMap::new();
        let mut order_idx = 1usize;
        for c in citations {
            for item in &c.items {
                citation_order.entry(item.id.clone()).or_insert(order_idx);
                order_idx += 1;
            }
        }
        let cite_ids: BTreeSet<ItemId> = citation_order.keys().cloned().collect();
        let mut sorted_cite_ids: Vec<ItemId> = refs.iter().map(|r| r.id.clone()).collect();
        sorted_cite_ids.sort_by_key(|id| citation_order.get(id).copied().unwrap_or(usize::MAX));

        let layout_opts = &style.citation.options;
        let mb_cg_delim = style
            .options
            .cite_group_delimiter
            .clone()
            .or_else(|| layout_opts.collapse.map(|_| ", ".to_string()));

        self.assign_citation_numbers(&sorted_cite_ids);

        let (bib_citations, bib_sort_key_map) = match &style.bibliography {
            None => (Vec::new(), BTreeMap::new()),
            Some(bib_layout) => {
                let mut bib_sk_map: BTreeMap<ItemId, Vec<SortKeyValue>> = BTreeMap::new();
                for r in refs {
                    let sk = self.eval_sort_keys(bib_layout, &r.id);
                    bib_sk_map.insert(r.id.clone(), sk);
                }
                let sorted_ids = if bib_layout.sort_keys.is_empty() {
                    sorted_cite_ids.clone()
                } else {
                    let mut ids: Vec<ItemId> = refs.iter().map(|r| r.id.clone()).collect();
                    ids.sort_by(|x, y| {
                        let kx = bib_sk_map.get(x).map(Vec::as_slice).unwrap_or(&[]);
                        let ky = bib_sk_map.get(y).map(Vec::as_slice).unwrap_or(&[]);
                        self.collate_sort_keys(kx, ky)
                    });
                    ids
                };
                let mut num_ids = sorted_ids.clone();
                if matches!(
                    bib_layout.sort_keys.first(),
                    Some(SortKey::Variable(SortDirection::Descending, v)) if v.folded() == "citation-number"
                ) || matches!(
                    bib_layout.sort_keys.first(),
                    Some(SortKey::Macro(SortDirection::Descending, _, _))
                ) {
                    num_ids.reverse();
                }
                self.assign_citation_numbers(&num_ids);

                let bib_cites: Vec<Citation<A>> = sorted_ids
                    .into_iter()
                    .map(|ident| Citation {
                        id: Some(ident.0.clone()),
                        reset_position: false,
                        note_number: None,
                        prefix: None,
                        suffix: None,
                        items: vec![CitationItem {
                            id: ident,
                            label: None,
                            locator: None,
                            item_type: CitationItemType::NormalCite,
                            prefix: None,
                            suffix: None,
                            data: None,
                        }],
                    })
                    .collect();
                (bib_cites, bib_sk_map)
            }
        };

        let mut sort_key_map: BTreeMap<ItemId, Vec<SortKeyValue>> = BTreeMap::new();
        for cite_id in &cite_ids {
            let sk = self.eval_sort_keys(&style.citation, cite_id);
            sort_key_map.insert(cite_id.clone(), sk);
        }

        let cit_citations: Vec<Citation<A>> = citations
            .iter()
            .map(|c| {
                let mut c2 = c.clone();
                c2.items = sort_citation_items(&c.items, &sort_key_map, self.ctx.collate_lang.as_ref());
                c2
            })
            .collect();

        let cs = self.disambiguate_citations(style, &bib_sort_key_map, &cit_citations);
        let cs_collapsed: Vec<Output<A>> = match mb_cg_delim {
            None => cs,
            Some(ref delim) => cs
                .into_iter()
                .map(|c| {
                    group_and_collapse_citations(
                        delim,
                        layout_opts.year_suffix_delimiter.as_deref(),
                        layout_opts.after_collapse_delimiter.as_deref(),
                        layout_opts.collapse,
                        c,
                    )
                })
                .collect(),
        };

        let is_note_citation = style.options.is_note_style;
        let cs_final: Vec<Output<A>> = cs_collapsed
            .into_iter()
            .map(|c| handle_suppress_authors(handle_author_only(is_note_citation, c)))
            .collect();

        let bs = match &style.bibliography {
            None => Vec::new(),
            Some(bib_layout) => {
                let old_in_bib = self.ctx.in_bibliography;
                self.ctx.in_bibliography = true;
                let mut rendered_bib: Vec<Output<A>> = bib_citations
                    .iter()
                    .enumerate()
                    .map(|(idx, bc)| self.eval_layout(bib_layout, (idx + 1) as i32, bc))
                    .collect();
                self.ctx.in_bibliography = old_in_bib;
                if let Some(ref subs) = style.options.subsequent_author_substitute {
                    rendered_bib = subsequent_author_substitutes(subs, rendered_bib);
                }
                bib_citations
                    .iter()
                    .map(|c| c.id.clone().unwrap_or_default())
                    .zip(rendered_bib)
                    .collect()
            }
        };

        (cs_final, bs)
    }

    fn render_citations(&mut self, style: &Style, cs: &[Citation<A>]) -> Vec<Output<A>> {
        let saved_last_cited = std::mem::take(&mut self.state.last_cited_map);
        let saved_note_map = std::mem::take(&mut self.state.note_map);
        let out: Vec<Output<A>> = cs
            .iter()
            .enumerate()
            .map(|(idx, c)| self.eval_layout(&style.citation, (idx + 1) as i32, c))
            .collect();
        self.state.last_cited_map = saved_last_cited;
        self.state.note_map = saved_note_map;
        out
    }

    fn disambiguate_citations(
        &mut self,
        style: &Style,
        bib_sort_key_map: &BTreeMap<ItemId, Vec<SortKeyValue>>,
        citations: &[Citation<A>],
    ) -> Vec<Output<A>> {
        let ref_ids: Vec<ItemId> = self.state.ref_map.0.keys().cloned().collect();
        let remove_affix = |item: &CitationItem<A>| CitationItem {
            id: item.id.clone(),
            label: None,
            locator: None,
            item_type: item.item_type,
            prefix: None,
            suffix: None,
            data: item.data.clone(),
        };
        let clean_citation = |c: &Citation<A>| -> Citation<A> {
            let items = if c.items.len() >= 2
                && c.items[0].item_type == CitationItemType::AuthorOnly
                && c.items[1].item_type == CitationItemType::SuppressAuthor
            {
                let mut res = Vec::with_capacity(c.items.len() - 1);
                let mut second = remove_affix(&c.items[1]);
                second.item_type = CitationItemType::NormalCite;
                res.push(second);
                for it in &c.items[2..] {
                    res.push(remove_affix(it));
                }
                res
            } else {
                c.items.iter().map(remove_affix).collect()
            };
            Citation {
                id: c.id.clone(),
                reset_position: c.reset_position,
                note_number: c.note_number,
                prefix: c.prefix.clone(),
                suffix: c.suffix.clone(),
                items,
            }
        };

        let mut citations_prime: Vec<Citation<A>> = citations.iter().map(clean_citation).collect();
        citations_prime.push(Citation {
            id: None,
            reset_position: false,
            note_number: None,
            prefix: None,
            suffix: None,
            items: ref_ids.iter().cloned().map(basic_item).collect(),
        });

        let mut all_cites = self.render_citations(style, &citations_prime);
        let mblang = self.ctx.locale.language.clone();
        let strategy = self.ctx.style_options.disambiguation;

        let mut all_name_groups: Vec<Vec<Name>> = Vec::new();
        for out in &all_cites {
            for node in universe_vec(out) {
                if let Output::Tagged(Tag::Names(_, _, ns), _) = node {
                    all_name_groups.push(ns.clone());
                }
            }
        }
        let all_names = nub_ord(all_name_groups.iter().flat_map(|g| g.iter().cloned()));
        let primary_names = nub_ord(
            all_name_groups
                .iter()
                .filter_map(|g| g.first().cloned()),
        );

        if let Some(rule) = strategy.add_given_names
            && rule != GivenNameDisambiguationRule::ByCite
        {
            let relevant_names = match rule {
                GivenNameDisambiguationRule::PrimaryNameWithInitials
                | GivenNameDisambiguationRule::PrimaryName => &primary_names,
                _ => &all_names,
            };
            let family_names = nub_ord(relevant_names.iter().filter_map(|n| n.family.clone()));
            let mut names_map: BTreeMap<Name, NameHints> = BTreeMap::new();
            for fam in &family_names {
                let grp: Vec<&Name> = relevant_names
                    .iter()
                    .filter(|v| v.family.as_ref() == Some(fam))
                    .collect();
                if grp.len() > 1 {
                    // Haskell uses foldr inserting into map (right-to-left, so earlier wins on duplicate, though names are unique)
                    for &name in &grp {
                        let any_init_match = grp
                            .iter()
                            .any(|&other| other != name && initials_match(mblang.as_ref(), name, other));
                        let hint = if any_init_match {
                            match rule {
                                GivenNameDisambiguationRule::AllNamesWithInitials
                                | GivenNameDisambiguationRule::PrimaryNameWithInitials => None,
                                GivenNameDisambiguationRule::PrimaryName => {
                                    Some(NameHints::AddGivenNameIfPrimary)
                                }
                                _ => Some(NameHints::AddGivenName),
                            }
                        } else {
                            match rule {
                                GivenNameDisambiguationRule::PrimaryNameWithInitials
                                | GivenNameDisambiguationRule::PrimaryName => {
                                    Some(NameHints::AddInitialsIfPrimary)
                                }
                                _ => Some(NameHints::AddInitials),
                            }
                        };
                        if let Some(h) = hint {
                            names_map.insert(name.clone(), h);
                        }
                    }
                }
            }
            for rid in &ref_ids {
                if let Some(r) = self.state.ref_map.0.get_mut(rid) {
                    alter_reference_disambiguation(r, |d| d.name_map = names_map.clone());
                }
            }
            all_cites = self.render_citations(style, &citations_prime);
        }

        let mut ambiguities = get_ambiguities(&all_cites);
        if !ambiguities.is_empty() {
            if strategy.add_names {
                for a in &ambiguities {
                    self.try_add_names(mblang.as_ref(), strategy.add_given_names, a);
                }
                let rendered = self.render_citations(style, &citations_prime);
                ambiguities = get_ambiguities(&rendered);
            }
            if !ambiguities.is_empty()
                && strategy.add_given_names == Some(GivenNameDisambiguationRule::ByCite)
            {
                for a in &ambiguities {
                    self.try_add_given_names(mblang.as_ref(), a);
                }
                let rendered = self.render_citations(style, &citations_prime);
                ambiguities = get_ambiguities(&rendered);
            }
            if !ambiguities.is_empty() && strategy.add_year_suffix {
                self.add_year_suffixes(bib_sort_key_map, &ambiguities);
                let rendered = self.render_citations(style, &citations_prime);
                ambiguities = get_ambiguities(&rendered);
            }
            for a in &ambiguities {
                self.try_disambiguate_condition(a);
            }
        }

        self.render_citations(style, citations)
    }

    fn try_add_names(
        &mut self,
        mblang: Option<&Lang>,
        mbrule: Option<GivenNameDisambiguationRule>,
        bs: &[DisambData],
    ) {
        if mbrule == Some(GivenNameDisambiguationRule::ByCite) {
            self.try_add_given_names(mblang, bs);
        }
        let mut remaining: Vec<DisambData> = bs.to_vec();
        let mut n = 1usize;
        loop {
            let max_names = remaining.iter().map(|d| d.names.len()).max().unwrap_or(0);
            if n > max_names {
                break;
            }
            let ds: Vec<DisambData> = remaining
                .iter()
                .filter(|x| is_disambiguated(mblang, mbrule, n, &remaining, x))
                .cloned()
                .collect();
            if !ds.is_empty() {
                for d in &remaining {
                    if let Some(r) = self.state.ref_map.0.get_mut(&d.item) {
                        alter_reference_disambiguation(r, |dd| dd.et_al_names = Some(n as i32));
                    }
                }
                // Haskell list difference (as \\ ds): removes first occurrence of each element in ds
                for removed in &ds {
                    if let Some(pos) = remaining.iter().position(|x| x == removed) {
                        remaining.remove(pos);
                    }
                }
            }
            n += 1;
        }
    }

    fn try_add_given_names(&mut self, mblang: Option<&Lang>, items: &[DisambData]) {
        let transposed = transpose_names(items);
        let mut active: Vec<DisambData> = items.to_vec();
        for col in transposed {
            if active.is_empty() {
                break;
            }
            let all_col_names: Vec<Name> = col.iter().map(|(_, n)| n.clone()).collect();
            let mut hinted_ids = BTreeSet::new();
            for (item_id, name) in &col {
                if let Some(id) = self.add_name_hint(mblang, &all_col_names, item_id, name) {
                    hinted_ids.insert(id);
                }
            }
            active.retain(|x| !hinted_ids.contains(&x.item));
        }
    }

    fn add_name_hint(
        &mut self,
        mblang: Option<&Lang>,
        names: &[Name],
        item: &ItemId,
        name: &Name,
    ) -> Option<ItemId> {
        let family_matches: Vec<&Name> = names
            .iter()
            .filter(|n| *n != name && n.family == name.family)
            .collect();
        if family_matches.is_empty() {
            return None;
        }
        let hint = if family_matches
            .iter()
            .any(|other| initials_match(mblang, name, other))
        {
            NameHints::AddGivenName
        } else {
            NameHints::AddInitials
        };
        if let Some(r) = self.state.ref_map.0.get_mut(item) {
            alter_reference_disambiguation(r, |d| {
                d.name_map.insert(name.clone(), hint);
            });
        }
        Some(item.clone())
    }

    fn add_year_suffixes(
        &mut self,
        bib_sort_key_map: &BTreeMap<ItemId, Vec<SortKeyValue>>,
        ambiguities: &[Vec<DisambData>],
    ) {
        let all_items: BTreeSet<DisambData> = ambiguities
            .iter()
            .flat_map(|g| g.iter().cloned())
            .collect();
        let mut groups: BTreeSet<Vec<DisambData>> = BTreeSet::new();
        for a in &all_items {
            let mut comp: Vec<DisambData> = ambiguities
                .iter()
                .filter(|x| x.contains(a))
                .flat_map(|x| x.iter().cloned())
                .collect();
            comp.sort_by(|item1, item2| {
                let k1 = bib_sort_key_map
                    .get(&item1.item)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let k2 = bib_sort_key_map
                    .get(&item2.item)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                self.collate_sort_keys(k1, k2)
            });
            groups.insert(comp);
        }
        for xs in groups {
            for (idx, dd) in xs.iter().enumerate() {
                let suff = (idx + 1) as i32;
                if let Some(r) = self.state.ref_map.0.get_mut(&dd.item) {
                    alter_reference_disambiguation(r, |d| d.year_suffix = Some(suff));
                }
            }
        }
    }

    fn try_disambiguate_condition(&mut self, items: &[DisambData]) {
        for dd in items {
            if let Some(r) = self.state.ref_map.0.get_mut(&dd.item) {
                alter_reference_disambiguation(r, |d| d.condition = true);
            }
        }
    }

    fn eval_sort_keys(&mut self, layout: &Layout, cite_id: &ItemId) -> Vec<SortKeyValue> {
        let old_in_sort = self.ctx.in_sort_key;
        let old_nf = self.ctx.name_format.clone();
        self.ctx.in_sort_key = true;
        self.ctx.name_format = layout.options.name_format.clone();
        let res: Vec<SortKeyValue> = layout
            .sort_keys
            .iter()
            .map(|sk| self.eval_sort_key(cite_id, sk))
            .collect();
        self.ctx.in_sort_key = old_in_sort;
        self.ctx.name_format = old_nf;
        res
    }

    fn eval_sort_key(&mut self, cite_id: &ItemId, sk: &SortKey) -> SortKeyValue {
        match sk {
            SortKey::Macro(dir, name_format, macro_name) => {
                let elts = match self.ctx.macros.get(macro_name).cloned() {
                    None => {
                        self.warn(format!("undefined macro {macro_name}"));
                        Vec::new()
                    }
                    Some(els) => els,
                };
                let Some(ref_item) = self.state.ref_map.lookup(cite_id).cloned() else {
                    return SortKeyValue(*dir, None);
                };
                let old_nf = self.ctx.name_format.clone();
                let old_ref = std::mem::replace(&mut self.state.reference, ref_item);
                self.ctx.name_format = name_format.combine(&old_nf);
                let out_elts = self.e_elements(&elts);
                self.ctx.name_format = old_nf;
                self.state.reference = old_ref;

                let rendered = render_output(
                    &CiteprocOptions::default(),
                    &self.ctx.locale,
                    &grouped(out_elts),
                );
                let k = normalize_sort_key(&rendered.to_text());
                SortKeyValue(*dir, Some(k))
            }
            SortKey::Variable(dir, var) => {
                let val = self
                    .state
                    .ref_map
                    .lookup(cite_id)
                    .and_then(|r| r.lookup_variable(var));
                let key = match val {
                    None | Some(Val::Substituted) => None,
                    Some(Val::Text(t)) => Some(normalize_sort_key(&t)),
                    Some(Val::Num(i)) => Some(vec![format!("{i:09}")]),
                    Some(Val::Fancy(x)) => Some(normalize_sort_key(&x.to_text())),
                    Some(Val::Names(ns)) => {
                        let parts: Vec<String> = ns
                            .iter()
                            .map(|n| self.get_name_part_sort_order(n).join(" "))
                            .collect();
                        Some(normalize_sort_key(&parts.join(",")))
                    }
                    Some(Val::Date(d)) => Some(vec![date_to_text(&d).to_lowercase()]),
                };
                SortKeyValue(*dir, key)
            }
        }
    }

    fn eval_layout(
        &mut self,
        layout: &Layout,
        citation_group_number: i32,
        citation: &Citation<A>,
    ) -> Output<A> {
        let old_nf = self.ctx.name_format.clone();
        self.ctx.name_format = layout.options.name_format.combine(&old_nf);

        let start_pos: i32 = match citation.items.first() {
            Some(c) if c.item_type == CitationItemType::AuthorOnly => 0,
            _ => 1,
        };

        let mut items_with_affixes = citation.items.clone();
        if let Some(ref suff) = citation.suffix
            && let Some(last) = items_with_affixes.last_mut()
        {
            let cur = last.suffix.take().unwrap_or_default();
            last.suffix = Some(cur.concat(suff.clone()));
        }
        if let Some(ref pref) = citation.prefix
            && let Some(first) = items_with_affixes.first_mut()
        {
            let cur = first.prefix.take().unwrap_or_default();
            first.prefix = Some(pref.clone().concat(cur));
        }

        if citation.reset_position {
            self.state.last_cited_map.clear();
            self.state.note_map.clear();
        }

        let mut items = Vec::with_capacity(items_with_affixes.len());
        for (idx, item) in items_with_affixes.iter().enumerate() {
            let pos_in_cit = start_pos + idx as i32;
            items.push(self.eval_item_wrapped(layout, citation_group_number, citation, pos_in_cit, item));
        }

        self.ctx.name_format = old_nf;

        let formatting = &layout.formatting;
        if let Some(items2) = move_suffix_inside_display(&items, formatting.suffix.as_deref()) {
            let mut f2 = formatting.clone();
            f2.suffix = None;
            formatted(f2, items2)
        } else {
            formatted(formatting.clone(), items)
        }
    }

    fn eval_item_wrapped(
        &mut self,
        layout: &Layout,
        citation_group_number: i32,
        citation: &Citation<A>,
        pos_in_citation: i32,
        item: &CitationItem<A>,
    ) -> Output<A> {
        let is_bibliography = self.ctx.in_bibliography;
        let is_note = self.ctx.style_options.is_note_style;
        let position = self.get_position(
            citation_group_number,
            citation.note_number,
            item,
            pos_in_citation,
        );

        let mut xs = self.eval_item(layout, position, item);

        if !is_bibliography {
            self.update_ref_map(citation_group_number, citation, item);
            self.update_last_cited_map(citation_group_number, pos_in_citation, citation, item);
        }

        if is_bibliography && self.ctx.style_options.second_field_align.is_some() {
            xs = second_field_align(xs);
        }
        if let Some(ref pref) = item.prefix {
            let pt = pref.to_text();
            if is_note && pt.ends_with(". ") && pt.matches(' ').count() > 1 {
                xs = capitalize_initial_term(xs);
            }
        }
        if item.item_type == CitationItemType::AuthorOnly {
            xs = vec![get_authors(&formatted(Formatting::default(), xs))];
        }

        let mut out = formatted(Formatting::default(), xs);
        if !matches!(out, Output::NullOutput) {
            out = Output::Tagged(Tag::Item(item.item_type, item.id.clone()), Box::new(out));
        }
        if let Some(ref suff) = item.suffix {
            out = grouped(vec![
                out,
                Output::Tagged(Tag::Suffix, Box::new(Output::Literal(suff.clone()))),
            ]);
        }
        if let Some(ref pref) = item.prefix {
            out = grouped(vec![
                Output::Tagged(Tag::Prefix, Box::new(Output::Literal(pref.clone()))),
                out,
            ]);
        }
        out
    }

    fn eval_item(
        &mut self,
        layout: &Layout,
        position: Vec<Position>,
        item: &CitationItem<A>,
    ) -> Vec<Output<A>> {
        let Some(ref_item) = self.state.ref_map.lookup(&item.id).cloned() else {
            self.warn(format!("citation {} not found", item.id.0));
            return vec![Output::Literal(
                A::from_text(&format!("{}?", item.id.0)).add_font_weight(FontWeight::Bold),
            )];
        };

        let old_locator = std::mem::replace(&mut self.ctx.locator, item.locator.clone());
        let old_label = std::mem::replace(&mut self.ctx.label, item.label.clone());
        let old_position = std::mem::replace(&mut self.ctx.position, position);
        let old_ref = std::mem::replace(&mut self.state.reference, ref_item.clone());
        let old_used_ys = std::mem::replace(&mut self.state.used_year_suffix, false);
        let old_used_id = std::mem::replace(&mut self.state.used_identifier, false);
        let old_used_title = std::mem::replace(&mut self.state.used_title, false);

        let xs = self.e_elements(&layout.elements);
        let used_link = self.state.used_identifier;
        let used_title = self.state.used_title;
        let in_biblio = self.ctx.in_bibliography;

        self.ctx.locator = old_locator;
        self.ctx.label = old_label;
        self.ctx.position = old_position;
        self.state.reference = old_ref;
        self.state.used_year_suffix = old_used_ys;
        self.state.used_identifier = old_used_id;
        self.state.used_title = old_used_title;

        let mb_ident = ref_item
            .lookup_variable(&Variable::new("DOI"))
            .and_then(|v| v.to_text())
            .map(Identifier::Doi)
            .or_else(|| {
                ref_item
                    .lookup_variable(&Variable::new("PMCID"))
                    .and_then(|v| v.to_text())
                    .map(Identifier::Pmcid)
            })
            .or_else(|| {
                ref_item
                    .lookup_variable(&Variable::new("PMID"))
                    .and_then(|v| v.to_text())
                    .map(Identifier::Pmid)
            })
            .or_else(|| {
                ref_item
                    .lookup_variable(&Variable::new("URL"))
                    .and_then(|v| v.to_text())
                    .map(Identifier::Url)
            });
        let mb_url = mb_ident.as_ref().map(identifier_to_url);

        let xs2 = if used_link || !in_biblio {
            xs
        } else if let Some(ref url) = mb_url {
            if used_title {
                xs.into_iter()
                    .map(|x| {
                        transform_output(x, &|node| match node {
                            Output::Tagged(Tag::Title, inner) => {
                                Output::Linked(url.clone(), vec![Output::Tagged(Tag::Title, inner)])
                            }
                            other => other,
                        })
                    })
                    .collect()
            } else {
                vec![Output::Linked(url.clone(), xs)]
            }
        } else {
            xs
        };

        let mb_lang = ref_item
            .lookup_variable(&Variable::new("language"))
            .and_then(|v| v.to_text())
            .and_then(|s| parse_lang(&s).ok());
        match mb_lang {
            None => xs2,
            Some(lang) => xs2
                .into_iter()
                .map(|x| {
                    transform_output(x, &|node| match node {
                        Output::Formatted(mut f, children) => {
                            f.lang = Some(lang.clone());
                            Output::Formatted(f, children)
                        }
                        other => other,
                    })
                })
                .collect(),
        }
    }

    fn update_ref_map(
        &mut self,
        citation_group_number: i32,
        citation: &Citation<A>,
        item: &CitationItem<A>,
    ) {
        let is_note = self.ctx.style_options.is_note_style;
        let notenum = Val::Num(citation.note_number.unwrap_or(citation_group_number));
        if let Some(n) = citation.note_number {
            self.state
                .note_map
                .entry(n)
                .or_default()
                .insert(item.id.clone());
        }
        if !self.state.last_cited_map.contains_key(&item.id)
            && is_note
            && let Some(r) = self.state.ref_map.0.get_mut(&item.id)
        {
            r.variables
                .insert(Variable::new("first-reference-note-number"), notenum);
        }
    }

    fn update_last_cited_map(
        &mut self,
        citation_group_number: i32,
        pos_in_citation: i32,
        citation: &Citation<A>,
        item: &CitationItem<A>,
    ) {
        if item.item_type == CitationItemType::AuthorOnly {
            return;
        }
        let alone = match citation.items.as_slice() {
            [_] => true,
            [x, y] => {
                x.id == y.id
                    && x.item_type == CitationItemType::AuthorOnly
                    && y.item_type == CitationItemType::SuppressAuthor
            }
            _ => false,
        };
        self.state.last_cited_map.insert(
            item.id.clone(),
            LastCitedEntry {
                cite_group: citation_group_number,
                note_num: citation.note_number,
                pos_in_group: pos_in_citation,
                alone_in_citation: alone,
                label: item.label.clone(),
                locator: item.locator.clone(),
            },
        );
    }

    fn get_position(
        &self,
        group_num: i32,
        mb_note_num: Option<i32>,
        item: &CitationItem<A>,
        pos_in_group: i32,
    ) -> Vec<Position> {
        if self.ctx.in_bibliography {
            return Vec::new();
        }
        let Some(prev) = self.state.last_cited_map.get(&item.id) else {
            return vec![Position::FirstPosition];
        };
        let is_note = self.ctx.style_options.is_note_style;
        let near_note_distance = self.ctx.style_options.near_note_distance.unwrap_or(5);
        let note_num = mb_note_num.unwrap_or(group_num);
        let prev_note_num = prev.note_num.unwrap_or(prev.cite_group);
        let prev_alone_in_note = self
            .state
            .note_map
            .get(&prev_note_num)
            .is_none_or(|s| s.len() <= 1);
        let prev_alone = prev.alone_in_citation && prev_alone_in_note;

        let mut positions = Vec::new();
        if is_note && note_num - prev_note_num < near_note_distance {
            positions.push(Position::NearNote);
        }
        let note_diff_ok = match (mb_note_num, prev.note_num) {
            (Some(a), Some(b)) => a - b <= 1,
            _ => true,
        };
        if (group_num == prev.cite_group && pos_in_group == prev.pos_in_group + 1)
            || (group_num == prev.cite_group + 1 && note_diff_ok && pos_in_group == 1 && prev_alone)
        {
            match (prev.locator.as_deref(), item.locator.as_deref()) {
                (None, Some(_)) => {
                    positions.push(Position::IbidWithLocator);
                    positions.push(Position::Ibid);
                }
                (None, None) => positions.push(Position::Ibid),
                (Some(_), None) => {}
                (Some(l1), Some(l2)) => {
                    if l1 == l2 && item.label == prev.label {
                        positions.push(Position::Ibid);
                    } else {
                        positions.push(Position::IbidWithLocator);
                        positions.push(Position::Ibid);
                    }
                }
            }
        }
        positions.push(Position::Subsequent);
        positions
    }

    fn e_elements(&mut self, els: &[Element]) -> Vec<Output<A>> {
        let mut out = Vec::new();
        for el in els {
            out.extend(self.e_element(el));
        }
        out
    }

    fn e_element(&mut self, el: &Element) -> Vec<Output<A>> {
        match &el.element_type {
            ElementType::Text(TextType::Macro(name)) => {
                let maybe_els = self.ctx.macros.get(name).cloned();
                match maybe_els {
                    None => {
                        self.warn(format!("undefined macro {name}"));
                        Vec::new()
                    }
                    Some(els) => {
                        let macro_el = Element {
                            element_type: ElementType::Group(true, els),
                            formatting: el.formatting.clone(),
                        };
                        self.e_element(&macro_el)
                    }
                }
            }
            ElementType::Text(text_type) => {
                vec![self.with_formatting(&el.formatting, |ev| ev.e_text(text_type))]
            }
            ElementType::Number(var, nform) => {
                vec![self.with_formatting(&el.formatting, |ev| ev.e_number(var, *nform))]
            }
            ElementType::Group(is_macro, els) => {
                vec![self.e_group(*is_macro, &el.formatting, els)]
            }
            ElementType::Choose(choose_parts) => self.e_choose(choose_parts),
            ElementType::Label(var, termform, pluralize) => {
                vec![self.e_label(var, *termform, *pluralize, &el.formatting)]
            }
            ElementType::Date(var, date_type, mb_show, dps) => {
                vec![self.e_date(var, *date_type, *mb_show, dps, &el.formatting)]
            }
            ElementType::Names(vars, names_format, subst) => {
                vec![self.e_names(vars, names_format, subst, &el.formatting)]
            }
        }
    }

    fn with_formatting(
        &mut self,
        formatting: &Formatting,
        f: impl FnOnce(&mut Self) -> Output<A>,
    ) -> Output<A> {
        if *formatting == Formatting::default() {
            return f(self);
        }
        let lang = self.ctx.locale.language.as_ref();
        let reflang = match self
            .state
            .reference
            .variables
            .get(&Variable::new("language"))
        {
            Some(Val::Text(t)) => parse_lang(t).ok(),
            Some(Val::Fancy(x)) => parse_lang(&x.to_text()).ok(),
            _ => None,
        };
        let is_english = match reflang.as_ref() {
            Some(l) => l.language == "en",
            None => lang.is_some_and(|l| l.language == "en"),
        };
        let mut f2 = formatting.clone();
        if f2.text_case == Some(TextCase::TitleCase) && !is_english {
            f2.text_case = None;
        }
        let res = f(self);
        formatted(f2, vec![res])
    }

    fn lookup_term(&self, term: &Term) -> Vec<(Term, String)> {
        let mut term2 = term.clone();
        if term2.name == "sub verbo" {
            term2.name = "sub-verbo".to_string();
        }
        let Some(ts) = self.ctx.locale.terms.get(&term2.name) else {
            return Vec::new();
        };
        ts.iter()
            .filter(|(t2, _)| term2.matches_term(t2))
            .cloned()
            .collect()
    }

    fn lookup_term_output(&self, term: &Term) -> Output<A> {
        let matches = self.lookup_term(term);
        if let Some((_, t)) = matches.first() {
            if t.is_empty() {
                Output::NullOutput
            } else {
                Output::Literal(parse_csl_json(&self.ctx.locale, t))
            }
        } else {
            let fallback_form = match term.form {
                TermForm::VerbShort => Some(TermForm::Verb),
                TermForm::Symbol => Some(TermForm::Short),
                TermForm::Verb | TermForm::Short => Some(TermForm::Long),
                TermForm::Long => None,
            };
            if let Some(ff) = fallback_form {
                let mut t2 = term.clone();
                t2.form = ff;
                self.lookup_term_output(&t2)
            } else {
                Output::NullOutput
            }
        }
    }

    fn page_range(&self, x: &str) -> Output<A> {
        let delim_term = Term {
            name: "page-range-delimiter".to_string(),
            ..Term::empty()
        };
        let page_delim = self
            .lookup_term(&delim_term)
            .into_iter()
            .next()
            .map(|(_, d)| d)
            .unwrap_or_default();
        let mb_fmt = self.ctx.style_options.page_range_format;
        let ranges = group_page_ranges(x);
        let outs: Vec<Output<A>> = ranges
            .into_iter()
            .map(|r| literal(&format_page_range(mb_fmt, &page_delim, r.trim())))
            .collect();
        formatted(
            Formatting {
                delimiter: Some(" ".to_string()),
                ..Formatting::default()
            },
            outs,
        )
    }

    fn e_text(&mut self, text_type: &TextType) -> Output<A> {
        match text_type {
            TextType::Variable(var_form, v) => match v.folded() {
                "id" => {
                    self.update_var_count(1, 1);
                    Output::Literal(A::from_text(&self.state.reference.id.0))
                }
                "type" => {
                    self.update_var_count(1, 1);
                    Output::Literal(A::from_text(&self.state.reference.ref_type))
                }
                "locator" => {
                    let mbv = self.ctx.locator.clone().map(|t| {
                        if t.contains('&') {
                            let sym = self.lookup_term(&Term {
                                name: "and".to_string(),
                                form: TermForm::Symbol,
                                ..Term::empty()
                            });
                            if let Some((_, x)) = sym.first() {
                                t.replace('&', x)
                            } else {
                                t
                            }
                        } else {
                            t
                        }
                    });
                    let mbl = self.ctx.label.as_deref();
                    match mbv {
                        Some(x) if mbl.is_none() || mbl == Some("page") => {
                            self.update_var_count(1, 1);
                            Output::Tagged(Tag::Locator, Box::new(self.page_range(&x)))
                        }
                        Some(x) => {
                            self.update_var_count(1, 1);
                            let formatted_r = format_page_range(None, &EN_DASH.to_string(), &x);
                            Output::Tagged(
                                Tag::Locator,
                                Box::new(Output::Literal(parse_csl_json(
                                    &self.ctx.locale,
                                    &formatted_r,
                                ))),
                            )
                        }
                        None => {
                            self.update_var_count(1, 0);
                            Output::NullOutput
                        }
                    }
                }
                "year-suffix" => {
                    let ys = self
                        .state
                        .reference
                        .disambiguation
                        .as_ref()
                        .and_then(|d| d.year_suffix);
                    match ys {
                        Some(x) => Output::Tagged(
                            Tag::YearSuffix(x),
                            Box::new(Output::Literal(A::from_text(&show_year_suffix(x)))),
                        ),
                        None => Output::NullOutput,
                    }
                }
                "citation-number" => match self.ask_variable(v) {
                    Some(Val::Num(x)) => Output::Tagged(
                        Tag::CitationNumber(x),
                        Box::new(Output::Literal(A::from_text(&x.to_string()))),
                    ),
                    _ => {
                        let rid = self.state.reference.id.0.clone();
                        self.warn(format!("citation-number not defined for {rid}"));
                        Output::NullOutput
                    }
                },
                "citation-label" => {
                    let mbv = self.ask_variable(v);
                    let mbsuff = self.get_year_suffix();
                    match mbv {
                        Some(Val::Text(t)) => {
                            let mut parts = vec![Output::Literal(A::from_text(&t))];
                            if let Some(s) = mbsuff {
                                parts.push(s);
                            }
                            Output::Tagged(Tag::CitationLabel, Box::new(grouped(parts)))
                        }
                        Some(Val::Fancy(x)) => {
                            let mut parts = vec![Output::Literal(x)];
                            if let Some(s) = mbsuff {
                                parts.push(s);
                            }
                            Output::Tagged(Tag::CitationLabel, Box::new(grouped(parts)))
                        }
                        _ => {
                            let rid = self.state.reference.id.0.clone();
                            self.warn(format!("citation-label of unknown type for {rid}"));
                            Output::NullOutput
                        }
                    }
                }
                "doi" => self.handle_ident(v, Identifier::Doi),
                "pmcid" => self.handle_ident(v, Identifier::Pmcid),
                "pmid" => self.handle_ident(v, Identifier::Pmid),
                "url" => self.handle_ident(v, Identifier::Url),
                _ => {
                    let mbv = if *var_form == VariableForm::Short {
                        let short_v = Variable::new(format!("{}-short", v.original()));
                        let a = self.ask_variable(&short_v);
                        let b = self.ask_variable(v);
                        let mbval = a.or(b);
                        mbval.map(|val| {
                            self.ctx
                                .abbreviations
                                .as_ref()
                                .and_then(|ab| ab.lookup(v, &val))
                                .unwrap_or(val)
                        })
                    } else {
                        self.ask_variable(v)
                    };
                    let res = match &mbv {
                        Some(Val::Text(x)) if v.folded() == "page" => self.page_range(x),
                        Some(Val::Text(x)) => Output::Literal(A::from_text(x)),
                        Some(Val::Fancy(x)) if v.folded() == "page" => {
                            self.page_range(&x.to_text())
                        }
                        Some(Val::Fancy(x)) => Output::Literal(x.clone()),
                        Some(Val::Num(x)) => Output::Literal(A::from_text(&x.to_string())),
                        _ => Output::NullOutput,
                    };
                    if mbv.is_some() {
                        let mut del = vec![v.clone()];
                        if *var_form == VariableForm::Short {
                            del.push(Variable::new(format!("{}-short", v.original())));
                        }
                        self.delete_substituted_variables(&del);
                    }
                    if v.folded() == "title" && res != Output::NullOutput {
                        self.state.used_title = true;
                        Output::Tagged(Tag::Title, Box::new(res))
                    } else {
                        res
                    }
                }
            },
            TextType::Macro(name) => {
                self.warn(format!("unexpanded macro {name}"));
                Output::NullOutput
            }
            TextType::Value(t) => Output::Literal(parse_csl_json(&self.ctx.locale, t)),
            TextType::Term(term) => {
                let t_out = self.lookup_term_output(term);
                let t2 = if term.name == "no date" {
                    match self.get_year_suffix() {
                        None => t_out,
                        Some(suff) if term.form == TermForm::Long => {
                            grouped(vec![t_out, Output::Literal(A::from_text(" ")), suff])
                        }
                        Some(suff) => grouped(vec![t_out, suff]),
                    }
                } else {
                    t_out
                };
                Output::Tagged(Tag::Term(term.clone()), Box::new(t2))
            }
        }
    }

    fn handle_ident(&mut self, v: &Variable, constr: fn(String) -> Identifier) -> Output<A> {
        let mbv = self.ask_variable(v);
        self.delete_substituted_variables(std::slice::from_ref(v));
        let Some(t) = mbv.and_then(|val| val.to_text()) else {
            return Output::NullOutput;
        };
        self.state.used_identifier = true;
        let url = identifier_to_url(&constr(t.clone()));
        Output::Linked(url, vec![Output::Literal(A::from_text(&t))])
    }

    fn delete_substituted_variables(&mut self, vars: &[Variable]) {
        if self.ctx.in_substitute {
            for v in vars {
                self.state
                    .reference
                    .variables
                    .insert(v.clone(), Val::Substituted);
            }
        }
    }

    fn e_label(
        &self,
        var: &Variable,
        termform: TermForm,
        pluralize: Pluralize,
        formatting: &Formatting,
    ) -> Output<A> {
        let get_term = |termname: &str, x: &Val<A>| -> Output<A> {
            let determine_plural = |t: &str| -> TermNumber {
                if var.folded() == "number-of-volumes" && t != "1" && t != "0" {
                    TermNumber::Plural
                } else if t.contains("\\-") {
                    TermNumber::Singular
                } else if split_nums::<A>(t).len() > 1 {
                    TermNumber::Plural
                } else {
                    TermNumber::Singular
                }
            };
            let number = match pluralize {
                Pluralize::Always => TermNumber::Plural,
                Pluralize::Never => TermNumber::Singular,
                Pluralize::Contextual => match x {
                    Val::Text(t) => determine_plural(t),
                    Val::Num(n) => determine_plural(&n.to_string()),
                    Val::Fancy(w) => determine_plural(&w.to_text()),
                    Val::Names(ns) => {
                        if ns.len() > 1 {
                            TermNumber::Plural
                        } else {
                            TermNumber::Singular
                        }
                    }
                    _ => TermNumber::Singular,
                },
            };
            let term = Term {
                name: termname.to_string(),
                form: termform,
                number: Some(number),
                ..Term::empty()
            };
            self.lookup_term_output(&term)
        };

        let var2 = if var.folded() == "editortranslator" {
            Variable::new("editor")
        } else {
            var.clone()
        };

        let term_out = match (
            var.folded(),
            self.ctx.locator.as_deref(),
            self.ctx.label.as_deref(),
        ) {
            ("locator", Some(loc), Some(lab)) => get_term(lab, &Val::Text(loc.to_string())),
            ("locator", Some(loc), None) => {
                let after_letters = loc.trim_start_matches(char::is_alphabetic);
                if begins_with_space(loc) || after_letters.starts_with(". ") {
                    Output::NullOutput
                } else {
                    get_term("page", &Val::Text(loc.to_string()))
                }
            }
            _ => match self.state.reference.lookup_variable(&var2) {
                None => Output::NullOutput,
                Some(x) => get_term(var.original(), &x),
            },
        };

        if let Some(ref suff) = formatting.suffix
            && suff.starts_with('.')
            && let Output::Literal(ref x) = term_out
            && x.to_text().ends_with('.')
            && !formatting.strip_periods
        {
            let mut f2 = formatting.clone();
            f2.suffix = if suff.len() <= 1 {
                None
            } else {
                Some(suff[1..].to_string())
            };
            return formatted(f2, vec![term_out]);
        }
        formatted(formatting.clone(), vec![term_out])
    }

    fn e_date(
        &mut self,
        var: &Variable,
        date_type: DateType,
        mb_show_date_parts: Option<ShowDateParts>,
        dps: &[DP],
        formatting: &Formatting,
    ) -> Output<A> {
        if var.is_empty() {
            self.warn("skipping date element with no variable attribute set");
            return Output::NullOutput;
        }
        let datevar = self.ask_variable(var);
        let locale_date_elt = self.ctx.locale.date.get(&date_type).cloned();

        let use_date_part = |dp: &DP| -> bool {
            match mb_show_date_parts {
                Some(ShowDateParts::Year) => dp.name == DPName::Year,
                Some(ShowDateParts::YearMonth) => {
                    dp.name == DPName::Year || dp.name == DPName::Month
                }
                _ => true,
            }
        };

        let (dps2, formatting2) = match locale_date_elt {
            Some(Element {
                element_type: ElementType::Date(_, _, _, edps),
                formatting: f,
            }) => {
                let overridden: Vec<DP> = edps
                    .into_iter()
                    .map(|old_dp| {
                        if let Some(x) = dps.iter().find(|d| d.name == old_dp.name) {
                            let mut x2 = x.clone();
                            x2.formatting = old_dp.formatting.combine(&x.formatting);
                            x2
                        } else {
                            old_dp
                        }
                    })
                    .filter(use_date_part)
                    .collect();
                (overridden, formatting.combine(&f))
            }
            _ => (
                dps.iter().filter(|d| use_date_part(d)).cloned().collect(),
                formatting.clone(),
            ),
        };

        match datevar {
            None => Output::NullOutput,
            Some(Val::Date(date)) => {
                if let Some(ref lit) = date.literal {
                    return formatted(formatting2, vec![Output::Literal(A::from_text(lit))]);
                }
                let dateparts = match date.season {
                    Some(i) => match date.parts.as_slice() {
                        [DateParts(ys)] if ys.len() == 1 => vec![DateParts(vec![ys[0], 12 + i])],
                        _ => date.parts.clone(),
                    },
                    None => date.parts.clone(),
                };
                let (d1, d2) = match dateparts.as_slice() {
                    [] => (DateParts(Vec::new()), None),
                    [d] => (d.clone(), None),
                    [d, e, ..] => (d.clone(), Some(e.clone())),
                };
                let mut xs = self.format_date_parts(&dps2, &d1, d2.as_ref());
                if xs.iter().all(|x| *x == Output::NullOutput) {
                    self.update_var_count(0, -1);
                }
                if let Some(ys) = self.get_year_suffix() {
                    xs.push(ys);
                }
                Output::Tagged(Tag::Date(date), Box::new(formatted(formatting2, xs)))
            }
            Some(_) => {
                self.warn(format!(
                    "date element for variable with non-date value {}",
                    var.original()
                ));
                Output::NullOutput
            }
        }
    }

    fn get_year_suffix(&mut self) -> Option<Output<A>> {
        let disamb_ys = self
            .state
            .reference
            .disambiguation
            .as_ref()
            .and_then(|d| d.year_suffix);
        if let Some(c) = disamb_ys
            && !self.ctx.style_options.uses_year_suffix_variable
            && !self.state.used_year_suffix
        {
            self.state.used_year_suffix = true;
            return Some(Output::Tagged(
                Tag::YearSuffix(c),
                Box::new(Output::Literal(A::from_text(&show_year_suffix(c)))),
            ));
        }
        None
    }

    fn format_date_parts(
        &mut self,
        dp_specs: &[DP],
        date: &DateParts,
        mb_next: Option<&DateParts>,
    ) -> Vec<Output<A>> {
        let in_sort_key = self.ctx.in_sort_key;
        let (yr, mo, da) = bind_date_parts(date);
        match mb_next.map(bind_date_parts) {
            None => {
                if in_sort_key {
                    vec![format_sort_date(dp_specs, (yr, mo, da))]
                } else {
                    dp_specs
                        .iter()
                        .map(|dp| self.e_dp((yr, mo, da), dp))
                        .collect()
                }
            }
            Some((next_yr, next_mo, next_da)) => {
                if in_sort_key {
                    return vec![
                        format_sort_date(dp_specs, (yr, mo, da)),
                        Output::Literal(A::from_text("-")),
                        format_sort_date(dp_specs, (next_yr, next_mo, next_da)),
                    ];
                }
                let is_open_range = next_yr == Some(0) && next_mo.is_none() && next_da.is_none();
                let dp_to_ns = |name: DPName| match name {
                    DPName::Year => (yr, next_yr),
                    DPName::Month => (mo, next_mo),
                    DPName::Day => (da, next_da),
                };
                let mut sorted_names: Vec<DPName> = dp_specs.iter().map(|d| d.name).collect();
                sorted_names.sort();
                let are_same: Vec<DPName> = sorted_names
                    .into_iter()
                    .take_while(|&n| {
                        let (a, b) = dp_to_ns(n);
                        a == b
                    })
                    .collect();

                let split1 = dp_specs
                    .iter()
                    .position(|dp| !are_same.contains(&dp.name))
                    .unwrap_or(dp_specs.len());
                let sames1 = &dp_specs[..split1];
                let rest = &dp_specs[split1..];
                let split2 = rest
                    .iter()
                    .position(|dp| are_same.contains(&dp.name))
                    .unwrap_or(rest.len());
                let diffs = &rest[..split2];
                let sames2 = &rest[split2..];

                let sames1_out: Vec<Output<A>> = sames1
                    .iter()
                    .map(|dp| self.e_dp((yr, mo, da), dp))
                    .filter(|o| *o != Output::NullOutput)
                    .collect();
                let diffs_left: Vec<Output<A>> = diffs
                    .iter()
                    .map(|dp| self.e_dp((yr, mo, da), dp))
                    .filter(|o| *o != Output::NullOutput)
                    .collect();
                let diffs_right: Vec<Output<A>> = diffs
                    .iter()
                    .map(|dp| self.e_dp((next_yr, next_mo, next_da), dp))
                    .filter(|o| *o != Output::NullOutput)
                    .collect();
                let sames2_out: Vec<Output<A>> = sames2
                    .iter()
                    .map(|dp| self.e_dp((yr, mo, da), dp))
                    .filter(|o| *o != Output::NullOutput)
                    .collect();

                let mut diffs_sorted = diffs.to_vec();
                diffs_sorted.sort_by_key(|d| d.name);
                let range_delim = diffs_sorted.first().map(|dp| dp.range_delimiter.clone());

                if is_open_range {
                    let mut combined = sames1_out;
                    combined.extend(diffs_left);
                    vec![Output::Formatted(
                        Formatting {
                            suffix: range_delim,
                            ..Formatting::default()
                        },
                        remove_last_suffix(combined),
                    )]
                } else {
                    let dl = remove_last_suffix(diffs_left);
                    let dr = remove_first_prefix(diffs_right);
                    let ranged = if let Some(xlast) = dl.last().cloned() {
                        let mut out = dl[..dl.len() - 1].to_vec();
                        let yhead = dr
                            .first()
                            .cloned()
                            .unwrap_or_else(|| Output::Literal(A::default()));
                        out.push(Output::Formatted(
                            Formatting {
                                delimiter: range_delim,
                                ..Formatting::default()
                            },
                            vec![xlast, yhead],
                        ));
                        if dr.len() > 1 {
                            out.extend_from_slice(&dr[1..]);
                        }
                        out
                    } else {
                        let mut out = dl;
                        out.extend(dr);
                        out
                    };
                    let mut combined = sames1_out;
                    combined.extend(ranged);
                    combined.extend(sames2_out);
                    remove_last_suffix(combined)
                }
            }
        }
    }

    fn e_dp(&mut self, (yr, mo, da): (Option<i32>, Option<i32>, Option<i32>), dp: &DP) -> Output<A> {
        let mbn = match dp.name {
            DPName::Day => da,
            DPName::Month => mo,
            DPName::Year => yr,
        };
        let Some(n) = mbn else {
            return Output::NullOutput;
        };
        if n == 0 && dp.name == DPName::Year {
            return Output::Literal(A::default());
        }
        let suffix: Vec<Output<A>> = match dp.name {
            DPName::Year if n < 0 => vec![self.lookup_term_output(&Term {
                name: "bc".to_string(),
                ..Term::empty()
            })],
            DPName::Year if n > 0 && n < 1000 => vec![self.lookup_term_output(&Term {
                name: "ad".to_string(),
                ..Term::empty()
            })],
            _ => Vec::new(),
        };
        let n_abs = if dp.name == DPName::Year { n.abs() } else { n };
        let main = match dp.form {
            DPForm::Numeric => Output::Literal(A::from_text(&n_abs.to_string())),
            DPForm::NumericLeadingZeros => Output::Literal(A::from_text(&format!("{n_abs:02}"))),
            DPForm::Ordinal => {
                if self.ctx.locale.limit_day_ordinals_to_day_1 == Some(true) && n_abs != 1 {
                    Output::Literal(A::from_text(&n_abs.to_string()))
                } else {
                    self.eval_number(NumberForm::Ordinal, None, &Val::Num(n_abs))
                }
            }
            form => {
                let term_for_month = |s: String| Term {
                    name: s,
                    form: if form == DPForm::Short {
                        TermForm::Short
                    } else {
                        TermForm::Long
                    },
                    ..Term::empty()
                };
                match dp.name {
                    DPName::Month if n <= 0 => Output::NullOutput,
                    DPName::Month if n <= 12 => {
                        self.lookup_term_output(&term_for_month(format!("month-{n:02}")))
                    }
                    DPName::Month if n <= 16 => {
                        self.lookup_term_output(&term_for_month(format!("season-{:02}", n - 12)))
                    }
                    DPName::Month if n <= 20 => {
                        self.lookup_term_output(&term_for_month(format!("season-{:02}", n - 16)))
                    }
                    DPName::Month => {
                        self.lookup_term_output(&term_for_month(format!("season-{:02}", n - 20)))
                    }
                    _ => Output::Literal(A::from_text(&n_abs.to_string())),
                }
            }
        };
        let mut children = Vec::with_capacity(1 + suffix.len());
        children.push(main);
        children.extend(suffix);
        formatted(dp.formatting.clone(), children)
    }

    fn e_names(
        &mut self,
        vars: &[Variable],
        names_format_in: &NamesFormat,
        subst: &[Element],
        formatting_in: &Formatting,
    ) -> Output<A> {
        let mut formatting = formatting_in.clone();
        if formatting.delimiter.is_none() {
            formatting.delimiter = self.ctx.name_format.delimiter.clone();
        }
        let in_sort_key = self.ctx.in_sort_key;
        let names_format = match &self.ctx.substitute_names_form {
            None => names_format_in.clone(),
            Some(subs) => NamesFormat {
                label: if in_sort_key {
                    None
                } else {
                    names_format_in.label.clone().or_else(|| subs.label.clone())
                },
                et_al: names_format_in.et_al.clone().or_else(|| subs.et_al.clone()),
                name: names_format_in.name.clone().or_else(|| subs.name.clone()),
                label_before_name: if names_format_in.name.is_some()
                    && names_format_in.label.is_some()
                {
                    names_format_in.label_before_name
                } else {
                    subs.label_before_name
                },
            },
        };

        let has_editor = vars.iter().any(|v| v.folded() == "editor");
        let has_translator = vars.iter().any(|v| v.folded() == "translator");
        let vars2: Vec<Variable> = if has_editor && has_translator {
            let ed = self.ask_variable(&Variable::new("editor"));
            let tr = self.ask_variable(&Variable::new("translator"));
            let termform = names_format
                .label
                .as_ref()
                .map(|(tf, _, _)| *tf)
                .unwrap_or(TermForm::Long);
            let mbterm = self.lookup_term_output(&Term {
                name: "editortranslator".to_string(),
                form: termform,
                ..Term::empty()
            });
            if ed == tr && mbterm != Output::NullOutput {
                let mut v = vec![Variable::new("editortranslator")];
                for x in vars {
                    if x.folded() != "editor" && x.folded() != "translator" {
                        v.push(x.clone());
                    }
                }
                v
            } else {
                vars.to_vec()
            }
        } else {
            vars.to_vec()
        };

        let (name_format, name_formatting_base) = match &names_format.name {
            None => (self.ctx.name_format.clone(), Formatting::default()),
            Some((nf, f)) => (nf.combine(&self.ctx.name_format), f.clone()),
        };
        let mut stripped_formatting = formatting.clone();
        stripped_formatting.prefix = None;
        stripped_formatting.suffix = None;
        stripped_formatting.delimiter = None;
        let name_formatting = name_formatting_base.combine(&stripped_formatting);

        let raw_contribs: Vec<(Variable, Option<Val<A>>)> = vars2
            .into_iter()
            .map(|var| {
                let lookup_var = if var.folded() == "editortranslator" {
                    Variable::new("editor")
                } else {
                    var.clone()
                };
                let val = self.ask_variable(&lookup_var);
                (var, val)
            })
            .collect();

        if raw_contribs.iter().all(|(_, v)| v.is_none()) {
            if !subst.is_empty() && !self.ctx.in_substitute {
                let old_in_sub = std::mem::replace(&mut self.ctx.in_substitute, true);
                let old_sub_nf = self
                    .ctx
                    .substitute_names_form
                    .replace(names_format.clone());
                let res = self.e_substitute(subst);
                self.ctx.in_substitute = old_in_sub;
                self.ctx.substitute_names_form = old_sub_nf;
                return match res.first() {
                    Some(Output::Tagged(Tag::Names(..), _)) => formatted(formatting, res),
                    _ => formatted(
                        formatting,
                        vec![Output::Tagged(
                            Tag::Names(Variable::new(""), Box::new(names_format), Vec::new()),
                            Box::new(grouped(res)),
                        )],
                    ),
                };
            }
            return Output::NullOutput;
        }

        let xs: Vec<Output<A>> = raw_contribs
            .iter()
            .map(|(v, val)| self.format_names(&names_format, &name_format, &name_formatting, v, val.as_ref()))
            .collect();
        let non_empty_vars: Vec<Variable> = raw_contribs
            .iter()
            .filter_map(|(v, val)| val.as_ref().map(|_| v.clone()))
            .collect();
        self.delete_substituted_variables(&non_empty_vars);

        if name_format.form == Some(NameForm::Count) {
            let count = xs
                .iter()
                .flat_map(universe_vec)
                .filter(|n| matches!(n, Output::Tagged(Tag::Name(_), _)))
                .count();
            Output::Literal(A::from_text(&count.to_string()))
        } else {
            formatted(
                Formatting {
                    prefix: formatting.prefix,
                    suffix: formatting.suffix,
                    delimiter: formatting.delimiter,
                    ..Formatting::default()
                },
                xs,
            )
        }
    }

    fn e_substitute(&mut self, els: &[Element]) -> Vec<Output<A>> {
        for e in els {
            let res = self.e_element(e);
            if let Some(first) = res.into_iter().find(|x| *x != Output::NullOutput) {
                return vec![first];
            }
        }
        Vec::new()
    }

    fn format_names(
        &mut self,
        names_format: &NamesFormat,
        name_format: &NameFormat,
        formatting: &Formatting,
        var: &Variable,
        val: Option<&Val<A>>,
    ) -> Output<A> {
        let Some(val) = val else {
            return Output::NullOutput;
        };
        let Val::Names(names) = val else {
            if *val != Val::Substituted {
                self.warn(format!(
                    "ignoring non-name value for variable {}",
                    var.original()
                ));
            }
            return Output::NullOutput;
        };

        let is_subsequent = self.ctx.position.contains(&Position::Subsequent);
        let is_in_bib = self.ctx.in_bibliography;
        let (et_al_min, et_al_use_first) = if !is_in_bib && is_subsequent {
            (
                name_format.et_al_subsequent_min.or(name_format.et_al_min),
                name_format
                    .et_al_subsequent_use_first
                    .or(name_format.et_al_use_first),
            )
        } else {
            (name_format.et_al_min, name_format.et_al_use_first)
        };
        let in_sort_key = self.ctx.in_sort_key;
        let disamb_et_al = self
            .state
            .reference
            .disambiguation
            .as_ref()
            .and_then(|d| d.et_al_names);

        let names_out: Vec<Output<A>> = names
            .iter()
            .enumerate()
            .map(|(idx, n)| self.format_name(name_format, formatting, (idx + 1) as i32, n))
            .collect();

        let delim_raw = formatting
            .delimiter
            .as_deref()
            .or(name_format.delimiter.as_deref())
            .unwrap_or(", ");
        let suff_begins_space = formatting.suffix.as_deref().map(begins_with_space);
        let pref_ends_space = formatting.prefix.as_deref().map(ends_with_space);
        let delim = match (suff_begins_space, pref_ends_space) {
            (Some(true), Some(true)) => delim_raw.trim(),
            (Some(true), _) => delim_raw.trim_start(),
            (_, Some(true)) => delim_raw.trim_end(),
            _ => delim_raw,
        };

        let numnames = names_out.len() as i32;
        let label: Vec<Output<A>> = match &names_format.label {
            Some((tf, pl, lf)) if !in_sort_key => vec![self.e_label(var, *tf, *pl, lf)],
            _ => Vec::new(),
        };

        let mb_and_term: Option<String> = match name_format.and_style {
            Some(TermForm::Symbol) => {
                let ts = self.lookup_term(&Term {
                    name: "and".to_string(),
                    form: TermForm::Symbol,
                    ..Term::empty()
                });
                Some(
                    ts.into_iter()
                        .next()
                        .map(|(_, x)| x)
                        .unwrap_or_else(|| "&".to_string()),
                )
            }
            Some(_) => self
                .lookup_term(&Term {
                    name: "and".to_string(),
                    form: TermForm::Long,
                    ..Term::empty()
                })
                .into_iter()
                .next()
                .map(|(_, x)| x),
            None => None,
        };

        let final_name_is_others = names
            .last()
            .and_then(|n| n.literal.as_deref())
            == Some("others");
        let et_al_use_last = name_format.et_al_use_last.unwrap_or(false);
        let et_al_threshold: Option<i32> = match et_al_min {
            Some(x) if numnames >= x => match (disamb_et_al, et_al_use_first) {
                (Some(n), Some(m)) => Some(m.max(n)),
                (_, y) => y,
            },
            Some(x) if numnames < x && final_name_is_others => Some(numnames - 1),
            _ => None,
        };

        let before_last_delim = match mb_and_term {
            None => delim,
            Some(_) => match name_format
                .delimiter_precedes_last
                .unwrap_or(DelimiterPrecedes::Contextual)
            {
                DelimiterPrecedes::Contextual => {
                    if numnames > 2 {
                        delim
                    } else {
                        ""
                    }
                }
                DelimiterPrecedes::AfterInvertedName => match name_format.as_sort_order {
                    Some(NameAsSortOrder::All) => delim,
                    Some(NameAsSortOrder::First) if numnames < 3 => delim,
                    _ => "",
                },
                DelimiterPrecedes::Always => delim,
                DelimiterPrecedes::Never => "",
            },
        };

        let and_pre_space = if before_last_delim.is_empty() {
            if formatting.suffix.as_deref().is_some_and(ends_with_space) {
                ""
            } else {
                " "
            }
        } else if ends_with_space(before_last_delim) {
            ""
        } else {
            " "
        };
        let and_post_space = if formatting.prefix.as_deref().is_some_and(begins_with_space) {
            ""
        } else {
            " "
        };
        let mb_and_delim = mb_and_term
            .as_deref()
            .map(|t| format!("{and_pre_space}{t}{and_post_space}"));

        let et_al_pre_space = if formatting.suffix.as_deref().is_some_and(ends_with_space) {
            ""
        } else {
            " "
        };

        let before_et_al = match name_format
            .delimiter_precedes_et_al
            .unwrap_or(DelimiterPrecedes::Contextual)
        {
            DelimiterPrecedes::Contextual => {
                if numnames > 2 && et_al_threshold.is_some_and(|t| t > 1) {
                    delim
                } else {
                    et_al_pre_space
                }
            }
            DelimiterPrecedes::AfterInvertedName => match name_format.as_sort_order {
                Some(NameAsSortOrder::All) => delim,
                Some(NameAsSortOrder::First) if et_al_threshold.is_none_or(|t| t < 2) => delim,
                _ => et_al_pre_space,
            },
            DelimiterPrecedes::Always => delim,
            DelimiterPrecedes::Never => et_al_pre_space,
        };

        let et_al = match &names_format.et_al {
            Some((term, f)) => {
                let mut f2 = f.clone();
                let combined_pref = format!(
                    "{before_et_al}{}",
                    f.prefix.as_deref().unwrap_or("")
                );
                f2.prefix = Some(remove_double_spaces(&combined_pref));
                self.with_formatting(&f2, |ev| {
                    ev.lookup_term_output(&Term {
                        name: term.clone(),
                        ..Term::empty()
                    })
                })
            }
            None if et_al_use_last && !final_name_is_others => Output::Formatted(
                Formatting {
                    prefix: Some(before_et_al.to_string()),
                    ..Formatting::default()
                },
                vec![literal("\u{2026} ")],
            ),
            None => Output::Formatted(
                Formatting {
                    prefix: Some(before_et_al.to_string()),
                    ..Formatting::default()
                },
                vec![self.lookup_term_output(&Term {
                    name: "et-al".to_string(),
                    ..Term::empty()
                })],
            ),
        };

        let names2: Vec<Output<A>> = names_out
            .into_iter()
            .enumerate()
            .map(|(i, name_out)| {
                let idx = (i + 1) as i32;
                if et_al_threshold == Some(0) {
                    Output::NullOutput
                } else if idx == 1 {
                    name_out
                } else if et_al_threshold == Some(idx - 1) {
                    if in_sort_key {
                        Output::NullOutput
                    } else {
                        et_al.clone()
                    }
                } else if idx == numnames
                    && et_al_use_last
                    && et_al_threshold.is_some_and(|t| idx > t)
                {
                    name_out
                } else if et_al_threshold.is_some_and(|t| idx - 1 > t) {
                    Output::NullOutput
                } else if in_sort_key {
                    name_out
                } else if idx == numnames {
                    formatted(
                        Formatting {
                            prefix: Some(format!(
                                "{before_last_delim}{}",
                                mb_and_delim.as_deref().unwrap_or("")
                            )),
                            ..Formatting::default()
                        },
                        vec![name_out],
                    )
                } else {
                    formatted(
                        Formatting {
                            prefix: Some(delim.to_string()),
                            ..Formatting::default()
                        },
                        vec![name_out],
                    )
                }
            })
            .collect();

        let combined = if names_format.label_before_name {
            let mut v = label;
            v.extend(names2);
            v
        } else {
            let mut v = names2;
            v.extend(label);
            v
        };
        Output::Tagged(
            Tag::Names(var.clone(), Box::new(names_format.clone()), names.clone()),
            Box::new(grouped(combined)),
        )
    }

    fn format_name(
        &self,
        name_format: &NameFormat,
        formatting: &Formatting,
        order: i32,
        name: &Name,
    ) -> Output<A> {
        let hint = self
            .state
            .reference
            .disambiguation
            .as_ref()
            .and_then(|d| d.name_map.get(name))
            .copied();
        let mut nf2 = name_format.clone();
        match hint {
            None => {}
            Some(NameHints::AddInitials) => {
                nf2.form = Some(NameForm::Long);
            }
            Some(NameHints::AddInitialsIfPrimary) => {
                if order == 1 {
                    nf2.form = Some(NameForm::Long);
                }
            }
            Some(NameHints::AddGivenName) => {
                nf2.form = Some(NameForm::Long);
                nf2.initialize = Some(false);
            }
            Some(NameHints::AddGivenNameIfPrimary) if order == 1 => {
                nf2.form = Some(NameForm::Long);
                nf2.initialize = Some(false);
            }
            Some(NameHints::AddGivenNameIfPrimary) => {}
        }
        let inner = match &name.literal {
            Some(t) => {
                let child = match &name_format.family_formatting {
                    None => vec![literal(t)],
                    Some(f) => vec![Output::Formatted(f.clone(), vec![literal(t)])],
                };
                formatted(formatting.clone(), child)
            }
            None => self.get_display_name(&nf2, formatting, order, name),
        };
        Output::Tagged(Tag::Name(name.clone()), Box::new(inner))
    }

    fn get_name_part_sort_order(&self, name: &Name) -> Vec<String> {
        let demote = self.ctx.style_options.demote_non_dropping_particle;
        let opt_concat = |a: &Option<String>, b: &Option<String>| -> String {
            match (a, b) {
                (Some(x), Some(y)) => format!("{x}{y}"),
                (Some(x), None) | (None, Some(x)) => x.clone(),
                (None, None) => String::new(),
            }
        };
        match &name.literal {
            Some(n) => vec![n.clone()],
            None if is_byzantine_name(name) => match demote {
                DemoteNonDroppingParticle::Never => vec![
                    opt_concat(&name.non_dropping_particle, &name.family),
                    name.dropping_particle.clone().unwrap_or_default(),
                    name.given.clone().unwrap_or_default(),
                    name.suffix.clone().unwrap_or_default(),
                ],
                _ => vec![
                    name.family.clone().unwrap_or_default(),
                    opt_concat(&name.dropping_particle, &name.non_dropping_particle),
                    name.given.clone().unwrap_or_default(),
                    name.suffix.clone().unwrap_or_default(),
                ],
            },
            None => vec![
                name.family.clone().unwrap_or_default(),
                name.given.clone().unwrap_or_default(),
            ],
        }
    }

    fn get_display_name(
        &self,
        name_format: &NameFormat,
        formatting: &Formatting,
        order: i32,
        name: &Name,
    ) -> Output<A> {
        let in_sort_key = self.ctx.in_sort_key;
        let demote = self.ctx.style_options.demote_non_dropping_particle;
        let init_with_hyphen = self.ctx.style_options.initialize_with_hyphen;
        let mblang = self.ctx.locale.language.as_ref();

        let separator = name_format
            .sort_separator
            .as_deref()
            .unwrap_or(", ");
        let is_byz = is_byzantine_name(name);

        let join_space = |x: Output<A>, y: Output<A>| -> Output<A> {
            join_with_space(is_byz, x, y)
        };
        let join_sep = |x: Output<A>, y: Output<A>| -> Output<A> {
            join_with_sep(separator, x, y)
        };

        let family_affixes = |xs: Vec<Output<A>>| -> Output<A> {
            let f = match &name_format.family_formatting {
                None => Formatting::default(),
                Some(ff) => Formatting {
                    prefix: ff.prefix.clone(),
                    suffix: ff.suffix.clone(),
                    ..Formatting::default()
                },
            };
            formatted(f, xs)
        };
        let given_affixes = |xs: Vec<Output<A>>| -> Output<A> {
            let f = match &name_format.given_formatting {
                None => Formatting::default(),
                Some(gf) => Formatting {
                    prefix: gf.prefix.clone(),
                    suffix: gf.suffix.clone(),
                    ..Formatting::default()
                },
            };
            formatted(f, xs)
        };
        let family_fmt = |xs: Vec<Output<A>>| -> Output<A> {
            let f = match &name_format.family_formatting {
                None => Formatting::default(),
                Some(ff) => {
                    let mut f2 = ff.clone();
                    f2.prefix = None;
                    f2.suffix = None;
                    f2
                }
            };
            formatted(f, xs)
        };
        let given_fmt = |xs: Vec<Output<A>>| -> Output<A> {
            let f = match &name_format.given_formatting {
                None => Formatting::default(),
                Some(gf) => {
                    let mut f2 = gf.clone();
                    f2.prefix = None;
                    f2.suffix = None;
                    f2
                }
            };
            formatted(f, xs)
        };

        let non_dropping_particle = match &name.non_dropping_particle {
            None => Output::NullOutput,
            Some(t) => family_fmt(vec![literal(t)]),
        };
        let dropping_particle = match &name.dropping_particle {
            None => Output::NullOutput,
            Some(t) => given_fmt(vec![literal(t)]),
        };
        let given = match &name.given {
            None => Output::NullOutput,
            Some(t) => {
                let initialized = if name.family.is_some()
                    && let Some(ref init_with) = name_format.initialize_with
                {
                    initialize(
                        mblang,
                        name_format.initialize.unwrap_or(true),
                        init_with_hyphen,
                        init_with,
                        t,
                    )
                } else {
                    t.clone()
                };
                given_fmt(vec![literal(&initialized)])
            }
        };
        let family = match &name.family {
            None => Output::NullOutput,
            Some(t) => family_fmt(vec![literal(t)]),
        };
        let suffix = match &name.suffix {
            None => Output::NullOutput,
            Some(t) => literal(t),
        };
        let name_as_sort = match name_format.as_sort_order {
            Some(NameAsSortOrder::All) => true,
            Some(NameAsSortOrder::First) => order == 1,
            None => false,
        };

        let form = name_format.form.unwrap_or(NameForm::Long);
        let body = if is_byz {
            match form {
                NameForm::Long => {
                    if demote == DemoteNonDroppingParticle::Never && (in_sort_key || name_as_sort) {
                        join_sep(
                            join_sep(
                                family_affixes(vec![join_space(non_dropping_particle, family)]),
                                given_affixes(vec![join_space(given, dropping_particle)]),
                            ),
                            suffix,
                        )
                    } else if demote == DemoteNonDroppingParticle::SortOnly && in_sort_key {
                        join_sep(
                            join_sep(
                                family_affixes(vec![family]),
                                given_affixes(vec![join_space(
                                    join_space(given, dropping_particle),
                                    non_dropping_particle,
                                )]),
                            ),
                            suffix,
                        )
                    } else if demote == DemoteNonDroppingParticle::SortOnly && name_as_sort {
                        join_sep(
                            join_sep(
                                family_affixes(vec![join_space(non_dropping_particle, family)]),
                                given_affixes(vec![join_space(given, dropping_particle)]),
                            ),
                            suffix,
                        )
                    } else if demote == DemoteNonDroppingParticle::DisplayAndSort
                        && (in_sort_key || name_as_sort)
                    {
                        join_sep(
                            join_sep(
                                family_affixes(vec![family]),
                                given_affixes(vec![join_space(
                                    join_space(given, dropping_particle),
                                    non_dropping_particle,
                                )]),
                            ),
                            suffix,
                        )
                    } else if name.comma_suffix {
                        join_space(
                            given_affixes(vec![given]),
                            family_affixes(vec![join_sep(
                                join_space(
                                    join_space(dropping_particle, non_dropping_particle),
                                    family,
                                ),
                                suffix,
                            )]),
                        )
                    } else {
                        join_space(
                            given_affixes(vec![given]),
                            family_affixes(vec![join_space(
                                join_space(
                                    join_space(dropping_particle, non_dropping_particle),
                                    family,
                                ),
                                suffix,
                            )]),
                        )
                    }
                }
                NameForm::Short => family_affixes(vec![join_space(non_dropping_particle, family)]),
                NameForm::Count => Output::NullOutput,
            }
        } else {
            match form {
                NameForm::Long => grouped(vec![
                    family_affixes(vec![family]),
                    given_affixes(vec![given]),
                ]),
                NameForm::Short => family_affixes(vec![family]),
                NameForm::Count => Output::NullOutput,
            }
        };

        formatted(formatting.clone(), vec![body])
    }

    fn e_group(&mut self, is_macro: bool, formatting: &Formatting, els: &[Element]) -> Output<A> {
        let old = self.state.var_count;
        let xs = self.e_elements(els);
        let new = self.state.var_count;
        let is_empty =
            new.variables_accessed != old.variables_accessed && new.variables_nonempty == old.variables_nonempty;
        if is_macro && !is_empty {
            self.update_var_count(1, 1);
        }
        if !is_empty {
            formatted(formatting.clone(), xs)
        } else {
            Output::NullOutput
        }
    }

    fn e_choose(&mut self, branches: &[(Match, Vec<Condition>, Vec<Element>)]) -> Vec<Output<A>> {
        let Some((m, conditions, els)) = branches.first() else {
            return Vec::new();
        };
        let disambiguate = self
            .state
            .reference
            .disambiguation
            .as_ref()
            .is_some_and(|d| d.condition);
        let has_locator = self.ctx.locator.is_some();

        let is_numeric_chunk = |t: &str| -> bool {
            let t2 = t
                .trim()
                .trim_end_matches(char::is_alphabetic)
                .trim_start_matches(char::is_alphabetic);
            !t2.is_empty() && t2.chars().all(|c| c.is_ascii_digit())
        };
        let is_numeric = |t: &str| -> bool {
            t.split([',', '-', '&', EN_DASH]).all(is_numeric_chunk)
        };

        let test_cond = |cond: &Condition| -> bool {
            match cond {
                Condition::HasVariable(v) if v.folded() == "locator" => has_locator,
                Condition::HasVariable(v) => self
                    .state
                    .reference
                    .lookup_variable(v)
                    .is_some_and(|x| is_non_empty(&x)),
                Condition::HasType(ts) => match self
                    .state
                    .reference
                    .lookup_variable(&Variable::new("type"))
                {
                    Some(Val::Text(ty)) => ts.contains(&ty),
                    _ => false,
                },
                Condition::IsUncertainDate(v) => matches!(
                    self.state.reference.lookup_variable(v),
                    Some(Val::Date(d)) if d.circa
                ),
                Condition::IsNumeric(v) if v.folded() == "locator" => {
                    self.ctx.locator.as_deref().is_some_and(is_numeric)
                }
                Condition::IsNumeric(v) => match self.state.reference.lookup_variable(v) {
                    Some(Val::Num(_)) => true,
                    Some(Val::Text(x)) => is_numeric(&x),
                    Some(Val::Fancy(x)) => is_numeric(&x.to_text()),
                    _ => false,
                },
                Condition::HasLocatorType(t) => match self.ctx.label.as_deref() {
                    Some("sub verbo") => t.folded() == "sub-verbo",
                    Some(x) => to_variable(x) == *t,
                    None => t.folded() == "page" && has_locator,
                },
                Condition::HasPosition(pos) => self.ctx.position.contains(pos),
                Condition::WouldDisambiguate => disambiguate,
            }
        };

        let matched = match m {
            Match::All => conditions.iter().all(test_cond),
            Match::Any => conditions.iter().any(test_cond),
            Match::None => !conditions.iter().any(test_cond),
        };
        if matched {
            self.e_elements(els)
        } else {
            self.e_choose(&branches[1..])
        }
    }

    fn e_number(&mut self, var: &Variable, nform: NumberForm) -> Output<A> {
        let mbv = self.ask_variable(var);
        let var_terms = self.lookup_term(&Term {
            name: var.original().to_string(),
            ..Term::empty()
        });
        let mb_gender = var_terms.first().and_then(|(t, _)| t.gender);
        let nparts: Vec<Val<A>> = match &mbv {
            Some(Val::Num(n)) => vec![Val::Num(*n)],
            Some(Val::Fancy(x)) => split_nums(&x.to_text()),
            Some(Val::Text(t)) => split_nums(t),
            _ => Vec::new(),
        };
        if mbv.is_some() {
            self.delete_substituted_variables(std::slice::from_ref(var));
        }
        let outs: Vec<Output<A>> = nparts
            .iter()
            .map(|p| self.eval_number(nform, mb_gender, p))
            .collect();
        grouped(outs)
    }

    fn eval_number(
        &mut self,
        form: NumberForm,
        mb_gender: Option<TermGender>,
        val: &Val<A>,
    ) -> Output<A> {
        match val {
            Val::Num(i) => {
                let i = *i;
                let dectext = i.to_string();
                let numterm = |prefix: &str, x: i32| Term {
                    name: format!("{prefix}-{x:02}"),
                    gender_form: mb_gender,
                    ..Term::empty()
                };
                match form {
                    NumberForm::Numeric => Output::Literal(A::from_text(&dectext)),
                    NumberForm::Ordinal => {
                        let twomatch = numterm("ordinal", i.rem_euclid(100));
                        let mut res = self.lookup_term(&twomatch);
                        if i > 99 {
                            res.retain(|(t, _)| t.term_match != Some(TermMatch::WholeNumber));
                        }
                        if let Some((_, suff)) = res.first() {
                            return Output::Literal(
                                A::from_text(&dectext).concat(parse_csl_json(&self.ctx.locale, suff)),
                            );
                        }
                        let onematch = numterm("ordinal", i.rem_euclid(10));
                        let mut res2 = self.lookup_term(&onematch);
                        if i > 10 {
                            res2.retain(|(t, _)| {
                                t.term_match.is_none()
                                    || t.term_match == Some(TermMatch::LastDigit)
                            });
                        }
                        if let Some((_, suff)) = res2.first() {
                            return Output::Literal(
                                A::from_text(&dectext).concat(parse_csl_json(&self.ctx.locale, suff)),
                            );
                        }
                        let fallback = Term {
                            name: "ordinal".to_string(),
                            ..Term::empty()
                        };
                        let res3 = self.lookup_term(&fallback);
                        if let Some((_, suff)) = res3.first() {
                            Output::Literal(
                                A::from_text(&dectext).concat(parse_csl_json(&self.ctx.locale, suff)),
                            )
                        } else {
                            self.warn(format!("no ordinal suffix found for {dectext}"));
                            Output::Literal(A::from_text(&dectext))
                        }
                    }
                    NumberForm::LongOrdinal => {
                        if (1..=10).contains(&i) {
                            let res = self.lookup_term(&numterm("long-ordinal", i));
                            if let Some((_, t)) = res.first() {
                                return Output::Literal(A::from_text(t));
                            }
                        }
                        self.eval_number(NumberForm::Ordinal, mb_gender, &Val::Num(i))
                    }
                    NumberForm::Roman => Output::Literal(A::from_text(&to_roman_numeral(i))),
                }
            }
            Val::Text(t) => Output::Literal(A::from_text(t)),
            Val::Fancy(t) => Output::Literal(t.clone()),
            _ => Output::NullOutput,
        }
    }

    fn ask_variable(&mut self, v: &Variable) -> Option<Val<A>> {
        if v.folded() == "page-first" {
            let res = self.ask_variable(&Variable::new("page"));
            return match res {
                Some(Val::Text(t)) => Some(Val::Text(
                    t.chars().take_while(|&c| !is_sep_punct(c)).collect(),
                )),
                Some(Val::Fancy(x)) => Some(Val::Text(
                    x.to_text()
                        .chars()
                        .take_while(|&c| !is_sep_punct(c))
                        .collect(),
                )),
                Some(Val::Num(n)) => Some(Val::Num(n)),
                _ => None,
            };
        }
        match self.state.reference.lookup_variable(v) {
            Some(x) if is_non_empty(&x) && x != Val::Substituted => {
                self.update_var_count(1, 1);
                Some(x)
            }
            _ => {
                self.update_var_count(1, 0);
                None
            }
        }
    }
}

// --- Pure helper functions ---

fn literal<A: CiteprocOutput>(s: &str) -> Output<A> {
    Output::Literal(A::from_text(s))
}

fn nub_ord<T: Ord + Clone>(iter: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for x in iter {
        if seen.insert(x.clone()) {
            out.push(x);
        }
    }
    out
}

fn nub_ord_on<T, K: Ord>(items: Vec<T>, key: impl Fn(&T) -> K) -> Vec<T> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for x in items {
        if seen.insert(key(&x)) {
            out.push(x);
        }
    }
    out
}

fn alter_reference_disambiguation<A>(
    r: &mut Reference<A>,
    f: impl FnOnce(&mut DisambiguationData),
) {
    let d = r
        .disambiguation
        .get_or_insert_with(DisambiguationData::default);
    f(d);
}

fn basic_item<A>(id: ItemId) -> CitationItem<A> {
    CitationItem {
        id,
        label: None,
        locator: None,
        item_type: CitationItemType::NormalCite,
        prefix: None,
        suffix: None,
        data: None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct DisambData {
    item: ItemId,
    names: Vec<Name>,
    dates: Vec<Date>,
    rendered: String,
}

fn transpose_names(items: &[DisambData]) -> Vec<Vec<(ItemId, Name)>> {
    let max_len = items.iter().map(|d| d.names.len()).max().unwrap_or(0);
    let mut cols = Vec::with_capacity(max_len);
    for col_idx in 0..max_len {
        let mut col = Vec::new();
        for d in items {
            if let Some(n) = d.names.get(col_idx) {
                col.push((d.item.clone(), n.clone()));
            }
        }
        cols.push(col);
    }
    cols
}

fn get_ambiguities<A: CiteprocOutput>(outputs: &[Output<A>]) -> Vec<Vec<DisambData>> {
    let mut dds: Vec<DisambData> = extract_tag_items(outputs)
        .into_iter()
        .map(|(iid, x)| to_disamb_data(iid, x))
        .collect();
    dds.sort_by(|a, b| a.rendered.cmp(&b.rendered));

    let mut groups: Vec<Vec<DisambData>> = Vec::new();
    for d in dds {
        if let Some(last_g) = groups.last_mut()
            && last_g[0].rendered == d.rendered
        {
            last_g.push(d);
        } else {
            groups.push(vec![d]);
        }
    }

    groups
        .into_iter()
        .filter_map(|zs| {
            if zs.len() <= 1 || zs[0].rendered.is_empty() {
                return None;
            }
            let deduped = nub_ord_on(zs, |d| d.item.clone());
            if deduped.len() > 1 {
                Some(deduped)
            } else {
                None
            }
        })
        .collect()
}

fn extract_tag_items<A>(xs: &[Output<A>]) -> Vec<(ItemId, &Output<A>)> {
    let mut out = Vec::new();
    for root in xs {
        for node in universe_vec(root) {
            if let Output::Tagged(Tag::Item(CitationItemType::NormalCite, iid), inner) = node {
                let has_ibid = universe_vec(inner).into_iter().any(|n| {
                    matches!(n, Output::Tagged(Tag::Term(trm), _) if trm.name == "ibid")
                });
                if !has_ibid {
                    out.push((iid.clone(), inner.as_ref()));
                }
            }
        }
    }
    out
}

fn to_disamb_data<A: CiteprocOutput>(iid: ItemId, x: &Output<A>) -> DisambData {
    let nodes = universe_vec(x);
    let mut names = Vec::new();
    let mut dates = Vec::new();
    for n in nodes {
        match n {
            Output::Tagged(Tag::Names(_, _, ns), _) => names.extend(ns.iter().cloned()),
            Output::Tagged(Tag::Date(d), _) => dates.push(d.clone()),
            _ => {}
        }
    }
    DisambData {
        item: iid,
        names,
        dates,
        rendered: output_to_text(x),
    }
}

fn initials_match(mblang: Option<&Lang>, x: &Name, y: &Name) -> bool {
    match (&x.given, &y.given) {
        (Some(gx), Some(gy)) => {
            initialize(mblang, true, false, "", gx) == initialize(mblang, true, false, "", gy)
        }
        _ => false,
    }
}

fn is_disambiguated(
    mblang: Option<&Lang>,
    mbrule: Option<GivenNameDisambiguationRule>,
    et_al_min: usize,
    xs: &[DisambData],
    x: &DisambData,
) -> bool {
    let disamb_name = |d: &DisambData| -> Vec<Name> {
        let taken: Vec<Name> = d.names.iter().take(et_al_min).cloned().collect();
        match mbrule {
            Some(GivenNameDisambiguationRule::AllNames)
            | Some(GivenNameDisambiguationRule::ByCite) => taken,
            Some(GivenNameDisambiguationRule::AllNamesWithInitials) => taken
                .into_iter()
                .map(|mut n| {
                    n.given = n
                        .given
                        .as_deref()
                        .map(|g| initialize(mblang, true, false, "", g));
                    n
                })
                .collect(),
            Some(GivenNameDisambiguationRule::PrimaryName) => taken
                .into_iter()
                .enumerate()
                .map(|(i, mut n)| {
                    if i > 0 {
                        n.given = None;
                    }
                    n
                })
                .collect(),
            Some(GivenNameDisambiguationRule::PrimaryNameWithInitials) => taken
                .into_iter()
                .enumerate()
                .map(|(i, mut n)| {
                    if i == 0 {
                        n.given = n
                            .given
                            .as_deref()
                            .map(|g| initialize(mblang, true, false, "", g));
                    } else {
                        n.given = None;
                    }
                    n
                })
                .collect(),
            None => taken
                .into_iter()
                .map(|mut n| {
                    n.given = None;
                    n
                })
                .collect(),
        }
    };
    let dx = disamb_name(x);
    xs.iter().all(|y| x == y || disamb_name(y) != dx)
}

fn sort_citation_items<A: Clone>(
    items: &[CitationItem<A>],
    sort_key_map: &BTreeMap<ItemId, Vec<SortKeyValue>>,
    collate_lang: Option<&Lang>,
) -> Vec<CitationItem<A>> {
    let can_group = |i1: &CitationItem<A>, i2: &CitationItem<A>| {
        i1.suffix.is_none() && i2.prefix.is_none() && i2.suffix.is_none() && i1.prefix.is_none()
    };
    let mut groups: Vec<Vec<CitationItem<A>>> = Vec::new();
    for it in items {
        if let Some(last_g) = groups.last_mut()
            && can_group(&last_g[0], it)
        {
            last_g.push(it.clone());
        } else {
            groups.push(vec![it.clone()]);
        }
    }
    let mut out = Vec::with_capacity(items.len());
    for mut g in groups {
        g.sort_by(|i1, i2| {
            let k1 = sort_key_map.get(&i1.id).map(Vec::as_slice).unwrap_or(&[]);
            let k2 = sort_key_map.get(&i2.id).map(Vec::as_slice).unwrap_or(&[]);
            comp_sort_key_values(collate_lang, k1, k2)
        });
        out.extend(g);
    }
    out
}

fn handle_suppress_authors<A: Clone + PartialEq>(out: Output<A>) -> Output<A> {
    transform_output(out, &|node| match node {
        Output::Tagged(Tag::Item(CitationItemType::SuppressAuthor, cid), inner) => {
            let authors = get_authors(&inner);
            let stripped = transform_output(*inner, &|n| {
                if n == authors {
                    Output::NullOutput
                } else {
                    n
                }
            });
            Output::Tagged(
                Tag::Item(CitationItemType::SuppressAuthor, cid),
                Box::new(stripped),
            )
        }
        other => other,
    })
}

fn handle_author_only<A: CiteprocOutput>(is_note: bool, out: Output<A>) -> Output<A> {
    match out {
        Output::Formatted(f, mut xs)
            if matches!(
                xs.first(),
                Some(Output::Tagged(Tag::Item(CitationItemType::AuthorOnly, _), _))
            ) =>
        {
            let first = xs.remove(0);
            if is_note {
                let mut parts = vec![first];
                if !xs.is_empty() {
                    parts.push(Output::InNote(Box::new(formatted(f, xs))));
                }
                formatted(Formatting::default(), parts)
            } else {
                let mut parts = vec![first];
                if !xs.is_empty() {
                    parts.push(Output::Literal(A::from_text(" ")));
                    parts.push(formatted(f, xs));
                }
                formatted(Formatting::default(), parts)
            }
        }
        Output::Formatted(f, mut ys)
            if matches!(
                ys.first(),
                Some(Output::Formatted(_, inner))
                    if matches!(
                        inner.first(),
                        Some(Output::Tagged(Tag::Item(CitationItemType::AuthorOnly, _), _))
                    )
            ) =>
        {
            let Output::Formatted(f2, mut xs) = ys.remove(0) else {
                unreachable!()
            };
            let first = xs.remove(0);
            let both_empty = xs.is_empty() && ys.is_empty();
            if is_note {
                let mut parts = vec![first];
                if !both_empty {
                    let mut rest = vec![formatted(f2, xs)];
                    rest.extend(ys);
                    parts.push(Output::InNote(Box::new(formatted(f, rest))));
                }
                formatted(Formatting::default(), parts)
            } else {
                let mut parts = vec![first];
                if !both_empty {
                    let mut rest = vec![formatted(f2, xs)];
                    rest.extend(ys);
                    parts.push(Output::Literal(A::from_text(" ")));
                    parts.push(formatted(f, rest));
                }
                Output::Formatted(Formatting::default(), parts)
            }
        }
        other => {
            if is_note {
                Output::InNote(Box::new(other))
            } else {
                other
            }
        }
    }
}

fn get_authors<A: Clone>(x: &Output<A>) -> Output<A> {
    for node in universe_vec(x) {
        if matches!(node, Output::Tagged(Tag::Names(..), _)) {
            return node.clone();
        }
    }
    Output::NullOutput
}

fn remove_names<A>(x: Output<A>) -> Output<A> {
    match x {
        Output::Tagged(Tag::Names(..), _) => Output::NullOutput,
        other => other,
    }
}

fn subsequent_author_substitutes<A: CiteprocOutput>(
    sub: &SubsequentAuthorSubstitute,
    bs: Vec<Output<A>>,
) -> Vec<Output<A>> {
    let replacement = A::from_text(&sub.substitute);
    let mut out = Vec::with_capacity(bs.len());
    let mut idx = 0;
    while idx < bs.len() {
        let x = bs[idx].clone();
        let xnames = get_first_names(&x).unwrap_or_else(|| (Vec::new(), Output::NullOutput));
        let mut samenames = Vec::new();
        for z in &bs[idx + 1..] {
            if let Some(z2) = replace_match_one(sub.rule, &replacement, &xnames, z) {
                samenames.push(z2);
            } else {
                break;
            }
        }
        let step = 1 + samenames.len();
        out.push(x);
        out.extend(samenames);
        idx += step;
    }
    out
}

fn get_first_names<A: Clone>(out: &Output<A>) -> Option<(Vec<Name>, Output<A>)> {
    let Output::Formatted(_, xs) = out else {
        return None;
    };
    let first = xs.first()?;
    for node in universe_vec(first) {
        if let Output::Tagged(Tag::Names(_, _, ns), r) = node {
            return Some((ns.clone(), r.as_ref().clone()));
        }
    }
    None
}

fn replace_match_one<A: CiteprocOutput>(
    rule: SubsequentAuthorSubstituteRule,
    replacement: &A,
    (names, raw): &(Vec<Name>, Output<A>),
    z: &Output<A>,
) -> Option<Output<A>> {
    match z {
        Output::Tagged(t @ Tag::Item(..), y) => Some(Output::Tagged(
            t.clone(),
            Box::new(replace_match_one(rule, replacement, (names.clone(), raw.clone()).as_ref_pair(), y)?),
        )),
        Output::Formatted(f, ys) if !ys.is_empty() => {
            let first2 = replace_match_one(rule, replacement, &(names.clone(), raw.clone()), &ys[0])?;
            let mut ys2 = Vec::with_capacity(ys.len());
            ys2.push(first2);
            ys2.extend_from_slice(&ys[1..]);
            Some(Output::Formatted(f.clone(), ys2))
        }
        Output::Tagged(Tag::Names(t, nf, ns), r) => {
            let eff_rule = if names.is_empty() {
                SubsequentAuthorSubstituteRule::CompleteAll
            } else {
                rule
            };
            let y = Output::Tagged(Tag::Names(t.clone(), nf.clone(), ns.clone()), r.clone());
            match eff_rule {
                SubsequentAuthorSubstituteRule::CompleteAll => {
                    if ns == names && (!names.is_empty() || r.as_ref() == raw) {
                        Some(replace_all_names(y, replacement))
                    } else {
                        None
                    }
                }
                SubsequentAuthorSubstituteRule::CompleteEach => {
                    if ns == names {
                        Some(transform_output(y, &|node| match node {
                            Output::Tagged(Tag::Name(n), _) if names.contains(&n) => {
                                Output::Tagged(Tag::Name(n), Box::new(Output::Literal(replacement.clone())))
                            }
                            other => other,
                        }))
                    } else {
                        None
                    }
                }
                SubsequentAuthorSubstituteRule::PartialEach => {
                    let num = count_matching_prefix(ns, names);
                    if num >= 1 {
                        Some(replace_first_n(y, num, replacement))
                    } else {
                        None
                    }
                }
                SubsequentAuthorSubstituteRule::PartialFirst => {
                    let num = count_matching_prefix(ns, names);
                    if num >= 1 {
                        Some(replace_first_n(y, 1, replacement))
                    } else {
                        None
                    }
                }
            }
        }
        _ => None,
    }
}

trait PairRef<X, Y> {
    fn as_ref_pair(&self) -> &(X, Y);
}
impl<X, Y> PairRef<X, Y> for (X, Y) {
    fn as_ref_pair(&self) -> &(X, Y) {
        self
    }
}

fn count_matching_prefix(a: &[Name], b: &[Name]) -> usize {
    a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count()
}

fn replace_all_names<A: Clone>(y: Output<A>, replacement: &A) -> Output<A> {
    match y {
        Output::Tagged(Tag::Names(t, nf, ns), x) => {
            let inner = if ns.is_empty() {
                Output::Literal(replacement.clone())
            } else {
                let removed = transform_output(*x, &|node| match node {
                    Output::Tagged(Tag::Name(_), _) => Output::NullOutput,
                    other => other,
                });
                match removed {
                    Output::Formatted(f2, mut xs) => {
                        xs.insert(0, Output::Literal(replacement.clone()));
                        Output::Formatted(f2, xs)
                    }
                    _ => Output::Literal(replacement.clone()),
                }
            };
            Output::Tagged(Tag::Names(t, nf, ns), Box::new(inner))
        }
        other => other,
    }
}

fn replace_first_n<A: Clone>(y: Output<A>, num: usize, replacement: &A) -> Output<A> {
    transform_output(y, &|node| match node {
        Output::Tagged(Tag::Names(t, nf, ns), x) => {
            let mut cur = Output::Tagged(Tag::Names(t, nf, ns.clone()), x);
            for target in ns.iter().take(num).rev() {
                cur = transform_output(cur, &|n| match n {
                    Output::Tagged(Tag::Name(nm), _) if &nm == target => {
                        Output::Tagged(Tag::Name(nm), Box::new(Output::Literal(replacement.clone())))
                    }
                    other => other,
                });
            }
            cur
        }
        other => other,
    })
}

// --- Grouping and collapsing ---

fn group_and_collapse_citations<A: CiteprocOutput>(
    cite_group_delim: &str,
    year_suffix_delim: Option<&str>,
    after_collapse_delim: Option<&str>,
    collapsing: Option<Collapsing>,
    out: Output<A>,
) -> Output<A> {
    let Output::Formatted(f, xs) = out else {
        return out;
    };
    match collapsing {
        Some(Collapsing::CitationNumber) => {
            let mut f2 = f.clone();
            f2.delimiter = None;
            let groups = group_successive(xs, is_adjacent_citation_number);
            let mut acc: Vec<Output<A>> = Vec::new();
            for ys in groups.into_iter().rev() {
                let mut next = Vec::new();
                if ys.len() >= 3 {
                    let yhead = ys.first().unwrap().clone();
                    let ylast = ys.last().unwrap().clone();
                    next.push(Output::Formatted(
                        Formatting {
                            delimiter: Some(EN_DASH.to_string()),
                            ..Formatting::default()
                        },
                        vec![yhead, ylast],
                    ));
                    if !acc.is_empty() {
                        next.push(
                            after_collapse_delim
                                .map(literal)
                                .unwrap_or(Output::NullOutput),
                        );
                        next.extend(acc);
                    }
                } else {
                    next.push(Output::Formatted(
                        Formatting {
                            delimiter: f.delimiter.clone(),
                            ..Formatting::default()
                        },
                        ys,
                    ));
                    if !acc.is_empty() {
                        next.push(
                            f.delimiter
                                .as_deref()
                                .map(literal)
                                .unwrap_or(Output::NullOutput),
                        );
                        next.extend(acc);
                    }
                }
                acc = next;
            }
            Output::Formatted(f2, acc)
        }
        Some(collapse_type) => {
            let mut f2 = f.clone();
            f2.delimiter = None;
            let groups = group_with(xs, same_names);
            let mut acc: Vec<Output<A>> = Vec::new();
            for grp in groups.into_iter().rev() {
                if grp.is_empty() {
                    continue;
                }
                let mut ys_prime = Vec::with_capacity(grp.len());
                ys_prime.push(grp[0].clone());
                for item in &grp[1..] {
                    ys_prime.push(transform_output(item.clone(), &remove_names));
                }
                let ws = collapse_year_suffix(collapse_type, year_suffix_delim, &ys_prime);
                let no_collapse = ws == grp;
                let no_year_suffix_collapse = ws == ys_prime;
                let any_has_locator = ws.iter().any(|u| {
                    universe_vec(u)
                        .into_iter()
                        .any(|n| matches!(n, Output::Tagged(Tag::Locator, _)))
                });
                let flipped_after_collapse_delim = collapse_type == Collapsing::Year;

                let mut cg_items: Vec<Output<A>> = Vec::new();
                for u in ws.into_iter().rev() {
                    if cg_items.is_empty() {
                        cg_items.push(u);
                    } else {
                        let suff = if no_collapse
                            || (no_year_suffix_collapse
                                && !(flipped_after_collapse_delim && any_has_locator))
                        {
                            Some(cite_group_delim.to_string())
                        } else {
                            after_collapse_delim
                                .map(str::to_string)
                                .or_else(|| f.delimiter.clone())
                        };
                        let mut next = vec![Output::Formatted(
                            Formatting {
                                suffix: suff,
                                ..Formatting::default()
                            },
                            vec![u],
                        )];
                        next.extend(cg_items);
                        cg_items = next;
                    }
                }

                let group_suffix = if acc.is_empty() {
                    None
                } else if no_collapse && !flipped_after_collapse_delim {
                    f.delimiter.clone()
                } else {
                    after_collapse_delim
                        .map(str::to_string)
                        .or_else(|| f.delimiter.clone())
                };
                let mut next = vec![Output::Formatted(
                    Formatting {
                        delimiter: None,
                        suffix: group_suffix,
                        ..Formatting::default()
                    },
                    cg_items,
                )];
                next.extend(acc);
                acc = next;
            }
            Output::Formatted(f2, acc)
        }
        None => {
            let groups = group_with(xs, same_names);
            let mapped = groups
                .into_iter()
                .map(|g| {
                    Output::Formatted(
                        Formatting {
                            delimiter: Some(cite_group_delim.to_string()),
                            ..Formatting::default()
                        },
                        g,
                    )
                })
                .collect();
            Output::Formatted(f, mapped)
        }
    }
}

fn has_prefix<A>(x: &Output<A>) -> bool {
    universe_vec(x)
        .into_iter()
        .any(|n| matches!(n, Output::Tagged(Tag::Prefix, _)))
}

fn has_suffix<A>(x: &Output<A>) -> bool {
    universe_vec(x)
        .into_iter()
        .any(|n| matches!(n, Output::Tagged(Tag::Suffix, _)))
}

fn has_no_prefix_or_suffix<A>(x: &Output<A>) -> bool {
    !has_prefix(x) && !has_suffix(x)
}

fn group_with<A: Clone>(mut zs: Vec<Output<A>>, is_matched: fn(&Output<A>, &Output<A>) -> bool) -> Vec<Vec<Output<A>>> {
    let mut out = Vec::new();
    while !zs.is_empty() {
        let z = zs.remove(0);
        if has_suffix(&z) {
            out.push(vec![z]);
            continue;
        }
        let split_at = zs
            .iter()
            .position(|x| !has_no_prefix_or_suffix(x))
            .unwrap_or(zs.len());
        if split_at == 0 {
            out.push(vec![z]);
            continue;
        }
        let ys = zs.split_off(split_at);
        let ws = zs;
        let mut matched = vec![z.clone()];
        let mut unmatched = Vec::new();
        for w in ws {
            if is_matched(&z, &w) {
                matched.push(w);
            } else {
                unmatched.push(w);
            }
        }
        out.push(matched);
        unmatched.extend(ys);
        zs = unmatched;
    }
    out
}

fn group_successive<T>(xs: Vec<T>, is_adjacent: fn(&T, &T) -> bool) -> Vec<Vec<T>> {
    let mut out: Vec<Vec<T>> = Vec::new();
    for x in xs {
        if let Some(last_g) = out.last_mut()
            && is_adjacent(last_g.last().unwrap(), &x)
        {
            last_g.push(x);
        } else {
            out.push(vec![x]);
        }
    }
    out
}

fn is_adjacent_citation_number<A>(a: &Output<A>, b: &Output<A>) -> bool {
    let extract_num = |o: &Output<A>| -> Option<i32> {
        let Output::Tagged(Tag::Item(..), inner) = o else {
            return None;
        };
        match inner.as_ref() {
            Output::Formatted(_, xs) if xs.len() == 1 => match &xs[0] {
                Output::Tagged(Tag::CitationNumber(n), _) => Some(*n),
                _ => None,
            },
            Output::Tagged(Tag::CitationNumber(n), _) => Some(*n),
            _ => None,
        }
    };
    match (extract_num(a), extract_num(b)) {
        (Some(n1), Some(n2)) => n2 == n1 + 1,
        _ => false,
    }
}

fn extract_tagged<A: Clone>(x: &Output<A>) -> Option<Output<A>> {
    let items: Vec<&Output<A>> = universe_vec(x)
        .into_iter()
        .filter(|n| matches!(n, Output::Tagged(Tag::Item(ty, _), _) if *ty != CitationItemType::AuthorOnly))
        .collect();
    if items.is_empty() {
        return None;
    }
    for it in &items {
        for n in universe_vec(it) {
            if matches!(n, Output::Tagged(Tag::Names(..), _)) {
                return Some(n.clone());
            }
        }
    }
    for it in &items {
        for n in universe_vec(it) {
            if matches!(n, Output::Tagged(Tag::Date(_), _)) {
                return Some(n.clone());
            }
        }
    }
    None
}

fn same_names<A: Clone + PartialEq>(x: &Output<A>, y: &Output<A>) -> bool {
    match (extract_tagged(x), extract_tagged(y)) {
        (
            Some(Output::Tagged(Tag::Names(t1, _, ns1), ws1)),
            Some(Output::Tagged(Tag::Names(t2, _, ns2), ws2)),
        ) => {
            t1 == t2
                && if ns1 == ns2 {
                    !ns1.is_empty() || ws1 == ws2
                } else {
                    ws1 == ws2
                }
        }
        (
            Some(Output::Tagged(Tag::Date(_), _)),
            Some(Output::Tagged(Tag::Date(_), _)),
        ) => true,
        _ => false,
    }
}

fn collapse_year_suffix<A: Clone>(
    collapse_type: Collapsing,
    year_suffix_delim: Option<&str>,
    zs: &[Output<A>],
) -> Vec<Output<A>> {
    let use_ranges = match collapse_type {
        Collapsing::YearSuffix => false,
        Collapsing::YearSuffixRanged => true,
        _ => return zs.to_vec(),
    };
    let mut cur: Vec<Output<A>> = Vec::new();
    let mut items: Vec<Output<A>> = Vec::new();
    for item in zs {
        if cur.is_empty() {
            cur.push(item.clone());
        } else if get_years(&cur[0]) == get_years(item) {
            let stripped = transform_output(item.clone(), &remove_year);
            cur.push(stripped);
        } else {
            let grp = year_suffix_group(use_ranges, year_suffix_delim, cur);
            items.push(grp);
            cur = vec![item.clone()];
        }
    }
    if !cur.is_empty() {
        items.push(year_suffix_group(use_ranges, year_suffix_delim, cur));
    }
    items
}

fn year_suffix_group<A: Clone>(
    use_ranges: bool,
    year_suffix_delim: Option<&str>,
    mut zs: Vec<Output<A>>,
) -> Output<A> {
    if zs.len() == 1 {
        return zs.pop().unwrap();
    }
    let children = if use_ranges {
        group_successive(zs, is_successive_year_suffix)
            .into_iter()
            .map(|g| rangify_group(year_suffix_delim, g))
            .collect()
    } else {
        zs
    };
    Output::Formatted(
        Formatting {
            delimiter: year_suffix_delim.map(str::to_string),
            ..Formatting::default()
        },
        children,
    )
}

fn is_successive_year_suffix<A>(x: &Output<A>, y: &Output<A>) -> bool {
    let xs: Vec<i32> = universe_vec(x)
        .into_iter()
        .filter_map(|n| match n {
            Output::Tagged(Tag::YearSuffix(c), _) => Some(*c),
            _ => None,
        })
        .collect();
    let ys: Vec<i32> = universe_vec(y)
        .into_iter()
        .filter_map(|n| match n {
            Output::Tagged(Tag::YearSuffix(d), _) => Some(*d),
            _ => None,
        })
        .collect();
    matches!((xs.as_slice(), ys.as_slice()), ([c], [d]) if *d == *c + 1)
}

fn rangify_group<A: Clone>(year_suffix_delim: Option<&str>, mut zs: Vec<Output<A>>) -> Output<A> {
    if zs.len() >= 3 {
        let zhead = zs.first().unwrap().clone();
        let zlast = zs.last().unwrap().clone();
        Output::Formatted(
            Formatting {
                delimiter: Some(EN_DASH.to_string()),
                ..Formatting::default()
            },
            vec![zhead, zlast],
        )
    } else if zs.len() == 1 {
        zs.pop().unwrap()
    } else {
        Output::Formatted(
            Formatting {
                delimiter: year_suffix_delim.map(str::to_string),
                ..Formatting::default()
            },
            zs,
        )
    }
}

fn get_years<A>(x: &Output<A>) -> Vec<Vec<Option<i32>>> {
    universe_vec(x)
        .into_iter()
        .filter_map(|n| match n {
            Output::Tagged(Tag::Date(d), _) if d.literal.is_none() => Some(
                d.parts
                    .iter()
                    .map(|DateParts(ps)| ps.first().copied())
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

fn remove_year<A: Clone>(out: Output<A>) -> Output<A> {
    match out {
        Output::Tagged(Tag::Date(d), x) => {
            let ys = universe_vec(&x)
                .into_iter()
                .find(|n| matches!(n, Output::Tagged(Tag::YearSuffix(_), _)))
                .cloned()
                .unwrap_or(Output::NullOutput);
            Output::Tagged(Tag::Date(d), Box::new(ys))
        }
        other => other,
    }
}

// --- Sorting helpers ---

fn normalize_sort_key(s: &str) -> Vec<String> {
    let folded = s.to_lowercase();
    folded
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '\'' | '\u{2019}' | ',' | '\u{02BE}' | '\u{02BF}')
        })
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn comp_sort_key_value(lang: Option<&Lang>, sk1: &SortKeyValue, sk2: &SortKeyValue) -> Ordering {
    match (sk1, sk2) {
        (SortKeyValue(_, None), SortKeyValue(_, None)) => Ordering::Equal,
        (SortKeyValue(_, None), SortKeyValue(_, Some(_))) => Ordering::Greater,
        (SortKeyValue(_, Some(_)), SortKeyValue(_, None)) => Ordering::Less,
        (SortKeyValue(SortDirection::Ascending, Some(t1)), SortKeyValue(SortDirection::Ascending, Some(t2))) => {
            collate_key_list(lang, t1, t2)
        }
        (SortKeyValue(SortDirection::Descending, Some(t1)), SortKeyValue(SortDirection::Descending, Some(t2))) => {
            collate_key_list(lang, t2, t1)
        }
        _ => Ordering::Equal,
    }
}

fn collate_key_list(lang: Option<&Lang>, xs: &[String], ys: &[String]) -> Ordering {
    for (x, y) in xs.iter().zip(ys.iter()) {
        let ord = unicode::comp(lang, x, y);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    xs.len().cmp(&ys.len())
}

fn comp_sort_key_values(lang: Option<&Lang>, xs: &[SortKeyValue], ys: &[SortKeyValue]) -> Ordering {
    for (x, y) in xs.iter().zip(ys.iter()) {
        let ord = comp_sort_key_value(lang, x, y);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    xs.len().cmp(&ys.len())
}

fn date_to_text(d: &Date) -> String {
    let to_year = |y: i32| -> String {
        if y < 0 {
            format!("N{:09}", 999_999_999 + y)
        } else {
            format!("P{y:09}")
        }
    };
    let mut out = String::new();
    for DateParts(ps) in &d.parts {
        match ps.as_slice() {
            [] => {}
            [y] => {
                out.push_str(&to_year(*y));
                out.push_str("0000");
            }
            [y, m] => {
                out.push_str(&to_year(*y));
                out.push_str(&format!("{m:02}00"));
            }
            [y, m, day, ..] => {
                out.push_str(&to_year(*y));
                out.push_str(&format!("{m:02}{day:02}"));
            }
        }
    }
    out
}

// --- Layout / formatting helpers ---

fn move_suffix_inside_display<A: Clone>(
    zs: &[Output<A>],
    suffix: Option<&str>,
) -> Option<Vec<Output<A>>> {
    let suff = suffix?;
    let last = zs.last()?;
    let init = &zs[..zs.len() - 1];
    match last {
        Output::Tagged(Tag::Item(ct, id), inner) => {
            if let Output::Formatted(f, ys) = inner.as_ref() {
                let ys2 = move_suffix_inside_display(ys, Some(suff))?;
                let mut out = init.to_vec();
                out.push(Output::Tagged(
                    Tag::Item(*ct, id.clone()),
                    Box::new(Output::Formatted(f.clone(), ys2)),
                ));
                Some(out)
            } else {
                None
            }
        }
        Output::Formatted(f, ys) => {
            if f.display.is_some() {
                let mut f2 = f.clone();
                f2.suffix = Some(format!("{}{suff}", f.suffix.as_deref().unwrap_or("")));
                let mut out = init.to_vec();
                out.push(Output::Formatted(f2, ys.clone()));
                Some(out)
            } else {
                let ys2 = move_suffix_inside_display(ys, Some(suff))?;
                let mut out = init.to_vec();
                out.push(Output::Formatted(f.clone(), ys2));
                Some(out)
            }
        }
        _ => None,
    }
}

fn second_field_align<A>(mut xs: Vec<Output<A>>) -> Vec<Output<A>> {
    if xs.len() == 1 && matches!(&xs[0], Output::Linked(_, inner) if !inner.is_empty()) {
        let Output::Linked(t, mut inner) = xs.pop().unwrap() else {
            unreachable!()
        };
        let first = inner.remove(0);
        return second_field_align(vec![first, Output::Linked(t, inner)]);
    }
    if xs.is_empty() {
        return Vec::new();
    }
    let first = xs.remove(0);
    vec![
        formatted(
            Formatting {
                display: Some(DisplayStyle::LeftMargin),
                ..Formatting::default()
            },
            vec![first],
        ),
        formatted(
            Formatting {
                display: Some(DisplayStyle::RightInline),
                ..Formatting::default()
            },
            xs,
        ),
    ]
}

fn capitalize_initial_term<A>(mut zs: Vec<Output<A>>) -> Vec<Output<A>> {
    if let Some(first) = zs.first_mut() {
        let taken = std::mem::replace(first, Output::NullOutput);
        *first = cap_init_one(taken);
    }
    zs
}

fn cap_init_one<A>(out: Output<A>) -> Output<A> {
    match out {
        Output::Tagged(Tag::Term(t), x) => Output::Tagged(
            Tag::Term(t),
            Box::new(formatted(
                Formatting {
                    text_case: Some(TextCase::CapitalizeFirst),
                    ..Formatting::default()
                },
                vec![*x],
            )),
        ),
        Output::Formatted(f, xs) => Output::Formatted(f, capitalize_initial_term(xs)),
        Output::Tagged(tg, x) => Output::Tagged(tg, Box::new(cap_init_one(*x))),
        other => other,
    }
}

fn group_page_ranges(x: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    for (idx, c) in x.char_indices() {
        if c == ',' || c == '&' {
            if let Some(s) = start.take() {
                out.push(&x[s..idx]);
            }
            out.push(&x[idx..idx + c.len_utf8()]);
        } else if start.is_none() {
            start = Some(idx);
        }
    }
    if let Some(s) = start {
        out.push(&x[s..]);
    }
    out
}

fn format_page_range(mb_fmt: Option<PageRangeFormat>, delim: &str, t: &str) -> String {
    if t == "&" || t == "," {
        return t.to_string();
    }
    let range_parts: Vec<String> = if t.contains("\\-") {
        vec![t.replace("\\-", "-")]
    } else {
        t.split(['-', EN_DASH])
            .map(|p| p.trim().to_string())
            .collect()
    };
    let in_range = |pref: &str, xs: &[&str]| -> String {
        let joined = xs.join(delim);
        if pref.is_empty() {
            joined
        } else {
            format!("{pref}{joined}")
        }
    };
    let common_prefix_split = |a: &str, b: &str| -> Option<(String, String)> {
        let mut common_bytes = 0usize;
        for (ca, cb) in a.chars().zip(b.chars()) {
            if ca == cb {
                common_bytes += ca.len_utf8();
            } else {
                break;
            }
        }
        if common_bytes == 0 {
            None
        } else {
            Some((a[common_bytes..].to_string(), b[common_bytes..].to_string()))
        }
    };
    let minimal = |threshold: usize, pref: &str, x: &str, y: &str| -> String {
        if let Some((restx, resty)) = common_prefix_split(x, y)
            && restx.chars().count() == resty.chars().count()
        {
            let y_chars = y.chars().count();
            let resty_chars = resty.chars().count();
            if resty_chars < threshold && y_chars >= threshold {
                let tail: String = y.chars().skip(y_chars - threshold).collect();
                return in_range(pref, &[x, &tail]);
            }
            return in_range(pref, &[x, &resty]);
        }
        in_range(pref, &[x, y])
    };
    let changed_digits = |xs: &str, ys: &str| -> usize {
        let mut x_iter = xs.chars();
        let mut diff = 0usize;
        for yc in ys.chars() {
            let xc = x_iter.next().unwrap_or(' ');
            if xc != yc {
                diff += 1;
            }
        }
        diff
    };

    match range_parts.as_slice() {
        [] => String::new(),
        [w] => w.clone(),
        [w, v] => {
            let Some(fmt) = mb_fmt else {
                return in_range("", &[w, v]);
            };
            let w_prefix = w.trim_end_matches(|c: char| c.is_ascii_digit());
            let v_prefix = v.trim_end_matches(|c: char| c.is_ascii_digit());
            if w_prefix != v_prefix {
                return in_range("", &[w, v]);
            }
            let pref = w_prefix;
            let x = &w[w_prefix.len()..];
            let y = &v[v_prefix.len()..];
            let xlen = x.len();
            let ylen = y.len();
            let y_expanded = if ylen < xlen {
                format!("{}{y}", &x[..xlen - ylen])
            } else {
                y.to_string()
            };
            let second_last_is_zero = |s: &str| -> bool {
                let bytes = s.as_bytes();
                bytes.len() >= 2 && bytes[bytes.len() - 2] == b'0'
            };
            match fmt {
                PageRangeFormat::Chicago15 => {
                    if xlen < 3 || x.ends_with("00") {
                        in_range(pref, &[x, &y_expanded])
                    } else if second_last_is_zero(x) && second_last_is_zero(&y_expanded) {
                        minimal(1, pref, x, &y_expanded)
                    } else if xlen == 4 && changed_digits(x, &y_expanded) >= 3 {
                        in_range(pref, &[x, &y_expanded])
                    } else {
                        minimal(2, pref, x, &y_expanded)
                    }
                }
                PageRangeFormat::Chicago16 => {
                    if xlen < 3 || x.ends_with("00") {
                        in_range(pref, &[x, &y_expanded])
                    } else if second_last_is_zero(x) && second_last_is_zero(&y_expanded) {
                        minimal(1, pref, x, &y_expanded)
                    } else {
                        minimal(2, pref, x, &y_expanded)
                    }
                }
                PageRangeFormat::Expanded => {
                    let a = format!("{pref}{x}");
                    let b = format!("{pref}{y_expanded}");
                    in_range("", &[&a, &b])
                }
                PageRangeFormat::Minimal => minimal(1, pref, x, &y_expanded),
                PageRangeFormat::MinimalTwo => minimal(2, pref, x, &y_expanded),
            }
        }
        _ => t.to_string(),
    }
}

fn is_sep_punct(c: char) -> bool {
    matches!(c, ',' | ';' | '-' | EN_DASH)
}

fn split_nums<A>(s: &str) -> Vec<Val<A>> {
    let is_sep = |c: char| is_sep_punct(c) || c.is_whitespace();
    let mut groups: Vec<&str> = Vec::new();
    let mut chars = s.char_indices();
    if let Some((mut start, first)) = chars.next() {
        let mut cls = is_sep(first);
        for (idx, c) in chars {
            let c_cls = is_sep(c);
            if c_cls != cls {
                groups.push(&s[start..idx]);
                start = idx;
                cls = c_cls;
            }
        }
        groups.push(&s[start..]);
    }
    groups
        .into_iter()
        .map(|t| match read_as_int(t) {
            Some(i) => Val::Num(i),
            None => {
                if t == "-" {
                    Val::Text(EN_DASH.to_string())
                } else {
                    Val::Text(t.to_string())
                }
            }
        })
        .collect()
}

fn bind_date_parts(date: &DateParts) -> (Option<i32>, Option<i32>, Option<i32>) {
    match date.0.as_slice() {
        [y, m, d, ..] => (Some(*y), Some(*m), Some(*d)),
        [y, m] => (Some(*y), Some(*m), None),
        [y] => (Some(*y), None, None),
        [] => (None, None, None),
    }
}

fn format_sort_date<A: CiteprocOutput>(
    dp_specs: &[DP],
    (mbyr, mbmo, mbda): (Option<i32>, Option<i32>, Option<i32>),
) -> Output<A> {
    let mut s = String::new();
    if let Some(yr) = mbyr
        && dp_specs.iter().any(|d| d.name == DPName::Year)
    {
        s.push_str(&format!("{:04}", yr + 5000));
    }
    if let Some(mo) = mbmo
        && dp_specs.iter().any(|d| d.name == DPName::Month)
    {
        s.push_str(&format!("{mo:02}"));
    }
    if let Some(da) = mbda
        && dp_specs.iter().any(|d| d.name == DPName::Day)
    {
        s.push_str(&format!("{da:02}"));
    }
    Output::Literal(A::from_text(&s))
}

fn remove_first_prefix<A>(mut xs: Vec<Output<A>>) -> Vec<Output<A>> {
    if let Some(Output::Formatted(f, _)) = xs.first_mut() {
        f.prefix = None;
    }
    xs
}

fn remove_last_suffix<A>(mut xs: Vec<Output<A>>) -> Vec<Output<A>> {
    if let Some(Output::Formatted(f, _)) = xs.last_mut() {
        f.suffix = None;
    }
    xs
}

fn show_year_suffix(x: i32) -> String {
    if x < 27 {
        char::from_u32(('a' as u32) + (x - 1) as u32)
            .unwrap()
            .to_string()
    } else {
        let x2 = (x - 1) as u32;
        let c1 = char::from_u32(('a' as u32) - 1 + (x2 / 26)).unwrap();
        let c2 = char::from_u32(('a' as u32) + (x2 % 26)).unwrap();
        format!("{c1}{c2}")
    }
}

fn initialize(
    mblang: Option<&Lang>,
    make_initials: bool,
    use_hyphen: bool,
    initialize_with: &str,
    input: &str,
) -> String {
    enum Word {
        Initial(String),
        Full(String),
    }

    let mut ws: Vec<Word> = Vec::new();
    let mut cs: Vec<char> = Vec::new();
    for c in input.chars() {
        match c {
            '.' => {
                if !cs.is_empty() {
                    let s: String = cs.iter().collect();
                    ws.push(Word::Initial(s));
                    cs.clear();
                }
            }
            '-' => {
                if !cs.is_empty() {
                    let s: String = cs.iter().collect();
                    ws.push(Word::Full(s));
                    cs.clear();
                }
                cs.push('-');
            }
            ' ' => {
                if cs.len() == 1 {
                    ws.push(Word::Initial(cs[0].to_string()));
                    cs.clear();
                } else if cs.len() > 1 {
                    let s: String = cs.iter().collect();
                    ws.push(Word::Full(s));
                    cs.clear();
                }
            }
            _ => cs.push(c),
        }
    }
    if cs.len() == 1 {
        ws.push(Word::Initial(cs[0].to_string()));
    } else if cs.len() > 1 {
        let s: String = cs.iter().collect();
        ws.push(Word::Full(s));
    }

    let add_suffix = |t: &str| -> String {
        if t.is_empty() {
            String::new()
        } else {
            format!("{t}{initialize_with}")
        }
    };

    let to_initial = |t: &str| -> String {
        let mut chars = t.chars();
        match chars.next() {
            Some('-') => match chars.next() {
                Some(c) if c.is_uppercase() => {
                    let up = unicode::to_upper(mblang, &c.to_string());
                    if use_hyphen {
                        format!("-{up}")
                    } else {
                        up
                    }
                }
                _ => String::new(),
            },
            Some(c) if c.is_uppercase() => {
                let rest = chars.as_str();
                let mut rchars = rest.chars();
                if let Some(d) = rchars.next() {
                    let tail = rchars.as_str();
                    if d.is_uppercase()
                        && !tail.is_empty()
                        && tail.chars().all(char::is_lowercase)
                    {
                        return format!("{c}{}", d.to_lowercase());
                    }
                }
                c.to_string()
            }
            _ => t.to_string(),
        }
    };

    let mut out = String::new();
    for w in ws {
        match w {
            Word::Initial(t) => out.push_str(&add_suffix(&t)),
            Word::Full(t) => {
                if t.chars().all(char::is_lowercase) {
                    if ends_with_space(initialize_with) {
                        out.push_str(&t);
                        out.push(' ');
                    } else {
                        out.push(' ');
                        out.push_str(&t);
                        out.push(' ');
                    }
                } else if make_initials {
                    let init = to_initial(&t);
                    out.push_str(&add_suffix(&init));
                } else {
                    out.push_str(&t);
                    out.push(' ');
                }
            }
        }
    }

    out.replace(" -", "-")
        .trim_start_matches(' ')
        .trim_end_matches(' ')
        .to_string()
}

fn join_with_space<A: CiteprocOutput>(is_byz: bool, x: Output<A>, y: Output<A>) -> Output<A> {
    match (x, y) {
        (x, Output::NullOutput) | (Output::NullOutput, x) => x,
        (Output::Literal(lx), y) => {
            let txt = lx.to_text();
            let last_c = txt.chars().next_back();
            let delim = if matches!(
                last_c,
                Some('\u{2019}' | '\'' | '-' | EN_DASH | '\u{00A0}')
            ) {
                None
            } else if is_byz {
                Some(" ".to_string())
            } else {
                None
            };
            formatted(
                Formatting {
                    delimiter: delim,
                    ..Formatting::default()
                },
                vec![Output::Literal(lx), y],
            )
        }
        (Output::Formatted(f, xs), y) => {
            let delim = if f.suffix.as_deref().is_some_and(ends_with_space) {
                None
            } else {
                Some(" ".to_string())
            };
            formatted(
                Formatting {
                    delimiter: delim,
                    ..Formatting::default()
                },
                vec![formatted(f, xs), y],
            )
        }
        (Output::Linked(u, xs), y) => formatted(
            Formatting {
                delimiter: Some(" ".to_string()),
                ..Formatting::default()
            },
            vec![Output::Linked(u, xs), y],
        ),
        (Output::Tagged(_, inner), y) | (Output::InNote(inner), y) => {
            join_with_space(is_byz, *inner, y)
        }
    }
}

fn join_with_sep<A: CiteprocOutput>(sep: &str, x: Output<A>, y: Output<A>) -> Output<A> {
    match (x, y) {
        (x, Output::NullOutput) | (Output::NullOutput, x) => x,
        (x @ (Output::Literal(_) | Output::Formatted(..) | Output::Linked(..)), y) => formatted(
            Formatting {
                delimiter: Some(sep.to_string()),
                ..Formatting::default()
            },
            vec![x, y],
        ),
        (Output::Tagged(_, inner), y) | (Output::InNote(inner), y) => join_with_sep(sep, *inner, y),
    }
}

fn to_roman_numeral(mut x: i32) -> String {
    if !(0..4000).contains(&x) {
        return x.to_string();
    }
    const TABLE: &[(i32, &str)] = &[
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for &(val, sym) in TABLE {
        while x >= val {
            out.push_str(sym);
            x -= val;
        }
    }
    out
}

fn is_non_empty<A: CiteprocOutput>(v: &Val<A>) -> bool {
    match v {
        Val::Text(t) => !t.is_empty(),
        Val::Fancy(x) => *x != A::default(),
        Val::Names(ns) => !ns.is_empty(),
        Val::Date(d) => !(d.parts.is_empty() && d.season.is_none() && d.literal.is_none()),
        _ => true,
    }
}

fn citation_label<A>(r: &Reference<A>) -> Val<A> {
    let datepart = match r.variables.get(&Variable::new("issued")) {
        Some(Val::Date(d)) => match d.parts.first().and_then(|DateParts(ps)| ps.first()) {
            Some(&y) => format!("{:02}", y.rem_euclid(100)),
            None => String::new(),
        },
        _ => String::new(),
    };
    let namevars: Vec<&Variable> = r
        .variables
        .keys()
        .filter(|v| variable_type(v) == VariableType::Name)
        .collect();
    let get_names = |var: &Variable| -> String {
        match r.variables.get(var) {
            Some(Val::Names(ns)) => {
                let take_chars = match ns.len() {
                    1 => 4,
                    n if n >= 4 => 1,
                    _ => 2,
                };
                ns.iter()
                    .take(4)
                    .map(|n| {
                        n.family
                            .as_deref()
                            .unwrap_or("")
                            .chars()
                            .take(take_chars)
                            .collect::<String>()
                    })
                    .collect()
            }
            _ => String::new(),
        }
    };
    let author_var = Variable::new("author");
    let namepart = if namevars.contains(&&author_var) {
        get_names(&author_var)
    } else if let Some(&first) = namevars.first() {
        get_names(first)
    } else {
        "Xyz".to_string()
    };
    Val::Text(format!("{namepart}{datepart}"))
}

fn remove_double_spaces(s: &str) -> String {
    s.replace("  ", " ")
}

fn ends_with_space(s: &str) -> bool {
    s.chars().next_back().is_some_and(char::is_whitespace)
}

fn begins_with_space(s: &str) -> bool {
    s.chars().next().is_some_and(char::is_whitespace)
}
