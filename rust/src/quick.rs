//! The pages in view after a few words were changed, in the time of one or two frames.
//!
//! What was evaluated for the last layout is kept. When only plain words of the manuscript changed, the same words are
//! changed there (no Markdown, no parsing, no evaluation), and only the part between two page breaks that holds them is
//! laid out, asking the last layout for page numbers, references and counters. The whole document follows once the
//! writer pauses (`preview.rs`), so nothing shown here has to last.
//!
//! Words that stand where they cannot be changed so (in a table, in what a template wraps in a `context`) are changed in
//! the Typst source instead, which is evaluated again: some 7 ms more.
//!
//! An element finds its numbers by its place among the others, and that depends on how many runs of pages came before:
//! empty pages in front stand for them. How many is found by laying the part out unedited until it looks as it does in the
//! whole (`Base::prepare`). A part that never does is not used, and neither are its pages that differ.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::num::NonZeroUsize;

use comemo::Track;
use typst::{Library, World};
use typst::diag::{FileResult, StrResult};
use typst::ecow::{EcoString, EcoVec};
use typst::engine::{Engine, Route, Sink, Traced};
use typst::foundations::{
    Bytes, Content, Datetime, Duration, Element, Label, NativeElement, Selector, SequenceElem, StyleChain, StyledElem, Target,
    TargetElem, Value,
};
use typst::introspection::{DocumentPosition, Introspector, Location, MetadataElem, Tag};
use typst::layout::{BlockBody, BlockElem, Frame, FrameItem, PagebreakElem};
use typst::model::{
    EmphElem, EnumElem, EnumItem, FigureElem, FootnoteBody, FootnoteElem, HeadingElem, LinkElem, ListElem, ListItem,
    Numbering, ParElem, StrongElem,
};
use typst::syntax::{FileId, LinkedNode, Side, Source, Span, SyntaxKind, VirtualPath};
use typst::text::{Font, FontBook, TextElem};
use typst::utils::{LazyHash, PicoStr, Protected, hash128};
use typst_layout::{Page, PagedDocument};

/// The main file's content, as `relayout` evaluates it (remembered by Typst when nothing changed).
fn evaluated(world: &dyn World) -> Option<Content> {
    let main = world.source(world.main()).ok()?;
    let mut sink = Sink::new();
    typst_eval::eval(
        world.track(),
        world.library(),
        Traced::default().track(),
        sink.track_mut(),
        Route::default().track(),
        &main,
    )
    .ok()
    .map(|m| m.content())
}

/// The headings that begin a page, as a template can have those of a level do: every one of the level (three at least)
/// stands at the same height of a page of its own. (Were it by chance, the part would not look as in the whole, or the
/// whole, which follows, puts it right.)
fn heads(last: &PagedDocument) -> HashSet<Span> {
    /// A heading, its page and its height there.
    type Stands = (Span, Option<(usize, f64)>);
    let intro = last.introspector();
    let mut levels: HashMap<usize, Vec<Stands>> = HashMap::new();
    for h in intro.query(&Selector::Elem(HeadingElem::ELEM, None)) {
        let Some(e) = h.to_packed::<HeadingElem>() else { continue };
        let at = h.location().and_then(|l| intro.position(l)).map(|p| (p.page.get(), p.point.y.to_pt()));
        levels.entry(e.resolve_level(StyleChain::default()).get()).or_default().push((h.span(), at));
    }
    let begin = |all: &[Stands]| {
        let mut pages = HashSet::new();
        let top = all[0].1.map_or(0.0, |(_, y)| y);
        all.len() > 2 && all.iter().all(|(_, at)| at.is_some_and(|(page, y)| pages.insert(page) && (y - top).abs() < 0.1))
    };
    levels.into_values().filter(|all| begin(all)).flatten().map(|(span, _)| span).filter(|s| !s.is_detached()).collect()
}

/// A part between two page breaks (or headings that begin a page), and where it stands in the whole.
struct Part {
    content: Content,
    /// Runs of pages before it.
    before: usize,
    /// Its first page (from 0), and which of its pages look as they do in the whole.
    from: usize,
    good: Vec<bool>,
    /// What has a place in it, in order.
    placed: Vec<(Element, Location)>,
    /// Places it has in the whole that are others than those it finds by itself.
    to: HashMap<Location, Location>,
    /// Its headings, by place, and what they say.
    headings: HashMap<Location, u128>,
}

impl Part {
    fn count(&self) -> usize {
        self.good.iter().filter(|&&g| g).count()
    }
}

/// What the next words are changed in.
pub struct Base {
    content: Content,
    heads: HashSet<Span>,
    parts: HashMap<usize, Part>,
    /// Parts tried in vain.
    given: HashSet<usize>,
    /// Runs before each part, and how many of its pages were good, as it was before the last edit.
    stood: HashMap<usize, (usize, usize)>,
    /// Tries made for a part before someone was waiting: the best so far, and how many.
    begun: HashMap<usize, (Option<Part>, usize)>,
}

impl Base {
    /// After a whole layout.
    pub fn new(world: &dyn World, last: &PagedDocument) -> Option<Base> {
        Some(Base { content: evaluated(world)?, heads: heads(last), parts: HashMap::new(), given: HashSet::new(), stood: HashMap::new(), begun: HashMap::new() })
    }

    /// Look first where the parts stood before the last edit.
    pub fn stand_as(&mut self, before: Option<&Base>) {
        if let Some(b) = before {
            self.stood = b.stood.clone();
        }
    }

