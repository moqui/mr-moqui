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
fn run_states_have_t3_names() {
    assert_eq!(run_status("AgrCompleted"), "completed");
    assert_eq!(run_status("AgrRolledBack"), "rolled_back");
    assert_eq!(run_status("AgrInputRequired"), "waiting");
    assert_eq!(run_status("AgrWorking"), "running");
}

#[test]
fn a_long_result_is_cut_on_a_character() {
    let long = "é".repeat(RESULT_PREVIEW + 5);
    let short = cut(long);
    assert_eq!(short.chars().count(), RESULT_PREVIEW + 1);
    assert!(short.ends_with('…'));
    assert_eq!(cut("ok".into()), "ok");
}
