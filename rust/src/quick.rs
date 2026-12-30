//! The pages in view after a few words were changed, in the time of one or two frames.
//!
//! What was evaluated for the last layout is kept. When only plain words of the manuscript changed, the same words are
//! changed there (no Markdown, no parsing, no evaluation), and only the part between two page breaks that holds them is
//! laid out, asking the last layout for page numbers, references and counters. The whole document follows once the
//! writer pauses (`preview.rs`), so nothing shown here has to last.
//!
//! An element finds its numbers by its place among the others, and that depends on how many runs of pages came before:
//! empty pages in front stand for them. How many is found by laying the part out unedited until it looks as it does in the
//! whole (`Base::prepare`). A part that never does is not used, and neither are its pages that differ.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use comemo::Track;
use typst::World;
use typst::engine::{Engine, Route, Sink, Traced};
use typst::foundations::{Content, NativeElement, Selector, SequenceElem, StyleChain, StyledElem, Target, TargetElem};
use typst::introspection::{Introspector, Tag};
use typst::layout::{BlockBody, BlockElem, Frame, FrameItem, PagebreakElem};
use typst::model::{
    EmphElem, EnumElem, EnumItem, FigureElem, FootnoteBody, FootnoteElem, HeadingElem, LinkElem, ListElem, ListItem,
    ParElem, StrongElem,
};
use typst::syntax::Span;
use typst::text::TextElem;
use typst::utils::{Protected, hash128};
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
        let mut found = None;
        let mut times = 0;
        for p in self.parts.values() {
            if let Some(c) = swap(&p.content, old, new, last, &mut times) {
                found = Some((p, c));
            }
        }
        let (part, content) = found.filter(|_| times == 1)?;
        let made = lay_out(world, last, content, part.before)?;
        let mut pages = Vec::new();
        for i in from..=to {
            let whole = last.pages().get(i);
            pages.push(match i.checked_sub(part.from) {
                // before the part: as it was
                None => whole?.clone(),
                Some(k) if k < made.len() => {
                    // (a page more than there were: numbered by those before it)
                    if !part.good.get(k).copied().unwrap_or(true) || !known(&made[k].frame, last) {
                        return None;
                    }
                    Page { number: whole.map_or(made[k].number, |w| w.number), ..made[k].clone() }
                }
                // after it: as it was, unless the part has a page more or less now
                Some(_) if made.len() == part.good.len() => whole?.clone(),
                Some(_) => return None,
            });
        }
        Some(pages)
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
    let made = lay_out(world, last, content.clone(), before)?;
    // where most of what it holds was in the last layout (things alike in every part, as what counts sections, are
    // taken for the first part's)
    let mut starts: HashMap<usize, usize> = HashMap::new();
    for (i, p) in made.iter().enumerate() {
        places(&p.frame, last, &mut |page| *starts.entry(page.wrapping_sub(i)).or_default() += 1);
    }
    let from = starts.into_iter().max_by_key(|&(from, times)| (times, from))?.0;
    let good = made
        .iter()
        .enumerate()
        .map(|(i, p)| last.pages().get(from.wrapping_add(i)).is_some_and(|l| looks(&l.frame) == looks(&p.frame)))
        .collect();
    Some(Part { content: content.clone(), before, from, good })
}

/// The pages of one part, `before` empty runs put in front and taken off again.
fn lay_out(world: &dyn World, last: &PagedDocument, part: Content, before: usize) -> Option<Vec<Page>> {
    let breaks = (0..before).map(|_| PagebreakElem::new().pack());
    let content = Content::sequence(breaks.chain([part]));
    let library = world.library();
    let base = StyleChain::new(&library.styles);
    let target = TargetElem::target.set(Target::Paged).wrap();
    let traced = Traced::default();
    let mut sink = Sink::new();
    let introspector: &dyn Introspector = last.introspector().as_ref();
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

/// Does everything on the page that has a place have one in the last layout too? But paragraphs and lists, which hold the
/// changed words and have no number.
pub fn known(frame: &Frame, last: &PagedDocument) -> bool {
    frame.items().all(|(_, item)| match item {
        FrameItem::Group(g) => known(&g.frame, last),
        FrameItem::Tag(Tag::Start(e, f)) if f.introspectable => {
            e.is::<ParElem>() || e.is::<ListElem>() || e.is::<EnumElem>()
                || e.location().is_none_or(|l| last.introspector().page(l).is_some())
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
        // the table of contents and the head of the page have it too: the whole is needed
        if swap(&e.body, old, new, last, times).is_some() {
            *times += 1;
        }
        return None;
    }
    if let Some(e) = c.to_packed::<FigureElem>() {
        let changed = swap(&e.body, old, new, last, times)?;
        let mut c = numbered(c, last, |c| Some(c.to_packed::<FigureElem>()?.body.clone()))?;
        c.to_packed_mut::<FigureElem>()?.body = changed;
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
