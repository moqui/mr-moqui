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

use super::with_issues;

#[test]
fn the_issues_replace_those_of_the_release_before_and_the_rest_stays() {
    let file = r#"{"components": ["tools"], "issues": [{"number": 1, "title": "Closed since"}]}"#;
    let answer = r#"[{"number": 9, "title": " Later "}, {"number": 3, "title": "Earlier"}, {"title": "No number"}]"#;
    let (text, count) = with_issues(file, answer).unwrap();
    assert_eq!(count, 2);
    let read: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(read["components"][0], "tools");
    assert_eq!(
        read["issues"],
        serde_json::json!([{"number": 3, "title": "Earlier"}, {"number": 9, "title": "Later"}])
    );
    assert!(with_issues(file, "not found").is_err());
}
