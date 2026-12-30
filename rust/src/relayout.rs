//! Typst's compile loop, starting from the last layout of the same document.
//!
//! Typst lays a document out again and again until what it says about itself (page numbers, references, counters) no
//! longer changes, and always starts from knowing nothing: a long handout took four rounds for one new word. Here the
//! first round is given the last layout to ask, so most edits settle in one or two. Whether it settled is Typst's own
//! check (`Constraint::validate`), so what comes out is a layout Typst itself would stop at. On an error, or if it does not
//! settle, the document is laid out as `typst::compile` does, which also gives the usual diagnostics.
//!
//! The loop follows `compile_impl` of typst 0.15.1 (Apache-2.0, the Typst authors; see THIRD-PARTY-PORTED.txt).

use comemo::Track;
use typst::World;
use typst::diag::{SourceResult, Warned};
use typst::engine::{Engine, Route, Sink, Traced};
use typst::foundations::{Output, StyleChain, Target, TargetElem};
use typst::introspection::Introspector;
use typst::utils::Protected;
use typst_layout::PagedDocument;

/// What came of it: a layout or its errors, or nothing, as something newer is waiting.
pub type Laid = Option<Warned<SourceResult<PagedDocument>>>;

/// As many rounds as Typst allows itself.
const ROUNDS: usize = 5;

/// `first` is shown each round's pages with the layout they asked for their numbers (which may still be the last ones);
/// `stop` is asked between the rounds whether something newer is waiting.
pub fn compile(
    world: &dyn World,
    last: Option<PagedDocument>,
    first: &dyn Fn(&PagedDocument, &PagedDocument),
    stop: &dyn Fn() -> bool,
) -> Laid {
    match last.map(|doc| settle(world, doc, first, stop)) {
        Some(Settled::Yes(doc, warnings)) => Some(Warned { output: Ok(doc), warnings }),
        Some(Settled::Stopped) => None,
        Some(Settled::No) | None => Some(typst::compile::<PagedDocument>(world)),
    }
}

enum Settled {
    Yes(PagedDocument, typst::ecow::EcoVec<typst::diag::SourceDiagnostic>),
    No,
    Stopped,
}

fn settle(
    world: &dyn World,
    last: PagedDocument,
    first: &dyn Fn(&PagedDocument, &PagedDocument),
    stop: &dyn Fn() -> bool,
) -> Settled {
    let mut stopped = false;
    let done = rounds(world, last, first, &mut || {
        stopped = stop();
        stopped
    });
    match done {
        _ if stopped => Settled::Stopped,
        Some((doc, warnings)) => Settled::Yes(doc, warnings),
        None => Settled::No,
    }
}

fn rounds(
    world: &dyn World,
    mut last: PagedDocument,
    first: &dyn Fn(&PagedDocument, &PagedDocument),
    stop: &mut dyn FnMut() -> bool,
) -> Option<(PagedDocument, typst::ecow::EcoVec<typst::diag::SourceDiagnostic>)> {
    let world = world.track();
    let library = world.library();
    let base = StyleChain::new(&library.styles);
    let target = TargetElem::target.set(Target::Paged).wrap();
    let styles = base.chain(&target);
    let traced = Traced::default();
    let mut sink = Sink::new();
    let main = world.source(world.main()).ok()?;
    let content =
        typst_eval::eval(world, library, traced.track(), sink.track_mut(), Route::default().track(), &main)
            .ok()?
            .content();
    for _ in 0..ROUNDS {
        let constraint = comemo::Constraint::new();
        let mut subsink = Sink::new();
        let doc = {
            let introspector: &dyn Introspector = last.introspector().as_ref();
            let mut engine = Engine {
                library,
                world,
                introspector: Protected::new(introspector.track_with(&constraint)),
                traced: traced.track(),
                sink: subsink.track_mut(),
                route: Route::default(),
            };
            PagedDocument::create(&mut engine, &content, styles).ok()?
        };
        let now: &dyn Introspector = doc.introspector().as_ref();
        let settled = constraint.validate(now);
        if settled {
            sink.extend_from_sink(subsink);
            if !sink.delayed().is_empty() {
                return None;
            }
            return Some((doc, sink.warnings()));
        }
        if subsink.delayed().is_empty() {
            first(&doc, &last);
        }
        if stop() {
            return None;
        }
        last = doc;
    }
    None
}