    /// Get the parts that make the pages `from..=to` (from 0) ready.
    /// `stop`: someone is waiting.
    pub fn prepare(
        &mut self,
        world: &dyn World,
        last: &PagedDocument,
        (from, to): (usize, usize),
        stop: &dyn Fn() -> bool,
    ) {
        let mut spans = HashSet::new();
        for page in last.pages().iter().take(to + 1).skip(from) {
            glyph_spans(&page.frame, &mut spans);
        }
        let mut wanted = Vec::new();
        parts_with(&self.content, &self.heads, &spans, &mut 0, &mut wanted);
        for n in wanted {
            if stop() {
                return;
            }
            if self.parts.contains_key(&n) || self.given.contains(&n) {
                continue;
            }
            let content = part(&self.content, &self.heads, n).unwrap_or_else(Content::empty);
            // where it stood before, if it did; else near the number of breaks before it (the first makes no run, most often)
            let (guess, enough) = self.stood.get(&n).copied().unwrap_or((n.saturating_sub(1), usize::MAX));
            let mut tries: Vec<usize> = (0..=n + 4).collect();
            tries.sort_by_key(|k| k.abs_diff(guess));
            let (mut best, done) = self.begun.remove(&n).unwrap_or_default();
            for (i, &before) in tries.iter().enumerate().skip(done) {
                if stop() {
                    self.begun.insert(n, (best, i));
                    return;
                }
                let Some(p) = place(world, last, &content, before) else { break };
                if p.count() > best.as_ref().map_or(0, Part::count) {
                    best = Some(p);
                }
                if best.as_ref().is_some_and(|b| b.count() >= b.good.len().min(enough)) {
                    break;
                }
            }
            match best {
                Some(p) => {
                    self.stood.insert(n, (p.before, p.count()));
                    self.parts.insert(n, p);
                }
                None => {
                    self.given.insert(n);
                }
            }
        }
    }

    /// The pages `from..=to` (from 0), with `old` changed to `new`. None if that cannot be told quickly: the
    /// words are not in the parts made ready, or stand there twice, or something on those pages has no number yet.
    pub fn pages(
        &self,
        world: &dyn World,
        last: &PagedDocument,
        (from, to): (usize, usize),
        old: &str,
        new: &str,
    ) -> Option<Vec<Page>> {
        let (part, content) = self.swapped(last, old, new).or_else(|| self.evaluated_again(world, old, new))?;
        let (made, said) = self.laid_out(world, last, part, content, (from, to))?;
        // the pages of other parts, whose heads may say what the heading did
        let others = if said.is_empty() { HashMap::new() } else { self.with_said(world, last, part, said, (from, to)) };
        let as_it_was = |i: usize| others.get(&i).or_else(|| last.pages().get(i)).cloned();
        let mut pages = Vec::new();
        for i in from..=to {
            let whole = last.pages().get(i);
            pages.push(match i.checked_sub(part.from) {
                // before the part: as it was
                None => as_it_was(i)?,
                Some(k) if k < made.len() => {
                    // (a page more than there were: numbered by those before it)
                    if !part.good.get(k).copied().unwrap_or(true) {
                        return None;
                    }
                    Page { number: whole.map_or(made[k].number, |w| w.number), ..made[k].clone() }
                }
                // after it: as it was, unless the part has a page more or less now
                Some(_) if made.len() == part.good.len() => as_it_was(i)?,
                Some(_) => return None,
            });
        }
        Some(pages)
    }

    /// The part that holds `old`, with `new` in its place.
    fn swapped(&self, last: &PagedDocument, old: &str, new: &str) -> Option<(&Part, Content)> {
        let mut found = None;
        let mut times = 0;
        for p in self.parts.values() {
            if let Some(c) = swap(&p.content, old, new, last, &mut times) {
                found = Some((p, c));
            }
        }
        found.filter(|_| times == 1)
    }

    /// The same by way of the Typst source: the one part that comes out another.
    fn evaluated_again(&self, world: &dyn World, old: &str, new: &str) -> Option<(&Part, Content)> {
        let source = reworded(world.source(world.main()).ok()?, old, new)?;
        let content = evaluated(&Reworded { world, source })?;
        let mut found = None;
        for (&n, p) in &self.parts {
            let now = part(&content, &self.heads, n)?;
            if hash128(&now) != hash128(&p.content) && found.replace((p, now)).is_some() {
                return None;
            }
        }
        found
    }

    /// `content`, which is `part` with other words, laid out; None if something in view has no place in the last layout.
    fn laid_out(&self, world: &dyn World, last: &PagedDocument, part: &Part, content: Content, (from, to): (usize, usize)) -> Option<(Vec<Page>, HashMap<Location, Content>)> {
        let view = |made: &[Page], moved: &Moved| {
            let mut seen = (from..=to).filter_map(|i| made.get(i.checked_sub(part.from)?));
            seen.all(|p| each(&p.frame, &|l| moved.page(l).is_some()))
        };
        let mut moved = Moved { last: last.introspector().as_ref(), to: part.to.clone(), said: HashMap::new() };
        // What holds the changed words has another fingerprint: tied to the place it had, and laid out again. What holds a
        // number that is right only then has its own in the round after.
        for _ in 0..4 {
            let made = lay_out(world, &moved, content.clone(), part.before)?;
            // the head of a page repeats a heading: it is to say what the heading says now
            let mut news = false;
            for mut h in headings(&made) {
                let Some(place) = h.location().map(|l| moved.at(l)) else { continue };
                h.set_location(place);
                let says = saying(&h);
                if part.headings.get(&place).is_some_and(|was| *was != says) && moved.said.get(&place).is_none_or(|was| saying(was) != says) {
                    moved.says(place, h);
                    news = true;
                }
            }
            if !news && view(&made, &moved) {
                return Some((made, moved.said));
            }
            let ties = ties(&part.placed, &placed(&made));
            if !news && ties.keys().all(|now| moved.to.contains_key(now)) {
                return None;
            }
            moved.to.extend(ties.into_iter().map(|(now, was)| (now, part.to.get(&was).copied().unwrap_or(was))));
        }
        None
    }
}

impl Base {
    /// The pages in view that parts other than `but` make, with the headings of `said`.
    fn with_said(&self, world: &dyn World, last: &PagedDocument, but: &Part, said: HashMap<Location, Content>, (from, to): (usize, usize)) -> HashMap<usize, Page> {
        let mut moved = Moved { last: last.introspector().as_ref(), to: HashMap::new(), said };
        let mut out = HashMap::new();
        for p in self.parts.values().filter(|p| !std::ptr::eq(*p, but) && p.from <= to && p.from + p.good.len() > from) {
            moved.to.clone_from(&p.to);
            let made = lay_out(world, &moved, p.content.clone(), p.before).filter(|made| made.len() == p.good.len());
            for (k, page) in made.into_iter().flatten().enumerate().filter(|(k, _)| p.good[*k]) {
                out.insert(p.from + k, page);
            }
        }
        // (numbered as in the whole)
        out.iter_mut().for_each(|(i, page)| page.number = last.pages().get(*i).map_or(page.number, |w| w.number));
        out
    }
}

