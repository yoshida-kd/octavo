//! How a command ends when it cannot be done: the reason in the user's words, and exit code 1.
//!
//! What is wrong with the settings comes with its own words (`config::refuse`); an old settings file
//! leaves a `hint`; anything else is a short reason (a file that cannot be read, a setting of the
//! wrong kind) given to `end` or `why`.

use std::process::ExitCode;

use crate::i18n::t;

thread_local! {
    static HINT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// What to tell the user in place of the reason, should the command be refused.
pub fn hint(text: String) {
    HINT.with_borrow_mut(|h| *h = Some(text));
}

/// The command word, for messages (the first argument that is not an option or its value).
fn command_word(args: &[String]) -> &str {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "-c" || a == "--config" {
            it.next();
        } else if !a.starts_with('-') {
            return a;
        }
    }
    ""
}

/// Why `command` could not be done, best words first. Takes what was kept for it.
pub fn why(command: &str, reason: &str) -> String {
    let said = crate::config::take_said();
    let hint = HINT.take();
    said.or(hint).unwrap_or_else(|| {
        t("`octavo {command}` could not be done: {why}", &[("command", command), ("why", reason)])
    })
}

/// End the command with its reason.
pub fn end(args: &[String], reason: &str) -> ExitCode {
    eprintln!("{}", why(command_word(args), reason));
    ExitCode::from(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_command_is_named_whatever_comes_before_it() {
        assert_eq!(command_word(&v(&["-c", "octavo.toml", "build"])), "build");
        assert_eq!(command_word(&v(&["--config=x", "check"])), "check");
        assert_eq!(command_word(&v(&[])), "");
    }

    #[test]
    fn a_hint_is_said_once_in_place_of_the_reason() {
        hint("write the values out".into());
        assert_eq!(why("build", "config::load refused"), "write the values out");
        assert!(why("build", "no such file").contains("no such file"));
    }
}
