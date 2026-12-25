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

use super::{clipped, shown, shown_json};

/// Names in any script print as they are; a character that would drive the terminal prints escaped.
#[test]
fn names_print_as_they_are_and_controls_escaped() {
    for name in ["Bank of Zürich", "銀行", "بنك", "🔑 keys"] {
        assert_eq!(shown(name), name);
    }
    assert_eq!(shown("a\u{200F}b\u{061C}"), "a\\u{200f}b\\u{61c}");
    assert_eq!(shown("two\nlines\tand a bell\u{7}"), "two\\nlines\\tand a bell\\u{7}");
    assert_eq!(clipped("a long issuer name", 6), "a long");
}

/// An item's body prints as JSON that reads back as the same body.
#[test]
fn a_body_prints_as_json_that_reads_back() {
    let body = json!({ "name": "Zürich \u{85}", "notes": "one\ntwo" });
    let printed = shown_json(&body);
    assert!(printed.contains('\n') && !printed.contains('\u{85}'), "{printed}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&printed).unwrap(), body);
}
