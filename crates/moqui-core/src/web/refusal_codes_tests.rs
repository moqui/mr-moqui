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

/// What the codes are told from: a word of a sentence, a currency, a stock keeping unit and a library's code stay.
#[test]
fn a_line_loses_its_code_and_a_sentence_stays_whole() {
    let off = |text: &str| {
        let mut codes = Codes::default();
        (codes.off(text), codes.0)
    };
    for (text, words, code) in [
        (
            "STATUS_FLOW_MISSING: Choose a flow",
            "Choose a flow",
            "STATUS_FLOW_MISSING",
        ),
        ("Error: Error: RECORD_UNAVAILABLE: Gone", "Gone", "RECORD_UNAVAILABLE"),
        ("OVERDUE: The end has passed", "The end has passed", "OVERDUE"),
        (
            "Error: SHORTAGE: Components are short: 2 of 5",
            "Components are short: 2 of 5",
            "SHORTAGE",
        ),
        ("VALUE_INVALID[consent]: Tick the box", "Tick the box", "VALUE_INVALID"),
        ("RUN_HELD: WO_12: a line is held", "WO_12: a line is held", "RUN_HELD"),
        ("LINE_REFUSED: Preis: 10 €", "Preis: 10 €", "LINE_REFUSED"),
    ] {
        assert_eq!(off(text), (words.to_string(), vec![code.to_string()]), "{text}");
    }
    for text in [
        "USD: there is no rate for today",
        "SKU: write one",
        "Error: the file is empty",
        "SQLITE_BUSY: database is locked",
        "The order is closed: ORDER_CLOSED",
        "ORDER_CLOSED: ",
        "",
    ] {
        assert_eq!(off(text), (text.to_string(), vec![]), "{text}");
    }
    assert_eq!(
        off("Error: LINE_OPEN: Close line 1\nSKU: write one\nLINE_OPEN: Close line 2\n  by hand"),
        (
            "Close line 1\nSKU: write one\nClose line 2\n  by hand".to_string(),
            vec!["LINE_OPEN".to_string()]
        )
    );
    // a refusal thrown again inside another
    assert_eq!(
        off("STEP_FAILED: Error: ORDER_CLOSED: The order is closed"),
        (
            "The order is closed".to_string(),
            vec!["STEP_FAILED".to_string(), "ORDER_CLOSED".to_string()]
        )
    );
}
