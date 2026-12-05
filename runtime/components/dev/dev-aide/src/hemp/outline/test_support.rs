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

//! What the Screen Outlines' tests share: an outline built by the operations.

use super::ops::{add_element_text, add_field_text, add_section_text, new_outline_text, ElementInput};

pub(super) fn input(kind: &str, label: &str, shows: &str, response: &str) -> ElementInput {
    ElementInput {
        kind: Some(kind.into()),
        label: Some(label.into()),
        shows: Some(shows.into()),
        interaction: None,
        response: Some(response.into()),
    }
}

/// An outline of one section with a form element of two fields and a button whose response goes to Ship.
pub(super) fn pack() -> String {
    let text = new_outline_text("Pack");
    let text = add_section_text(&text, "s1aaa", "Shipment", "", None).unwrap();
    let text = add_element_text(
        &text,
        "s1aaa",
        None,
        "e1aaa",
        &input("form", "Packed quantities", "", ""),
    )
    .unwrap();
    let text = add_field_text(&text, "e1aaa", None, "f1aaa", "Quantity", "ShipmentItem.quantity").unwrap();
    let text = add_field_text(&text, "e1aaa", None, "f2aaa", "Package", "").unwrap();
    add_element_text(
        &text,
        "s1aaa",
        None,
        "e2aaa",
        &input("button", "Pack", "", "the Ship screen"),
    )
    .unwrap()
}