/// The world with other words in the main file.
struct Reworded<'a> {
    world: &'a dyn World,
    source: Source,
}

impl World for Reworded<'_> {
    fn library(&self) -> &LazyHash<Library> {
        self.world.library()
    }
    fn book(&self) -> &LazyHash<FontBook> {
        self.world.book()
    }
    fn main(&self) -> FileId {
        self.world.main()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() { Ok(self.source.clone()) } else { self.world.source(id) }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.world.file(id)
    }
    fn font(&self, index: usize) -> Option<Font> {
        self.world.font(index)
    }
    fn today(&self, offset: Option<Duration>) -> Option<Datetime> {
        self.world.today(offset)
    }
}

/// `source` with `old` changed to `new` where it stands as text (not in code, a formula, a string or a comment): None if
/// that is not one place, or if `new` would not be text there.
fn reworded(mut source: Source, old: &str, new: &str) -> Option<Source> {
    let text = |source: &Source, from: usize, to: usize| {
        let root = LinkedNode::new(source.root());
        let mut at = from;
        while at < to {
            match root.leaf_at(at, Side::After) {
                Some(leaf) if matches!(leaf.kind(), SyntaxKind::Text | SyntaxKind::Space) && leaf.range().end > at => at = leaf.range().end,
                _ => return false,
            }
        }
        true
    };
    let mut places = source.text().match_indices(old).map(|(at, _)| at).filter(|&at| text(&source, at, at + old.len()));
    let at = places.next().filter(|_| places.next().is_none())?;
    drop(places);
    source.edit(at..at + old.len(), new);
    text(&source, at, at + new.len()).then_some(source)
}

/// What has a place on the pages, in order, but for paragraphs and lists.
fn placed(pages: &[Page]) -> Vec<(Element, Location)> {
    fn walk(frame: &Frame, out: &mut Vec<(Element, Location)>) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(g) => walk(&g.frame, out),
                FrameItem::Tag(Tag::Start(e, f)) if f.introspectable && !numberless(e) => out.extend(e.location().map(|l| (e.elem(), l))),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    pages.iter().for_each(|p| walk(&p.frame, &mut out));
    out
}

fn headings(pages: &[Page]) -> Vec<Content> {
    fn walk(frame: &Frame, out: &mut Vec<Content>) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(g) => walk(&g.frame, out),
                FrameItem::Tag(Tag::Start(e, f)) if f.introspectable && e.is::<HeadingElem>() => out.push(e.clone()),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    pages.iter().for_each(|p| walk(&p.frame, &mut out));
    out
}

fn saying(heading: &Content) -> u128 {
    heading.to_packed::<HeadingElem>().map_or(0, |h| hash128(&h.body))
}

/// The places that are new, each with the one it had: of the kinds of element of which as many have come as have gone,
/// taken in order.
fn ties(before: &[(Element, Location)], now: &[(Element, Location)]) -> HashMap<Location, Location> {
    let only = |these: &[(Element, Location)], those: &[(Element, Location)]| {
        let known: HashSet<Location> = those.iter().map(|x| x.1).collect();
        let mut out: HashMap<Element, Vec<Location>> = HashMap::new();
        for &(e, l) in these.iter().filter(|x| !known.contains(&x.1)) {
            out.entry(e).or_default().push(l);
        }
        out
    };
    let (gone, come) = (only(before, now), only(now, before));
    let mut to = HashMap::new();
    for (e, new) in come {
        if let Some(old) = gone.get(&e).filter(|old| old.len() == new.len()) {
            to.extend(new.into_iter().zip(old.iter().copied()));
        }
    }
    to
}

/// The last layout, for things that had another fingerprint in it.
struct Moved<'a> {
    last: &'a dyn Introspector,
    to: HashMap<Location, Location>,
    /// Headings with the words they have now, by the place they had.
    said: HashMap<Location, Content>,
}

impl Moved<'_> {
    fn at(&self, l: Location) -> Location {
        self.to.get(&l).copied().unwrap_or(l)
    }

    /// The heading at `place` is `h` now, and so says what a deck notes of it before it, for the head of the page
    /// (`#metadata([…]) <octavo-header-section>`).
    fn says(&mut self, place: Location, h: Content) {
        let was = self.last.query_first(&Selector::Location(place));
        let body = |h: &Content| h.to_packed::<HeadingElem>().map(|h| h.body.clone());
        if let (Some(was), Some(now), Some(label)) = (was.as_ref().and_then(body), body(&h), Label::new(PicoStr::intern("octavo-header-section"))) {
            let before = Selector::Before {
                selector: Selector::Label(label).into(),
                end: Selector::Location(place).into(),
                inclusive: false,
            };
            if let Some(mut noted) = self.last.query(&before).last().cloned()
                && let Some(l) = noted.location()
                && let Some(m) = noted.to_packed_mut::<MetadataElem>()
                && matches!(&m.value, Value::Content(c) if c.plain_text() == was.plain_text())
            {
                m.value = Value::Content(now);
                self.said.insert(l, noted);
            }
        }
        self.said.insert(place, h);
    }

    fn now(&self, c: Content) -> Content {
        c.location().and_then(|l| self.said.get(&l)).cloned().unwrap_or(c)
    }

    fn of(&self, s: &Selector) -> Selector {
        let all = |v: &EcoVec<Selector>| v.iter().map(|s| self.of(s)).collect();
        match s {
            Selector::Location(l) => Selector::Location(self.at(*l)),
            Selector::Or(v) => Selector::Or(all(v)),
            Selector::And(v) => Selector::And(all(v)),
            Selector::Before { selector, end, inclusive } => {
                Selector::Before { selector: self.of(selector).into(), end: self.of(end).into(), inclusive: *inclusive }
            }
            Selector::After { selector, start, inclusive } => {
                Selector::After { selector: self.of(selector).into(), start: self.of(start).into(), inclusive: *inclusive }
            }
            Selector::Within { selector, ancestor } => {
                Selector::Within { selector: self.of(selector).into(), ancestor: self.of(ancestor).into() }
            }
            Selector::Elem(..) | Selector::Label(_) | Selector::Regex(_) | Selector::Can(_) => s.clone(),
        }
    }
}

