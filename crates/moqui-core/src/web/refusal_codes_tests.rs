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
        "SQLITE_BUSY: database is locked",
        "The order is closed: ORDER_CLOSED",
        "ORDER_CLOSED: ",
        "Error: ",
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

/// A person has no use for the name of a script's error, but a program's fault keeps its own.
#[test]
fn a_thrown_line_loses_the_name_of_the_error() {
    for (text, words) in [
        ("Error: the file is empty", "the file is empty"),
        ("Error: Error: Give a reason", "Give a reason"),
        ("STEP_FAILED: Error: the file is empty", "the file is empty"),
        ("TypeError: x is not a function", "TypeError: x is not a function"),
        ("Error: TypeError: x is null", "TypeError: x is null"),
        ("Error: Error: ", "Error: Error: "),
        ("The step says Error: 5", "The step says Error: 5"),
        ("  by hand", "  by hand"),
    ] {
        assert_eq!(in_words(text), words, "{text}");
    }
}

/// A service that stops on another's error throws its text again.
#[test]
fn a_refusal_thrown_again_is_told_once() {
    for (text, words) in [
        ("Error: Give a reason\nError: Error: Give a reason", "Give a reason"),
        ("Give a reason\nError: Give a reason", "Give a reason"),
        ("Error: Give a reason\nGive a reason", "Give a reason"),
        (
            "LINE_OPEN: Close line 1\nError: LINE_OPEN: Close line 1",
            "Close line 1",
        ),
        // only the first line of a thrown text has the name in front
        (
            "Give a reason\nGive a date\nError: Give a reason\nGive a date\nTry again",
            "Give a reason\nGive a date\nTry again",
        ),
        // two rows of a list, a blank line and an indent
        ("Row: no price\nRow: no price", "Row: no price\nRow: no price"),
        ("Two are held:\n\n  A 1\n\n  B 2", "Two are held:\n\n  A 1\n\n  B 2"),
        ("Error: Give a reason\nError: Give a date", "Give a reason\nGive a date"),
        // the same words of two fields are two refusals, each of them told once
        (
            "Error: VALUE_INVALID[fromDate]: Write a date\nError: VALUE_INVALID[thruDate]: Write a date",
            "Write a date\nWrite a date",
        ),
        (
            "VALUE_INVALID[fromDate]: Write a date\nVALUE_INVALID[thruDate]: Write a date\n\
             Error: VALUE_INVALID[fromDate]: Write a date\nVALUE_INVALID[thruDate]: Write a date",
            "Write a date\nWrite a date",
        ),
        (
            "VALUE_INVALID[fromDate]: Write a date\nError: Write a date",
            "Write a date",
        ),
    ] {
        assert_eq!(in_words(text), words, "{text}");
    }
    let errors = ["Error: Give a reason", "Error: Error: Give a reason", "Give a date"].map(String::from);
    assert_eq!(errors_in_words(&errors), ["Give a reason", "Give a date"]);
}

/// A list of errors is looked over as one text is; a field's own message stays at its field.
#[test]
fn an_answer_with_a_list_of_errors_drops_the_items_that_say_nothing_new() {
    let list = |texts: &[&str]| Value::List(texts.iter().map(|text| Value::string(*text)).collect());
    let mut answer = Value::Map(moqui_lib::object::ValueMap::from_iter([
        (
            "errors".to_string(),
            list(&[
                "Error: STEP_FAILED: Give a reason",
                "Error: Error: Give a reason",
                "Row",
                "Row",
            ]),
        ),
        (
            "validationErrors".to_string(),
            Value::List(vec![Value::Map(moqui_lib::object::ValueMap::from_iter([(
                "message".to_string(),
                Value::string("Error: Give a reason"),
            )]))]),
        ),
    ]));
    Codes::default().of_answer(&mut answer);
    let Value::Map(answer) = answer else { unreachable!() };
    assert_eq!(answer["errors"], list(&["Give a reason", "Row", "Row"]));
    assert_eq!(answer["reasonCodes"], list(&["STEP_FAILED"]));
    let Value::List(fields) = &answer["validationErrors"] else {
        unreachable!()
    };
    let Value::Map(field) = &fields[0] else { unreachable!() };
    assert_eq!(field["message"], Value::string("Give a reason"));
}
