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

#[test]
fn a_flag_reads_as_attr_flag_does() {
    assert!(!flag(None, false) && flag(None, true) && flag(Some(""), true));
    assert!(flag(Some("true"), false) && !flag(Some("yes"), false));
    assert!(!flag(Some("false"), true) && flag(Some("yes"), true));
}

#[test]
fn each_default_under_the_old_answers_and_the_new() {
    // skip-form: inferred from no transition, an explicit value wins either way
    assert!(!skip_form(None, false, false) && skip_form(None, false, true));
    assert!(!skip_form(None, true, true) && skip_form(Some("true"), true, true));
    assert!(!skip_form(Some("false"), false, true));
    // header-dialog and server-search: unset flips to true
    assert!(!header_dialog(None, false) && header_dialog(None, true) && !header_dialog(Some("false"), true));
    assert!(!server_search(None, false) && server_search(None, true) && !server_search(Some("false"), true));
    // min-length: unset flips from 1 to 0, a written one stays
    assert_eq!((min_length(None, false), min_length(None, true)), (1, 0));
    assert_eq!((min_length(Some("2"), false), min_length(Some("2"), true)), (2, 2));
    assert_eq!(min_length(Some("0"), false), 0);
    // allow-empty: true in a find field only
    assert!(!allow_empty(None, true, false) && allow_empty(None, true, true) && !allow_empty(None, false, true));
    assert!(!allow_empty(Some("false"), true, true));
    // align: right for a number column
    assert_eq!(align(None, true, false), "");
    assert_eq!(align(None, true, true), "right");
    assert_eq!(align(None, false, true), "");
    assert_eq!(align(Some("left"), true, true), "left");
}

#[test]
fn a_number_display_has_a_currency_or_a_number_format() {
    assert!(is_number_format("#,##0.00") && is_number_format("0.0%") && is_number_format("0.###E0"));
    assert!(!is_number_format("yyyy-MM-dd") && !is_number_format("HH:mm:00") && !is_number_format(""));
    let form = MNode::parse_text(
        "form.xml",
        r##"<form-list name="L">
            <field name="amount"><default-field><display currency-unit-field="uom"/></default-field></field>
            <field name="qty"><default-field><display format="#,##0.###"/></default-field></field>
            <field name="day"><default-field><display format="yyyy-MM-dd"/></default-field></field>
            <field name="count"><default-field><text-line input-type="number" format="#,##0"/></default-field></field>
        </form-list>"##,
    )
    .unwrap();
    let numbers: Vec<bool> = form.children_named("field").iter().map(number_field).collect();
    assert_eq!(numbers, [true, true, false, false]);
}