impl Introspector for Moved<'_> {
    fn query(&self, s: &Selector) -> EcoVec<Content> {
        let found = self.last.query(&self.of(s));
        if self.said.is_empty() { found } else { found.into_iter().map(|c| self.now(c)).collect() }
    }
    fn query_first(&self, s: &Selector) -> Option<Content> {
        self.last.query_first(&self.of(s)).map(|c| self.now(c))
    }
    fn query_unique(&self, s: &Selector) -> StrResult<Content> {
        self.last.query_unique(&self.of(s)).map(|c| self.now(c))
    }
    fn query_label(&self, label: Label) -> StrResult<&Content> {
        let found = self.last.query_label(label)?;
        Ok(found.location().and_then(|l| self.said.get(&l)).unwrap_or(found))
    }
    fn query_labelled(&self) -> EcoVec<Content> {
        self.last.query_labelled().into_iter().map(|c| self.now(c)).collect()
    }
    fn query_count_before(&self, s: &Selector, end: Location) -> usize {
        self.last.query_count_before(&self.of(s), self.at(end))
    }
    fn label_count(&self, label: Label) -> usize {
        self.last.label_count(label)
    }
    fn locator(&self, key: u128, base: Location) -> Option<Location> {
        self.last.locator(key, self.at(base))
    }
    fn pages(&self, l: Location) -> Option<NonZeroUsize> {
        self.last.pages(self.at(l))
    }
    fn page(&self, l: Location) -> Option<NonZeroUsize> {
        self.last.page(self.at(l))
    }
    fn position(&self, l: Location) -> Option<DocumentPosition> {
        self.last.position(self.at(l))
    }
    fn page_numbering(&self, l: Location) -> Option<&Numbering> {
        self.last.page_numbering(self.at(l))
    }
    fn page_supplement(&self, l: Location) -> Option<&Content> {
        self.last.page_supplement(self.at(l))
    }
    fn anchor(&self, l: Location) -> Option<&EcoString> {
        self.last.anchor(self.at(l))
    }
    fn document(&self, l: Location) -> Option<Location> {
        self.last.document(self.at(l))
    }
    fn path(&self, l: Location) -> Option<&VirtualPath> {
        self.last.path(self.at(l))
    }
}

/// Pages as a PDF for the viewer.
pub fn made_of(pages: &[Page]) -> Option<Vec<u8>> {
    let doc = PagedDocument::new(pages.iter().cloned().collect(), Default::default());
    let pdf = typst_pdf::pdf(&doc, &typst_pdf::PdfOptions { tagged: false, ..Default::default() }).ok()?;
    Some(loose(&pdf).unwrap_or(pdf))
}

/// The part laid out with `before` runs in front, and which pages of it look as in the whole.
fn place(world: &dyn World, last: &PagedDocument, content: &Content, before: usize) -> Option<Part> {
    let mut made = lay_out(world, last.introspector().as_ref(), content.clone(), before)?;
    // where what it holds was in the last layout. Things alike in every part, as what counts sections, are taken for the
    // first part's, so the most common place may be wrong: that where most pages look the same is right.
    let mut starts: HashMap<usize, usize> = HashMap::new();
    for (i, p) in made.iter().enumerate() {
        places(&p.frame, last, &mut |page| *starts.entry(page.wrapping_sub(i)).or_default() += 1);
    }
    let like = |made: &[Page], from: usize| -> Vec<bool> {
        made.iter().enumerate().map(|(i, p)| last.pages().get(from.wrapping_add(i)).is_some_and(|l| looks(&l.frame) == looks(&p.frame))).collect()
    };
    let same = |good: &[bool]| good.iter().filter(|&&g| g).count();
    let (from, mut good) = starts
        .into_iter()
        .map(|(from, times)| (from, times, like(&made, from)))
        .max_by_key(|(from, times, good)| (same(good), *times, *from))
        .map(|(from, _, good)| (from, good))?;
    // a part that goes on from a page before it takes that page's head and foot for its own: tied to those of the page
    // where it stands, things of the same kinds in the same order
    let mut to = HashMap::new();
    if same(&good) < good.len() {
        for (i, p) in made.iter().enumerate() {
            let Some(l) = last.pages().get(from.wrapping_add(i)) else { continue };
            let (mine, its) = (placed(std::slice::from_ref(p)), placed(std::slice::from_ref(l)));
            if mine.iter().map(|x| x.0).eq(its.iter().map(|x| x.0)) {
                to.extend(mine.iter().zip(&its).filter(|(a, b)| a.1 != b.1).map(|(a, b)| (a.1, b.1)));
            }
        }
        let moved = Moved { last: last.introspector().as_ref(), to, said: HashMap::new() };
        let again = lay_out(world, &moved, content.clone(), before)?;
        let better = like(&again, from);
        to = moved.to;
        if same(&better) > same(&good) {
            (made, good) = (again, better);
        } else {
            to.clear();
        }
    }
    let headings = headings(&made).iter().filter_map(|h| h.location().map(|l| (to.get(&l).copied().unwrap_or(l), saying(h)))).collect();
    Some(Part { content: content.clone(), before, from, good, placed: placed(&made), to, headings })
}

/// The pages of one part, `before` empty runs put in front and taken off again.
fn lay_out(world: &dyn World, introspector: &dyn Introspector, part: Content, before: usize) -> Option<Vec<Page>> {
    let breaks = (0..before).map(|_| PagebreakElem::new().pack());
    let content = Content::sequence(breaks.chain([part]));
    let library = world.library();
    let base = StyleChain::new(&library.styles);
    let target = TargetElem::target.set(Target::Paged).wrap();
    let traced = Traced::default();
    let mut sink = Sink::new();
    let mut engine = Engine {
        library,
        world: world.track(),
        introspector: Protected::new(introspector.track()),
        traced: traced.track(),
        sink: sink.track_mut(),
        route: Route::default(),
    };
    let doc = typst_layout::layout_document(&mut engine, &content, base.chain(&target)).ok()?;
    if !sink.delayed().is_empty() {
        return None;
    }
    doc.pages().get(before..).map(<[Page]>::to_vec)
}

