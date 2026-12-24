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

use super::*;

/// A name that starts with no failures, which most do.
fn fresh(names: &UnknownNames) -> u64 {
    (0..200)
        .map(|index| names.key(&format!("nobody{index}")))
        .find(|key| first(*key).count == 0)
        .expect("a name with no failures")
}

/// A name's guesses are let through, counted and locked as an account's are (`write_failed_increment`): one fewer after
/// each failure, none in the lock window, and one at a time once it ended.
#[test]
fn a_name_locks_past_the_failures_an_account_has_and_its_window_ends() {
    let names = UnknownNames::default();
    let key = fresh(&names);
    let places = policy::max_failures() + 1;
    for failed in 0..places {
        assert_eq!(names.left(key, 1_000), Some(places - failed));
        names.count(key, 1_000);
    }
    assert_eq!(names.left(key, 1_000), None, "locked");
    let window = policy::disable_minutes() * 60_000;
    names.count(key, window);
    assert_eq!(
        names.left(key, window + 999),
        None,
        "one more does not restart the window"
    );
    assert_eq!(names.left(key, window + 1_000), Some(-1));
    assert_eq!(names.key("Bob "), names.key("bob"), "one account, one name");
}

/// Memory stays bounded however many names are tried, and the ones tried last are kept.
#[test]
fn the_names_kept_are_bounded() {
    let names = UnknownNames::default();
    let key = fresh(&names);
    for name in 0..3 * HALF as u64 {
        names.count(name, 1_000);
        if name % 1_000 == 0 {
            names.count(key, 1_000);
        }
    }
    let kept = moqui_lib::sync::lock(&names.kept);
    assert!(kept.young.len() <= HALF && kept.old.len() <= HALF);
    assert!(kept.young.contains_key(&key) || kept.old.contains_key(&key));
}

/// Some names start as an account with failures from before does, the same at each look, and never past one lock.
#[test]
fn some_names_start_with_failures() {
    let most = policy::max_failures() + 1;
    let names = UnknownNames::default();
    let counts: Vec<i64> = (0..500)
        .map(|index| first(names.key(&format!("name{index}"))).count)
        .collect();
    assert!(counts.iter().all(|count| (0..=most).contains(count)));
    assert!(counts.iter().any(|count| *count > 0));
    assert!(counts.iter().filter(|count| **count == 0).count() > 250);
}
