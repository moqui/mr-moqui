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

use super::{first_sight, switch_on};

#[test]
fn an_endpoint_switch_is_true_false_or_dev_and_nothing_else() {
    assert_eq!(switch_on("true", false), Some(true));
    assert_eq!(switch_on(" false ", true), Some(false));
    assert_eq!(switch_on("dev", true), Some(true));
    assert_eq!(switch_on("dev", false), Some(false));
    assert_eq!(switch_on("ture", true), None);
    assert_eq!(switch_on("", true), None);
}

/// A value that is no switch is logged the first time a path has it, and not on each request after (a route reads the
/// switch on each request, plans/archive/Runtime-Config.md §3.8).
#[test]
fn a_value_that_is_no_switch_is_seen_once() {
    assert!(first_sight("/first-sight-test", "ture"));
    assert!(!first_sight("/first-sight-test", "ture"));
    assert!(first_sight("/first-sight-test", "yes"));
    assert!(first_sight("/first-sight-other", "ture"));
    assert!(!first_sight("/first-sight-other", "ture"));
}