/// The content between the `n`th page break and the next, with the styles around it.
fn part(content: &Content, heads: &HashSet<Span>, n: usize) -> Option<Content> {
    fn cut(c: &Content, heads: &HashSet<Span>, seen: &mut usize, n: usize) -> Option<Content> {
        if let Some(s) = c.to_packed::<SequenceElem>() {
            let kids: Vec<_> = s.children.iter().filter_map(|c| cut(c, heads, seen, n)).collect();
            (!kids.is_empty()).then(|| SequenceElem::new(kids).pack().spanned(c.span()))
        } else if let Some(s) = c.to_packed::<StyledElem>() {
            let child = cut(&s.child, heads, seen, n)?;
            Some(StyledElem::new(child, s.styles.clone()).pack().spanned(c.span()))
        } else if c.is::<PagebreakElem>() {
            *seen += 1;
            None
        } else {
            if c.is::<HeadingElem>() && heads.contains(&c.span()) {
                *seen += 1;
            }
            (*seen == n).then(|| c.clone())
        }
    }
    cut(content, heads, &mut 0, n)
}

/// The numbers of the parts in which something comes from one of `spans`.
fn parts_with(c: &Content, heads: &HashSet<Span>, spans: &HashSet<Span>, seen: &mut usize, out: &mut Vec<usize>) {
    if let Some(s) = c.to_packed::<SequenceElem>() {
        s.children.iter().for_each(|c| parts_with(c, heads, spans, seen, out));
    } else if let Some(s) = c.to_packed::<StyledElem>() {
        parts_with(&s.child, heads, spans, seen, out);
    } else if c.is::<PagebreakElem>() {
        *seen += 1;
    } else {
        if c.is::<HeadingElem>() && heads.contains(&c.span()) {
            *seen += 1;
        }
        if out.contains(seen) {
            return;
        }
        let found = c.traverse(&mut |c: Content| {
            if spans.contains(&c.span()) { std::ops::ControlFlow::Break(()) } else { std::ops::ControlFlow::Continue(()) }
        });
        if found.is_break() {
            out.push(*seen);
        }
    }
}

fn glyph_spans(frame: &Frame, out: &mut HashSet<Span>) {
    for (_, item) in frame.items() {
        match item {
            FrameItem::Group(g) => glyph_spans(&g.frame, out),
            FrameItem::Text(t) => out.extend(t.glyphs.iter().map(|g| g.span.0).filter(|s| !s.is_detached())),
            _ => {}
        }
    }
}

/// The page (from 0) each thing in `frame` had in the last layout.
fn places(frame: &Frame, last: &PagedDocument, say: &mut impl FnMut(usize)) {
    for (_, item) in frame.items() {
        match item {
            FrameItem::Group(g) => places(&g.frame, last, say),
            FrameItem::Tag(Tag::Start(e, _)) => {
                if let Some(p) = e.location().and_then(|l| last.introspector().page(l)) {
                    say(p.get() - 1);
                }
            }
            _ => {}
        }
    }
}

/// A place in points, to compare: sums made in another order differ in their last digits.
fn place_of(x: f64, y: f64) -> (i64, i64) {
    ((x * 1e4).round() as i64, (y * 1e4).round() as i64)
}

/// A fingerprint of what is seen on a page: tags, and groups that only hold things together, are not.
fn looks(frame: &Frame) -> u128 {
    struct Seen<'a>(&'a Frame);
    impl Hash for Seen<'_> {
        fn hash<H: Hasher>(&self, h: &mut H) {
            self.0.size().hash(h);
            items(self.0, 0.0, 0.0, h);
        }
    }
    fn items<H: Hasher>(frame: &Frame, x: f64, y: f64, h: &mut H) {
        for (pos, item) in frame.items() {
            let (x, y) = (x + pos.x.to_pt(), y + pos.y.to_pt());
            let at = place_of(x, y);
            match item {
                FrameItem::Tag(_) => {}
                FrameItem::Group(g) if g.transform.is_identity() && g.clip.is_none() => items(&g.frame, x, y, h),
                FrameItem::Group(g) => {
                    at.hash(h);
                    g.transform.hash(h);
                    g.clip.hash(h);
                    Seen(&g.frame).hash(h);
                }
                item => {
                    at.hash(h);
                    item.hash(h);
                }
            }
        }
    }
    hash128(&Seen(frame))
}

/// `c`, a thing with a number, tied to its place in the last layout: Typst knows it by a fingerprint of all it holds, and
/// with other words in it would not find its number.
fn numbered(c: &Content, last: &PagedDocument, body: fn(&Content) -> Option<Content>) -> Option<Content> {
    let mine = hash128(&body(c)?);
    let all = last.introspector().query(&Selector::Elem(c.elem(), None));
    let mut same = all.iter().filter(|x| x.span() == c.span() && body(x).is_some_and(|b| hash128(&b) == mine));
    let place = same.next()?.location()?;
    if same.next().is_some() {
        return None;
    }
    let mut c = c.clone();
    c.set_location(place);
    Some(c)
}

/// Paragraphs and lists have a place but no number.
fn numberless(e: &Content) -> bool {
    e.is::<ParElem>() || e.is::<ListElem>() || e.is::<EnumElem>()
}

/// Has everything on the page that has a place one in the last layout too? (What holds the changed words may have none.)
pub fn known(frame: &Frame, last: &PagedDocument) -> bool {
    each(frame, &|l| last.introspector().page(l).is_some())
}

/// Is every place on the page `ok`, but for what has no number?
fn each(frame: &Frame, ok: &dyn Fn(Location) -> bool) -> bool {
    frame.items().all(|(_, item)| match item {
        FrameItem::Group(g) => each(&g.frame, ok),
        FrameItem::Tag(Tag::Start(e, f)) if f.introspectable => {
            numberless(e) || e.location().is_none_or(ok)
        }
        _ => true,
    })
}

