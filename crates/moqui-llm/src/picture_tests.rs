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

/// What is covered is what the outline redacts: the value and not the words around it, counted as a page counts, and
/// nothing once each is written as covered.
#[test]
fn the_spans_of_secrets_are_what_the_outline_redacts() {
    let keys = ["badgeNo".to_string()];
    let held = |text: &str| -> Vec<String> {
        let units: Vec<u16> = text.encode_utf16().collect();
        secret_spans(text, &keys)
            .into_iter()
            .map(|(from, to)| String::from_utf16(&units[from..to]).unwrap())
            .collect()
    };
    assert_eq!(held("Ship it today, please.\nToken economy\nPassword"), [""; 0]);
    assert_eq!(held("\u{1f600} a note\npassword=hunter2 and on"), ["hunter2"]);
    assert_eq!(held("badgeNo: 77 of\nx postgres://joe:pw@db/x"), ["77", "pw"]);
    assert_eq!(
        held("see sk-abcdefghijklmnopqrstuv1 there"),
        ["sk-abcdefghijklmnopqrstuv1"]
    );
    // a name over its value, and one whose value ends as the marker does
    assert_eq!(held("Access token:\n\nabc123\nCreated"), ["abc123"]);
    assert_eq!(held("token=d]").len(), 1);
    // a label with no colon, its value under it or in the next cell of its row
    assert_eq!(held("API key\nab12cd\nCreated\n2026-12-01"), ["ab12cd"]);
    assert_eq!(held("\u{1f600}\nToken | ab12cd | 7"), ["ab12cd"]);
    assert_eq!(held("Token\nCreated\nPassword\nnot set yet"), [""; 0]);
    for covered in [
        "password=[redacted] and on",
        "Access token:\n[redacted]\nCreated",
        "Token:[redacted]",
    ] {
        assert!(secret_spans(covered, &keys).is_empty(), "{covered}");
    }
}
