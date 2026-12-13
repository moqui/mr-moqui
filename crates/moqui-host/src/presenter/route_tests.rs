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

use serde_json::json;

use super::{ask_body, owned_by};

#[test]
fn a_session_is_worked_at_the_node_of_its_browser_only() {
    assert!(owned_by("node-a", "node-a"));
    assert!(!owned_by("node-a", "node-b"));
    // a row from before the owner was kept is any node's
    assert!(owned_by("", "node-b"));
}

#[test]
fn the_ask_names_the_owner_the_action_and_the_run() {
    assert_eq!(
        ask_body("node-a", "resume", "S1", Some("R1")),
        json!({"member": "node-a", "action": "resume", "session": "S1", "run": "R1"})
    );
    assert_eq!(ask_body("node-a", "next", "S1", None)["run"], json!(null));
}