/// `c` with the plain text `old` changed to `new`, None if it holds none; `times` counts where it was found.
fn swap(c: &Content, old: &str, new: &str, last: &PagedDocument, times: &mut usize) -> Option<Content> {
    // elements that hold one body
    macro_rules! body {
        ($($t:ty: $f:ident),*) => {$(
            if let Some(e) = c.to_packed::<$t>() {
                let changed = swap(&e.$f, old, new, last, times)?;
                let mut c = c.clone();
                c.to_packed_mut::<$t>()?.$f = changed;
                return Some(c);
            }
        )*};
    }
    if let Some(e) = c.to_packed::<TextElem>() {
        let found = e.text.matches(old).count();
        if found == 0 {
            return None;
        }
        *times += found;
        let mut c = c.clone();
        let e = c.to_packed_mut::<TextElem>()?;
        e.text = e.text.replacen(old, new, 1);
        return Some(c);
    }
    if let Some(s) = c.to_packed::<SequenceElem>() {
        let mut kids: Option<Vec<Content>> = None;
        for (i, k) in s.children.iter().enumerate() {
            if let Some(k) = swap(k, old, new, last, times) {
                kids.get_or_insert_with(|| s.children.clone())[i] = k;
            }
        }
        let kids = kids?;
        let mut c = c.clone();
        c.to_packed_mut::<SequenceElem>()?.children = kids;
        return Some(c);
    }
    body!(StyledElem: child, ListItem: body, EnumItem: body, StrongElem: body, EmphElem: body, LinkElem: body);
    if let Some(e) = c.to_packed::<HeadingElem>() {
        // (the head of the page may have it too: `Base::laid_out`; the table of contents follows with the whole)
        let changed = swap(&e.body, old, new, last, times)?;
        let mut c = numbered(c, last, |c| Some(c.to_packed::<HeadingElem>()?.body.clone()))?;
        c.to_packed_mut::<HeadingElem>()?.body = changed;
        return Some(c);
    }
    if let Some(e) = c.to_packed::<FigureElem>() {
        let body = swap(&e.body, old, new, last, times);
        let caption = e.caption.as_option().clone().flatten().and_then(|mut said| {
            said.body = swap(&said.body, old, new, last, times)?;
            Some(said)
        });
        if body.is_none() && caption.is_none() {
            return None;
        }
        // figures of the same picture are told apart by their captions
        let mut c = numbered(c, last, |c| {
            let e = c.to_packed::<FigureElem>()?;
            let said = e.caption.as_option().iter().flatten().map(|said| said.body.clone());
            Some(Content::sequence(std::iter::once(e.body.clone()).chain(said)))
        })?;
        let e = c.to_packed_mut::<FigureElem>()?;
        if let Some(body) = body {
            e.body = body;
        }
        if caption.is_some() {
            e.caption.set(caption);
        }
        return Some(c);
    }
    if let Some(e) = c.to_packed::<FootnoteElem>() {
        let FootnoteBody::Content(b) = &e.body else { return None };
        let changed = swap(b, old, new, last, times)?;
        let mut c = numbered(c, last, |c| match &c.to_packed::<FootnoteElem>()?.body {
            FootnoteBody::Content(b) => Some(b.clone()),
            FootnoteBody::Reference(_) => None,
        })?;
        c.to_packed_mut::<FootnoteElem>()?.body = FootnoteBody::Content(changed);
        return Some(c);
    }
    if let Some(e) = c.to_packed::<BlockElem>() {
        let Some(Some(BlockBody::Content(b))) = e.body.as_option() else { return None };
        let changed = swap(b, old, new, last, times)?;
        let mut c = c.clone();
        c.to_packed_mut::<BlockElem>()?.body.set(Some(BlockBody::Content(changed)));
        return Some(c);
    }
    None
}

/// Text that means itself in Markdown and in Typst.
fn plain(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, ' ' | ',' | '.' | ';' | '(' | ')' | '?' | '%')
        || ('\u{3001}'..='\u{303f}').contains(&c) || ('\u{ff01}'..='\u{ff5e}').contains(&c) || matches!(c, '・' | 'ー')
}

/// How much of the words around an edit is taken along, to know the place.
const AROUND: usize = 40;

