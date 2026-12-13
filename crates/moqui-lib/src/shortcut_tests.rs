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

#[test]
fn a_shortcut_is_one_printable_character() {
    assert_eq!(parse("h"), Some('h'));
    assert_eq!(parse(" H "), Some('H'));
    assert_eq!(parse("!"), Some('!'));
    assert_eq!(parse("é"), Some('é'));
    for bad in ["", " ", "hh", "ctrl+s", "\t", "\u{7}"] {
        assert_eq!(parse(bad), None, "{bad:?}");
    }
}

#[test]
fn the_kept_keys_say_what_they_do() {
    assert!(reserved('?').is_some());
    assert!(reserved('g').is_some());
    assert!(reserved('j').is_some());
    assert_eq!(reserved('h'), None);
    assert_eq!(reserved('H'), None);
    let mut keys: Vec<char> = RESERVED.iter().map(|(key, _)| *key).collect();
    let count = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), count, "each key once");
}

#[test]
fn a_status_bars_shortcuts_are_status_and_key_pairs() {
    assert_eq!(
        pairs("OrderApproved:a, OrderCompleted: F ,:x, nokey"),
        vec![
            Some(("OrderApproved", "a")),
            Some(("OrderCompleted", " F ")),
            None,
            Some(("nokey", ""))
        ]
    );
    assert_eq!(pairs(" "), Vec::<Option<(&str, &str)>>::new());
}
