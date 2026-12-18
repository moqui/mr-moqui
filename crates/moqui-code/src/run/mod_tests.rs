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
fn a_turn_end_writes_its_run_state() {
    assert_eq!(end_status(TurnEnd::Completed, false), COMPLETED);
    assert_eq!(end_status(TurnEnd::Completed, true), INTERRUPTED);
    assert_eq!(end_status(TurnEnd::Failed, true), INTERRUPTED);
    assert_eq!(end_status(TurnEnd::Failed, false), FAILED);
    assert_eq!(end_status(TurnEnd::MaxTurns, false), FAILED);
    assert_eq!(end_status(TurnEnd::Interrupted, false), INTERRUPTED);
    assert_eq!(end_status(TurnEnd::UsageLimit, true), LIMITED);
}

#[test]
fn active_and_terminal_states_do_not_overlap() {
    for status in ACTIVE {
        assert!(!is_terminal(status), "{status}");
    }
    assert!(!is_active(QUEUED) && !is_terminal(QUEUED));
    assert!(!is_active(PREPARED) && !is_terminal(PREPARED));
    assert!(is_terminal(CANCELED));
}
