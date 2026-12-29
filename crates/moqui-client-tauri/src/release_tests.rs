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

const REPO: &str = "https://github.com/moqui/mr-moqui.git";

#[test]
fn the_status_names_a_newer_release_and_its_page() {
    let current = Version::new(0, 1, 0);
    let state = State {
        enabled: true,
        last_check_ms: 42,
        latest: Some("0.2.0".to_string()),
        notified: None,
    };
    let answer = status(&state, REPO, &current);
    assert_eq!(answer["current"], "0.1.0");
    assert_eq!(answer["latest"], "0.2.0");
    assert_eq!(answer["newer"], true);
    assert_eq!(answer["lastCheckMs"], 42);
    assert_eq!(answer["page"], "https://github.com/moqui/mr-moqui/releases/tag/v0.2.0");
}

#[test]
fn the_status_before_a_check_or_when_up_to_date_has_no_page() {
    let current = Version::new(0, 2, 0);
    let first = status(&State::default(), REPO, &current);
    assert_eq!(first["latest"], Value::Null);
    assert_eq!(first["lastCheckMs"], Value::Null, "never checked");
    assert_eq!(first["enabled"], true);
    let same = State {
        latest: Some("0.2.0".to_string()),
        last_check_ms: 1,
        enabled: false,
        ..State::default()
    };
    let answer = status(&same, REPO, &current);
    assert_eq!(answer["newer"], false);
    assert_eq!(answer["page"], Value::Null);
    assert_eq!(answer["enabled"], false);
}