/// What was changed, with the plain words around it: `(before, after)`. None if anything but plain words in one line was,
/// or if those words stand elsewhere in the manuscript too.
pub fn changed(old: &str, new: &str) -> Option<(String, String)> {
    let mut start = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = old.as_bytes()[start..].iter().rev().zip(new.as_bytes()[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
        end -= 1;
    }
    let (was, now) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    if was == now || !was.chars().chain(now.chars()).all(plain) {
        return None;
    }
    let line = old[..start].rfind('\n').map_or(0, |i| i + 1);
    let left: usize = old[line..start].chars().rev().take(AROUND).take_while(|&c| plain(c)).map(char::len_utf8).sum();
    let right: usize = old[old.len() - end..].chars().take(AROUND).take_while(|&c| plain(c)).map(char::len_utf8).sum();
    let (l, r) = (&old[start - left..start], &old[old.len() - end..old.len() - end + right]);
    let (before, after) = (format!("{l}{was}{r}"), format!("{l}{now}{r}"));
    let (before, after) = (before.trim(), after.trim());
    let rest = &new[line..];
    let first = rest.split_whitespace().next().unwrap_or("");
    // two characters at least to know the place by; what would be typeset another way
    if before.chars().count() < 2 || after.is_empty()
        || ["..", "  "].iter().any(|s| after.contains(s) || before.contains(s))
        || (left == start - line && first.ends_with(['.', ')']) && !first.starts_with(|c: char| !c.is_ascii_alphanumeric() && c != '('))
        || rest.starts_with(' ') != old[line..].starts_with(' ')
        || old.matches(before).nth(1).is_some()
    {
        return None;
    }
    Some((before.to_string(), after.to_string()))
}

/// What the viewer was sent last, for the next to be sent as what differs from it.
pub struct Sent {
    pub seq: u64,
    from: usize,
    pdf: Vec<u8>,
    pages: Vec<Page>,
}

/// What to say of `pdf` (`pages`, the first being page `from`, from 0): whole, or as parts of the last one if the viewer
/// has that (`known`), with the band of each page that is to be drawn again, as fractions from its top.
pub fn news(sent: &mut Option<Sent>, known: u64, from: usize, pdf: Vec<u8>, pages: Vec<Page>) -> serde_json::Value {
    use serde_json::json;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let said = match sent.as_ref().filter(|s| known != 0 && s.seq == known) {
        Some(last) => {
            let (parts, fresh) = delta(&last.pdf, &pdf);
            let mut bands = serde_json::Map::new();
            for (k, page) in pages.iter().enumerate() {
                let i = from + k;
                let old = i.checked_sub(last.from).and_then(|k| last.pages.get(k));
                if let Some(b) = old.map_or(Some((0.0, 1.0)), |o| band(&o.frame, &page.frame)) {
                    bands.insert((i + 1).to_string(), json!([b.0, b.1]));
                }
            }
            json!({"seq": seq, "base": known, "size": pdf.len(), "parts": parts, "bands": bands, "packed": packed(&fresh)})
        }
        None => json!({"seq": seq, "size": pdf.len(), "packed": packed(&pdf)}),
    };
    *sent = Some(Sent { seq, from, pdf, pages });
    said
}

fn packed(data: &[u8]) -> String {
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    let _ = std::io::Write::write_all(&mut z, data);
    crate::preview::base64(&z.finish().unwrap_or_default())
}

/// The part of the page, from its top (0) to its bottom (1), where two layouts of it differ. None: nowhere.
fn band(old: &Frame, new: &Frame) -> Option<(f64, f64)> {
    let height = new.height().to_pt();
    if old.size() != new.size() {
        return Some((0.0, 1.0));
    }
    let (mut a, mut b) = (HashMap::new(), HashMap::new());
    drawn(old, 0.0, 0.0, &mut a);
    drawn(new, 0.0, 0.0, &mut b);
    let mut out: Option<(f64, f64)> = None;
    for (x, y) in [(&a, &b), (&b, &a)] {
        for (k, (n, at, item)) in x {
            if y.get(k).is_none_or(|o| o.0 != *n) {
                // (two points more: edges are smoothed)
                let (up, down) = reach(item);
                let (t, u) = out.unwrap_or((f64::MAX, f64::MIN));
                out = Some((t.min(at - up - 2.0), u.max(at + down + 2.0)));
            }
        }
    }
    out.map(|(t, b)| ((t / height).clamp(0.0, 1.0), (b / height).clamp(0.0, 1.0))).filter(|(t, b)| t < b)
}

type Drawn<'a> = HashMap<u128, (usize, f64, &'a FrameItem)>;

/// Each thing drawn, by its fingerprint and place: how often it is there, its height on the page in points, and the thing.
fn drawn<'a>(frame: &'a Frame, x: f64, y: f64, out: &mut Drawn<'a>) {
    for (pos, item) in frame.items() {
        let (x, y) = (x + pos.x.to_pt(), y + pos.y.to_pt());
        let of = match item {
            FrameItem::Tag(_) | FrameItem::Link(..) => continue,
            FrameItem::Group(g) if g.transform.is_identity() && g.clip.is_none() => {
                drawn(&g.frame, x, y, out);
                continue;
            }
            FrameItem::Text(t) => hash128(&(t.font.data().as_ptr() as usize, t.font.index(), &t.fill, &t.stroke, t.size, hash_glyphs(t))),
            item => hash128(item),
        };
        out.entry(hash128(&(of, place_of(x, y)))).or_insert((0, y, item)).0 += 1;
    }
}

/// How far a thing reaches up and down from its place (what is turned, scaled or cut: anywhere).
fn reach(item: &FrameItem) -> (f64, f64) {
    match item {
        FrameItem::Text(t) => {
            let b = t.bbox();
            let far = b.min.y.to_pt().abs().max(b.max.y.to_pt().abs());
            (far, far)
        }
        FrameItem::Shape(s, _) => {
            let b = s.bbox(true);
            (-b.min.y.to_pt(), b.max.y.to_pt())
        }
        FrameItem::Image(_, size, _) => (0.0, size.y.to_pt()),
        _ => (f64::MAX, f64::MAX),
    }
}

/// (not where in the source they come from: that is not seen)
fn hash_glyphs(t: &typst::text::TextItem) -> u128 {
    let g: Vec<_> = t.glyphs.iter().map(|g| (g.id, g.x_advance, g.x_offset, g.y_offset)).collect();
    hash128(&(g, &t.text))
}

/// How much is compared at once.
const BLOCK: usize = 48;

/// `next` as pieces `[from, length]` of `last` (from = -1: the next of the bytes returned beside them): the last text's blocks
/// are found again by a sum that rolls along the next one, as rsync does it.
fn delta(last: &[u8], next: &[u8]) -> (Vec<(i64, usize)>, Vec<u8>) {
    const BASE: u32 = 31;
    let top = (1..BLOCK).fold(1u32, |x, _| x.wrapping_mul(BASE));
    let sum = |b: &[u8]| b[..BLOCK].iter().fold(0u32, |h, &c| h.wrapping_mul(BASE).wrapping_add(u32::from(c)));
    let mut had: HashMap<u32, usize> = HashMap::with_capacity(last.len() / BLOCK + 1);
    for at in (0..(last.len() + 1).saturating_sub(BLOCK)).step_by(BLOCK) {
        had.insert(sum(&last[at..]), at);
    }
    let (mut parts, mut fresh) = (Vec::new(), Vec::new());
    let (mut sent, mut at) = (0, 0);
    let mut h = if next.len() >= BLOCK { sum(next) } else { 0 };
    while at + BLOCK <= next.len() {
        if let Some(&old) = had.get(&h) {
            let n = last[old..].iter().zip(&next[at..]).take_while(|(a, b)| a == b).count();
            if n >= BLOCK {
                let back = last[..old].iter().rev().zip(next[sent..at].iter().rev()).take_while(|(a, b)| a == b).count();
                if at - back > sent {
                    parts.push((-1, at - back - sent));
                    fresh.extend(&next[sent..at - back]);
                }
                parts.push(((old - back) as i64, n + back));
                at += n;
                sent = at;
                if at + BLOCK <= next.len() {
                    h = sum(&next[at..]);
                }
                continue;
            }
        }
        if at + BLOCK < next.len() {
            h = h.wrapping_sub(u32::from(next[at]).wrapping_mul(top)).wrapping_mul(BASE).wrapping_add(u32::from(next[at + BLOCK]));
        }
        at += 1;
    }
    if next.len() > sent {
        parts.push((-1, next.len() - sent));
        fresh.extend(&next[sent..]);
    }
    (parts, fresh)
}

