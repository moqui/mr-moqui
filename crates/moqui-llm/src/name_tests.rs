/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! The name rules, where the name applies, and the wake-word matcher.

use super::{addressed, clean, personal, DEFAULT_NAME};
use crate::prompt::Surface;

#[test]
fn a_name_is_a_few_words_of_letters() {
    assert_eq!(clean("Pip"), Ok("Pip".to_string()));
    assert_eq!(clean("  Mister \t Pip "), Ok("Mister Pip".to_string()));
    assert_eq!(clean("O'Neil"), Ok("O'Neil".to_string()));
    assert_eq!(clean("Jean-Luc"), Ok("Jean-Luc".to_string()));
    assert_eq!(clean("Dr. Pip"), Ok("Dr. Pip".to_string()));
    assert_eq!(clean("José"), Ok("José".to_string()));
    assert_eq!(
        clean("Jose\u{301}"),
        Ok("Jose\u{301}".to_string()),
        "a decomposed accent"
    );
    assert_eq!(clean("小助手"), Ok("小助手".to_string()));
    assert_eq!(
        clean("Hey Pip"),
        Ok("Hey Pip".to_string()),
        "a filler with a name is a name"
    );
}

#[test]
fn a_name_that_cannot_be_said_or_heard_is_refused() {
    for bad in [
        "",
        "   ",
        "Pipeline!!",
        "R2D2",
        "Pip the very helpful one",
        "-Pip",
        "hey",
        "OK",
        "um uh",
    ] {
        assert!(clean(bad).is_err(), "{bad:?} is not a name");
    }
    assert!(clean(&"a".repeat(33)).is_err(), "too long");
    assert!(clean(&"a".repeat(32)).is_ok());
    assert!(
        clean("Pip\nPop").is_ok_and(|name| name == "Pip Pop"),
        "a line break is a space"
    );
}

#[test]
fn the_name_is_the_users_only_for_assist_on_their_own_surfaces() {
    assert!(personal("assist", Surface::Drawer));
    assert!(personal("assist", Surface::Tui));
    for surface in [
        Surface::Chat,
        Surface::Presenter,
        Surface::A2a,
        Surface::Mcp,
        Surface::Job,
    ] {
        assert!(!personal("assist", surface), "{surface:?}");
    }
    assert!(!personal("bookkeeper", Surface::Drawer));
    assert_eq!(DEFAULT_NAME, "Assist");
}

#[test]
fn the_request_follows_the_name() {
    assert_eq!(addressed("Pip, open the orders", "Pip"), Some("open the orders"));
    assert_eq!(addressed("pip open the orders", "Pip"), Some("open the orders"));
    assert_eq!(
        addressed("Hey Pip: what's due today?", "Pip"),
        Some("what's due today?")
    );
    assert_eq!(addressed("Okay, hey, Pip. Show me Acme.", "Pip"), Some("Show me Acme."));
    assert_eq!(addressed("  PIP!  ", "Pip"), Some(""), "the name alone");
    assert_eq!(addressed("Pip", "Pip"), Some(""));
    assert_eq!(addressed("Pip… who called?", "Pip"), Some("who called?"));
    assert_eq!(addressed("Pip - who called?", "Pip"), Some("who called?"));
}

#[test]
fn speech_to_text_spellings_of_the_name_wake() {
    assert_eq!(
        addressed("Pipp, open the orders", "Pip"),
        Some("open the orders"),
        "a doubled last letter"
    );
    assert_eq!(addressed("Pip, hello", "Pipp"), Some("hello"));
    assert_eq!(addressed("Jose, hello", "José"), Some("hello"), "accents");
    assert_eq!(
        addressed("JOSÉ hello", "Jose\u{301}"),
        Some("hello"),
        "a decomposed name"
    );
    assert_eq!(
        addressed("Mister-Pip, hello", "Mister Pip"),
        Some("hello"),
        "words joined by a hyphen"
    );
    assert_eq!(addressed("mister pip hello", "Mister Pip"), Some("hello"));
    assert_eq!(
        addressed("Dr Pip, hello", "Dr. Pip"),
        Some("hello"),
        "a period in the name"
    );
    assert_eq!(
        addressed("Jarvus, lights", "Jarvis"),
        Some("lights"),
        "one letter changed in a long word"
    );
    assert_eq!(
        addressed("Jarvi, lights", "Jarvis"),
        Some("lights"),
        "one letter dropped"
    );
    assert_eq!(
        addressed("O’Neil, hello", "O'Neil"),
        Some("hello"),
        "the typographic apostrophe"
    );
}

#[test]
fn other_words_and_later_mentions_do_not_wake() {
    for heard in [
        "Pipeline review is done",
        "Pip's report is late",
        "Pip-line",
        "Pip2 go",
        "I will ask Pip later",
        "Pop, open the orders",
        "Tip: save often",
        "hey hey hey Pip",
        "",
        "hey",
    ] {
        assert_eq!(addressed(heard, "Pip"), None, "{heard:?}");
    }
    assert_eq!(addressed("Jarvus, lights", "Jarvis2"), None);
    assert_eq!(addressed("Jervus, lights", "Jarvis"), None, "two letters changed");
    assert_eq!(addressed("Mister, hello", "Mister Pip"), None, "only part of the name");
    assert_eq!(addressed("Pip, hello", ""), None, "no name");
}

#[test]
fn only_the_set_name_wakes_once_set() {
    assert_eq!(
        addressed("Assist, open the orders", DEFAULT_NAME),
        Some("open the orders")
    );
    assert_eq!(addressed("Assist, open the orders", "Pip"), None);
    assert_eq!(addressed("Assistance is on the way", DEFAULT_NAME), None);
}
