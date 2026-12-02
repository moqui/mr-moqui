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
