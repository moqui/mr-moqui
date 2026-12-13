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

use super::{BrowserCommand, BrowserSize};

#[test]
fn sizes_are_presets_or_bounded_custom_sizes() {
    assert_eq!(
        BrowserSize::parse("1920-tall"),
        Some(BrowserSize {
            width: 1080,
            height: 1920,
            scale: 2
        })
    );
    assert_eq!(
        BrowserSize::parse("390"),
        Some(BrowserSize {
            width: 844,
            height: 390,
            scale: 1
        })
    );
    assert_eq!(
        BrowserSize::parse("1280x720"),
        Some(BrowserSize {
            width: 1280,
            height: 720,
            scale: 1
        })
    );
    assert_eq!(
        BrowserSize::parse("1280x720x2"),
        Some(BrowserSize {
            width: 1280,
            height: 720,
            scale: 2
        })
    );
    for bad in ["4000x1000", "100x100", "1280x720x3", "1280", "wide", ""] {
        assert_eq!(BrowserSize::parse(bad), None, "{bad}");
    }
    let size = BrowserSize::parse("2560").unwrap();
    assert_eq!(BrowserSize::from_json(&size.to_json()), Some(size));
}

#[test]
fn commands_parse_and_round_trip_and_refuse_what_is_missing() {
    let cases = [
        json!({"action": "open", "url": "/qapps/system"}),
        json!({"action": "read", "max_chars": 4000}),
        json!({"action": "act", "ref": "e12", "kind": "type", "value": "west"}),
        json!({"action": "act", "ref": "e3", "kind": "click"}),
        json!({"action": "point", "ref": "e3", "label": "Total"}),
        json!({"action": "back"}),
        json!({"action": "find", "text": "Order 1001"}),
        json!({"action": "size", "size": "1024x768x1"}),
    ];
    for case in cases {
        let command = BrowserCommand::parse(&case).unwrap();
        assert_eq!(BrowserCommand::parse(&command.to_json()).unwrap(), command, "{case}");
    }
    assert!(
        BrowserCommand::parse(&json!({"action": "act", "ref": "e1", "kind": "type"}))
            .unwrap_err()
            .contains("value")
    );
    assert!(
        BrowserCommand::parse(&json!({"action": "act", "ref": "e1", "kind": "drag"}))
            .unwrap_err()
            .contains("kind")
    );
    assert!(BrowserCommand::parse(&json!({"action": "open"}))
        .unwrap_err()
        .contains("url"));
    assert!(BrowserCommand::parse(&json!({"action": "fly"}))
        .unwrap_err()
        .contains("unknown"));
    assert!(BrowserCommand::parse(&json!({"action": "size", "size": "9000x1"})).is_err());
    let checked =
        BrowserCommand::parse(&json!({"action": "act", "ref": "e1", "kind": "check", "value": true})).unwrap();
    assert_eq!(
        checked,
        BrowserCommand::Act {
            reference: "e1".into(),
            kind: "check".into(),
            value: Some("true".into())
        }
    );
    assert!(!BrowserCommand::Read { max_chars: None }.moves());
    assert!(BrowserCommand::Back.moves());
}
