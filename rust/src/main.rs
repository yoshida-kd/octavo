//! Octavo's command, in Rust.
//!
//! Octavo is moving from Python to one Rust binary. Until a command has been ported, this binary
//! hands it, unchanged, to the Python `octavo` (see `handoff`): the same arguments, the same
//! standard input and output, the same exit code. So the binary can replace `octavo` on PATH, or
//! in the editor extension, at any step of the move.

mod handoff;
mod i18n;
mod markdown;
mod prepare;
mod slidecuts;
mod typeset;

use std::process::ExitCode;

/// The version, the same as the Python package's (`octavo/__init__.py`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What this binary does itself; everything else is handed to the Python `octavo`.
#[derive(Debug, PartialEq, Eq)]
enum Native {
    Version,
    /// Typst kept running for the preview (`typeset.rs`); internal, not in `octavo --help`.
    TypstServer,
    TypstServerProbe,
    /// Markdown to Typst on standard input/output (`markdown/`); internal, for comparing with pandoc.
    Md2Typst,
    /// Markdown preprocessing on standard input/output (`prepare/`); internal.
    Prepare,
    /// `prepare --probe`: which version of the prepare / deck / slide-cuts requests it reads.
    PrepareProbe,
    /// A slide deck's Typst after pandoc (`prepare/deck.rs`); internal.
    Deck,
    /// Slides that run over split into continuation slides (`slidecuts.rs`); internal.
    SlideCuts,
    /// The font families Typst sees (`typst fonts`), for `octavo doctor`; internal.
    TypstFonts,
}

/// Which command the arguments ask for, if this binary has it. Options before the command are
/// left to the Python CLI (it knows which of them take a value).
fn native(args: &[String]) -> Option<Native> {
    match args.first().map(String::as_str) {
        Some("--version") if args.len() == 1 => Some(Native::Version),
        Some("typst-server") if args.len() == 1 => Some(Native::TypstServer),
        Some("typst-server") if args.len() == 2 && args[1] == "--probe" => Some(Native::TypstServerProbe),
        Some("md2typst") => Some(Native::Md2Typst),
        Some("prepare") if args.len() == 2 && args[1] == "--probe" => Some(Native::PrepareProbe),
        Some("prepare") => Some(Native::Prepare),
        Some("deck") => Some(Native::Deck),
        Some("slide-cuts") => Some(Native::SlideCuts),
        Some("typst-fonts") if args.len() == 1 => Some(Native::TypstFonts),
        _ => None,
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match native(&args) {
        Some(Native::Version) => {
            // The same line as the Python CLI's `--version` (the extension compares it)
            println!("octavo {VERSION}");
            ExitCode::SUCCESS
        }
        Some(Native::TypstServer) => typeset::serve(),
        Some(Native::TypstServerProbe) => {
            println!("{}", typeset::PROBE);
            ExitCode::SUCCESS
        }
        Some(Native::Md2Typst) => markdown::command(&args[1..]),
        Some(Native::PrepareProbe) => {
            println!("{}", prepare::PROBE);
            ExitCode::SUCCESS
        }
        Some(Native::Prepare) => prepare::preprocess::command(),
        Some(Native::Deck) => prepare::deck::command(),
        Some(Native::SlideCuts) => slidecuts::command(),
        Some(Native::TypstFonts) => typeset::list_fonts(),
        None => handoff::run(&args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_what_this_binary_has_is_answered_here() {
        assert_eq!(native(&v(&["--version"])), Some(Native::Version));
        assert_eq!(native(&v(&["--version", "x"])), None);
        assert_eq!(native(&v(&["build"])), None);
        assert_eq!(native(&v(&[])), None);
        assert_eq!(native(&v(&["typst-server"])), Some(Native::TypstServer));
        assert_eq!(native(&v(&["typst-server", "--probe"])), Some(Native::TypstServerProbe));
        assert_eq!(native(&v(&["prepare"])), Some(Native::Prepare));
        assert_eq!(native(&v(&["prepare", "--probe"])), Some(Native::PrepareProbe));
        assert_eq!(native(&v(&["deck"])), Some(Native::Deck));
        assert_eq!(native(&v(&["slide-cuts"])), Some(Native::SlideCuts));
        assert_eq!(native(&v(&["typst-fonts"])), Some(Native::TypstFonts));
    }
}
