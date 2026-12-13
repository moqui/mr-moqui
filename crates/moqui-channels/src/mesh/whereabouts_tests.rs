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

const NOW: i64 = 1_800_000_000_000;

#[test]
fn an_app_radio_is_told_a_real_change_at_most_once_in_ten_minutes() {
    let current = "Here: 192.168.7.2:8443";
    // never told anything: what it has now is its start
    assert_eq!(due(current, None, None, NOW, false), Due::Start);
    // an app linked before the mark, after a change this process saw: sent the new text
    assert_eq!(due(current, None, None, NOW, true), Due::Send);
    // told this already, however long ago
    assert_eq!(due(current, Some(current), Some(NOW - 1), NOW, false), Due::Nothing);
    assert_eq!(due(current, Some(current), None, NOW, false), Due::Nothing);
    // a change, learned over IP at linking or sent long enough ago: now
    assert_eq!(due(current, Some("Here: 10.0.0.4:8443"), None, NOW, false), Due::Send);
    assert_eq!(
        due(current, Some("Here: 10.0.0.4:8443"), Some(NOW - GAP_MS), NOW, false),
        Due::Send
    );
    // a change within ten minutes of the last send: later
    assert_eq!(
        due(current, Some("Here: 10.0.0.4:8443"), Some(NOW - GAP_MS + 1), NOW, false),
        Due::Wait
    );
}

#[test]
fn the_line_takes_the_whole_addresses_that_fit() {
    let addresses: Vec<String> = ["192.168.7.2:8443", "10.0.0.4:8443", "[fd00::1]:8443"]
        .iter()
        .map(|address| (*address).to_string())
        .collect();
    assert_eq!(
        line(&addresses, 160).as_deref(),
        Some("Here: 192.168.7.2:8443, 10.0.0.4:8443, [fd00::1]:8443")
    );
    // the limit ends it at an address, never inside one
    assert_eq!(
        line(&addresses, 40).as_deref(),
        Some("Here: 192.168.7.2:8443, 10.0.0.4:8443")
    );
    assert_eq!(line(&addresses, 10), None);
    assert_eq!(line(&[], 160), None);
}
