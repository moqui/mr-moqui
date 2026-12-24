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

//! The messages of Entity Watch: what of a tab's is taken, and what one is told.

use super::*;

#[test]
fn a_tab_says_what_it_shows_in_the_form_the_client_writes() {
    let message = json!({
        "watch": "live", "tab": "t1", "visible": true, "scopes": [["apps/a", 3], ["b c", 1], ["d"], ["e", -1], ["f", 9]],
        "upTo": 9, "heard": 4
    });
    let (tab, live) = live_of(&message).unwrap();
    assert_eq!(
        (&*tab, live.visible, live.editing, live.up_to, live.heard),
        ("t1", true, false, 9, Some(4))
    );
    assert_eq!(live.scopes, [(Arc::from("apps/a"), 3), (Arc::from("f"), 9)]);
    let many: Vec<Json> = (0..100).map(|at| json!([format!("s{at}"), 1])).collect();
    let (_, live) = live_of(&json!({ "watch": "live", "tab": "t1", "scopes": many })).unwrap();
    assert_eq!((live.scopes.len(), live.heard), (MAX_SCOPES, None));
    for message in [
        json!({ "watch": "live", "scopes": [] }),
        json!({ "watch": "live", "tab": "t 1", "scopes": [] }),
        json!({ "watch": "live", "tab": "t1" }),
    ] {
        assert!(live_of(&message).is_none(), "{message}");
    }
}

#[test]
fn news_say_who_changed_a_record_and_not_what() {
    let change = |user: Option<&str>| {
        Arc::new(watch::Change {
            origin: watch::Origin {
                user: user.map(Arc::from),
                ..watch::Origin::default()
            },
            fields: vec![Arc::from("salary")],
        })
    };
    let focus = |user| watch::FocusChange {
        entity: Arc::from("test.Thing"),
        id: Arc::from("T1"),
        change: change(user),
    };
    let news = TabNews {
        user: Arc::from("ada"),
        tab: Arc::from("t1"),
        socket: 1,
        number: 2,
        scopes: vec![ScopeNews {
            scope: Arc::from("s1"),
            load: 5,
            changed: true,
            focus: vec![focus(Some("ada")), focus(Some("bob")), focus(None)],
            ..ScopeNews::default()
        }],
    };
    let text = news_text(&news);
    let told: Json = serde_json::from_str(&text).unwrap();
    let by: Vec<&str> = told["scopes"][0]["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|record| record["by"].as_str())
        .collect();
    assert_eq!(by, ["you", "user", "system"]);
    assert_eq!(
        (told["number"].as_u64(), told["scopes"][0]["load"].as_u64()),
        (Some(2), Some(5))
    );
    assert!(!text.contains("salary") && !text.contains("bob"), "{text}");
}
