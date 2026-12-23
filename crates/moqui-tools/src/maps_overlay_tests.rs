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

const AT_ONCE_NOW: Duration = Duration::ZERO;

#[test]
fn large_files_are_read_in_turns() {
    let turns = Turns::new();
    let first = turns.take("ann", AT_ONCE_NOW).expect("the first is read at once");
    assert!(
        turns.take("ann", AT_ONCE_NOW).is_none(),
        "a user's second waits for the first"
    );
    let second = turns
        .take("bob", AT_ONCE_NOW)
        .expect("another user's is read beside it");
    assert!(turns.take("cid", AT_ONCE_NOW).is_none(), "two at once");
    drop(second);
    assert!(turns.take("cid", AT_ONCE_NOW).is_some());
    drop(first);
    assert!(turns.take("ann", AT_ONCE_NOW).is_some());
    let state = lock(&turns.state);
    assert!(state.reading.is_empty() && state.waiting.is_empty());
}

#[test]
fn a_file_that_waits_is_read_when_a_turn_is_free() {
    let turns = Turns::new();
    let first = turns.take("ann", AT_ONCE_NOW).expect("the first is read at once");
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| turns.take("ann", Duration::from_secs(10)).is_some());
        while lock(&turns.state).waiting.is_empty() {
            std::thread::yield_now();
        }
        drop(first);
        assert!(waiting.join().expect("the reader ends"));
    });
}
