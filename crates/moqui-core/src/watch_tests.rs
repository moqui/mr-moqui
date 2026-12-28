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

//! Entity Watch at the tab's header; what a request registers is in `screen/tests/watch.rs`.

use super::*;

#[test]
fn a_tab_header_is_read_in_the_form_the_client_writes() {
    let full = Tab::parse("t-1a2b;10.0.0.5_a;apps/marble/Order/EditOrder;12").unwrap();
    assert_eq!((full.tab, full.member), ("t-1a2b", "10.0.0.5_a"));
    assert_eq!(full.part, Some(("apps/marble/Order/EditOrder", 12)));
    // a request that loads no part of the page: the tab alone
    for text in ["t-1a2b", "t-1a2b;", "t-1a2b;;", "t-1a2b;;;"] {
        assert_eq!(Tab::parse(text).unwrap().part, None, "{text}");
    }
    for text in [
        "",
        ";;s;1",
        "a b;;s;1",
        "t;m m;s;1",
        "t;;s",
        "t;;s;x",
        "t;;s;-1",
        "t;;s p;1",
        "t;;s;1;2",
        "t\n;;s;1",
    ] {
        assert_eq!(Tab::parse(text), None, "{text:?}");
    }
    assert!(!valid_tab(&"a".repeat(65)) && valid_tab(&"a".repeat(64)));
    assert!(!valid_scope(&"a".repeat(201)) && valid_scope(&"a".repeat(200)));
}

/// The word that one may start a chat with another, on which the other's user id is given, holds two minutes at most, and
/// ends when it cannot be asked again; the name stays.
#[test]
fn the_word_that_one_may_chat_ends_when_it_cannot_be_asked_again() {
    use std::time::Duration;
    let known = |other: &str| names::known("chat-ada", other).unwrap();
    for other in ["chat-bob", "chat-cy"] {
        names::put_person_for_test("chat-ada", other, other, true);
        assert!(known(other).may_chat);
    }
    names::age_for_test("chat-ada", "chat-bob", Duration::from_secs(121));
    assert!(!known("chat-bob").may_chat, "nobody asked");
    names::age_for_test("chat-ada", "chat-cy", Duration::from_secs(61));
    assert!(known("chat-cy").may_chat, "not asked again yet");
    // no context on this thread, so no answer comes
    names::ask_people("chat-ada", ["chat-cy"]);
    assert_eq!(
        (known("chat-cy").may_chat, known("chat-cy").name.as_str()),
        (false, "chat-cy")
    );
}

/// Who writes a block, or lifts one, has both ways forgotten; what was asked before that says nothing, and what is asked after
/// it is kept. Whoever keeps a copy sees that something was forgotten.
#[test]
fn a_forgotten_pair_is_not_told_by_an_older_answer() {
    use std::time::{Duration, Instant};
    let (one, other) = ("forget-ada", "forget-bob");
    for (viewer, named) in [(one, other), (other, one), (one, "forget-cy")] {
        names::put_person_for_test(viewer, named, named, true);
    }
    let known = names::known(one, other).unwrap();
    assert!(known.holds(Instant::now()) && !known.holds(Instant::now() + Duration::from_secs(120)));
    let (times, began) = (names::times_forgotten(), Instant::now());
    names::forget(other, one);
    assert_ne!(names::times_forgotten(), times);
    assert_eq!((names::known(one, other), names::known(other, one)), (None, None));
    assert!(names::known(one, "forget-cy").is_some());
    assert!(!names::answer_for_test(one, other, began) && !names::answer_for_test(other, one, began));
    assert_eq!(names::known(one, other), None);
    assert!(names::answer_for_test(
        one,
        other,
        Instant::now() + Duration::from_millis(1)
    ));
    assert!(names::known(one, other).unwrap().may_chat);
}
