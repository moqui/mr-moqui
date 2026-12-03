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

use super::*;

#[test]
fn a_posted_answer_reads_its_status_and_json() {
    let posted = Posted {
        status: 200,
        content_type: "application/json".to_string(),
        body: br#"{"outcomeList":[]}"#.to_vec(),
    };
    assert!(posted.ok());
    assert_eq!(posted.json(), json!({ "outcomeList": [] }));
    let refused = Posted {
        status: 403,
        content_type: String::new(),
        body: b"not json".to_vec(),
    };
    assert!(!refused.ok());
    assert_eq!(refused.json(), Value::Null);
}

#[test]
fn the_built_crate_says_so_and_its_entry_points_answer() {
    let state = state(None);
    assert_eq!(state["built"], true);
    assert_eq!(state["held"], false);
    let args = json!({});
    for answer in [
        role_request(None, &args),
        sync_set(Some("a"), &args),
        import(Some("a"), &args),
        lines(None, &args),
        threads(None, &args),
        thread(None, &args),
        send(Some("a"), &args),
        read(None, &args),
        delete(None, &args),
    ] {
        assert!(answer.is_ok(), "{answer:?}");
    }
}