/// A PDF with its streams not compressed: from one key to the next only a few bytes of it change then, also in the font,
/// which has a letter more; the viewer is sent those alone (`news`). `pdf` is as
/// krilla writes it: a table of objects at the end. None if it is not.
pub fn loose(pdf: &[u8]) -> Option<Vec<u8>> {
    let find = |from: usize, what: &[u8]| memmem(pdf.get(from..)?, what).map(|i| from + i);
    let last = pdf.windows(9).rposition(|w| w == b"startxref")?;
    let number = |b: &[u8]| std::str::from_utf8(b).ok()?.split_whitespace().next()?.parse::<usize>().ok();
    let table = number(&pdf[last + 9..])?;
    let trailer = find(table, b"trailer")?;
    let mut lines = std::str::from_utf8(pdf.get(table..trailer)?).ok()?.lines();
    if lines.next()? != "xref" {
        return None;
    }
    let count: usize = lines.next()?.strip_prefix("0 ")?.trim().parse().ok()?;
    let mut places: Vec<(usize, usize)> = Vec::new();
    for (n, l) in lines.take(count).enumerate() {
        if l.trim_end().ends_with('n') {
            places.push((number(l.as_bytes())?, n));
        }
    }
    places.sort_unstable();
    let mut out = pdf[..places.first()?.0].to_vec();
    let mut at = vec![0; count];
    for (k, &(from, n)) in places.iter().enumerate() {
        let object = &pdf[from..places.get(k + 1).map_or(table, |p| p.0)];
        at[n] = out.len();
        match inflated(object) {
            Some(o) => out.extend(o),
            None => out.extend(object),
        }
    }
    let table = out.len();
    out.extend(format!("xref\n0 {count}\n0000000000 65535 f \n").bytes());
    for place in &at[1..] {
        out.extend(format!("{place:010} 00000 {} \n", if *place == 0 { 'f' } else { 'n' }).bytes());
    }
    out.extend(&pdf[trailer..last]);
    out.extend(format!("startxref\n{table}\n%%EOF").bytes());
    Some(out)
}

fn memmem(text: &[u8], what: &[u8]) -> Option<usize> {
    text.windows(what.len()).position(|w| w == what)
}

/// An object whose stream is deflated, with the stream as it is.
fn inflated(object: &[u8]) -> Option<Vec<u8>> {
    let start = memmem(object, b">>\nstream\n")?;
    let head = std::str::from_utf8(&object[..start]).ok()?;
    let (_, after) = head.split_once("/Length ")?;
    let length: usize = after.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    if !head.contains("/Filter/FlateDecode") {
        return None;
    }
    let body = object.get(start + 10..start + 10 + length)?;
    let mut data = Vec::with_capacity(length * 3);
    std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(body), &mut data).ok()?;
    let head = head.replacen(&format!("/Length {length}"), &format!("/Length {}", data.len()), 1).replacen("/Filter/FlateDecode", "", 1);
    Some([head.as_bytes(), b">>\nstream\n", &data, &object[start + 10 + length..]].concat())
}

#[cfg(test)]
mod tests {
    use super::{changed, delta};

    #[test]
    fn what_differs_makes_the_next_again() {
        let big: Vec<u8> = (0..60000usize).map(|i| (i * i * 7 + (i >> 5)) as u8).collect();
        let grown = [&big[30000..], &[1, 2, 3], &big[..30000], &[9]].concat();
        for (last, next) in [(&big, &grown), (&grown, &big), (&big, &big), (&big, &vec![]), (&vec![], &big), (&big, &big[5..40].to_vec())] {
            let (parts, fresh) = delta(last, next);
            let (mut out, mut used) = (Vec::<u8>::new(), 0);
            for (from, n) in parts {
                if from < 0 {
                    out.extend(&fresh[used..used + n]);
                    used += n;
                } else {
                    out.extend(&last[from as usize..from as usize + n]);
                }
            }
            assert!(out == *next);
        }
        assert!(delta(&big, &grown).1.len() < 200);
    }

    #[test]
    fn only_plain_words_in_one_line() {
        let c = |a: &str, b: &str| changed(a, b).map(|(a, b)| format!("{a} -> {b}"));
        assert_eq!(c("# 題\n\n比べる手順を見る。\n", "# 題\n\n比べる短い手順を見る。\n").as_deref(),
                   Some("比べる手順を見る。 -> 比べる短い手順を見る。"));
        assert_eq!(c("a *b* the words here\n", "a *b* the good words here\n").as_deref(),
                   Some("the words here -> the good words here"));
        // taken away, and characters that share their first bytes
        assert_eq!(c("ああいう話\n", "ああう話\n").as_deref(), Some("ああいう話 -> ああう話"));
        assert_eq!(c("かきく\n", "かぎく\n").as_deref(), Some("かきく -> かぎく"));
        for (a, b) in [
            ("some words\n", "some *words\n"),
            ("some words\n", "some\nwords\n"),
            ("some words\n", "some words\n\nmore\n"),
            ("1 thing\n", "1. thing\n"),
            ("wait. now\n", "wait.. now\n"),
            ("a word\n\na word\n", "a word\n\na wordy\n"),
            ("[x](a b)\n", "[x]{a b)\n"),
            ("same\n", "same\n"),
        ] {
            assert_eq!(c(a, b), None, "{a:?} -> {b:?}");
        }
    }
}
