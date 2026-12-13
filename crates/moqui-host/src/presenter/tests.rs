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

use moqui_llm::browser::BrowserError;
use serde_json::json;

use super::answer_of;
use super::services::{plain_remote_link, raised_part, readiness_of};

#[test]
fn a_worker_reply_is_the_tools_answer_or_its_refusal() {
    let answer = answer_of(&json!({"type": "reply", "ok": true, "text": "[e3] button \"Save\"",
        "url": "https://localhost:8443/qapps", "title": "Apps", "internal": true}))
    .unwrap();
    assert!(answer.internal);
    assert_eq!(answer.title, "Apps");
    assert_eq!(
        answer_of(&json!({"ok": false, "error": "refused", "message": "a password field"})),
        Err(BrowserError::Refused("a password field".into()))
    );
    assert_eq!(
        answer_of(&json!({"ok": false, "error": "notFound"})),
        Err(BrowserError::NoSession)
    );
    assert_eq!(
        answer_of(&json!({"ok": false, "error": "failed"})),
        Err(BrowserError::Failed("failed".into()))
    );
}

#[test]
fn the_readiness_warns_of_a_child_worker_in_production_and_of_no_worker() {
    assert_eq!(
        readiness_of(false, true, false, true, Some("no browser worker is connected")).0,
        "ready"
    );
    let (state, reason, _) = readiness_of(true, true, false, true, None);
    assert_eq!((state, reason), ("warning", Some("CHILD_WORKER")));
    assert_eq!(readiness_of(true, true, false, false, None).0, "ready");
    let (state, reason, _) = readiness_of(true, false, true, true, None);
    assert_eq!((state, reason), ("warning", Some("PLAIN_LINK")));
    let (state, reason, message) = readiness_of(true, false, false, true, Some("no browser worker is connected"));
    assert_eq!((state, reason), ("warning", Some("NO_WORKER")));
    assert!(message.contains("no browser worker is connected"));
    // full is busy, not a problem to fix
    assert_eq!(
        readiness_of(true, false, false, true, Some("every browser worker is full")).0,
        "ready"
    );
}

#[test]
fn a_worker_on_another_machine_is_a_plain_link() {
    assert!(!plain_remote_link(""));
    assert!(!plain_remote_link("ws://127.0.0.1:9300/, ws://localhost:9301"));
    assert!(!plain_remote_link("ws://[::1]:9300"));
    assert!(plain_remote_link("ws://127.0.0.1:9300,ws://10.0.0.5:9300"));
    assert!(plain_remote_link("ws://browsers.internal:9300/"));
}

#[test]
fn a_raised_cap_is_more_than_nothing_and_no_more_than_the_maximum() {
    assert_eq!(raised_part::<i64>("", "5000", "capTokens"), Ok(Some(5000)));
    assert_eq!(raised_part::<i64>("4000", "5000", "capTokens"), Ok(Some(4000)));
    assert!(raised_part::<i64>("6000", "5000", "capTokens").is_err());
    assert!(raised_part::<i64>("0", "5000", "capTokens").is_err());
    assert!(raised_part::<f64>("-1", "2.5", "capCost").is_err());
    assert_eq!(raised_part::<i64>("4000", "", "capTokens"), Ok(None));
}
