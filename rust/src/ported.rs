//! Commands moved whole from the Python CLI. Each module's `run` gets the arguments, the command's
//! name first, and answers them, or says why it cannot (nothing written or printed yet): the
//! Python CLI then runs the command.

use std::process::ExitCode;

use crate::{confedit, extract, migrate, smallcmds, watch};

/// `Err`: the reason (`OCTAVO_RUST_WHY=1` prints it).
pub type Run = fn(&[String]) -> Result<ExitCode, String>;

/// The commands, by the name they are called with.
const COMMANDS: &[(&str, Run)] = &[
    ("ai", crate::ai::run),
    ("bib", crate::bibcmd::run),
    ("bundle", crate::bundle::run),
    ("config", confedit::run),
    ("csl", smallcmds::csl),
    ("data", crate::dataset::run),
    ("docs", smallcmds::docs),
    ("extract", extract::run),
    ("fmt", crate::rewrap::run),
    ("lock", crate::locks::run),
    ("migrate", migrate::run),
    ("outline", crate::paragraphs::run),
    ("priorwork", crate::priorwork::run),
    ("reference-docx", smallcmds::reference_docx),
    ("release", crate::release::run),
    ("review", crate::review::run),
    ("revise", crate::revise::run),
    ("selftest", crate::selftest::run),
    ("targets", smallcmds::targets),
    ("template", smallcmds::template),
    ("translation", crate::translation::run),
    ("values", crate::valuesdiff::run),
    ("watch", watch::run),
    ("writing", crate::writing_cmd::run),
];

pub fn find(args: &[String]) -> Option<Run> {
    let name = args.first()?;
    COMMANDS.iter().find(|(n, _)| n == name).map(|(_, run)| *run)
}
