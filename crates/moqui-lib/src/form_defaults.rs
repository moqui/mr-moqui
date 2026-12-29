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

//! The form attributes whose default Big-Reviews1 4.3 and 4.4 change (plans/archive/big-reviews1/Framework.md A1-1, A1-5 to
//! A1-7, A1-11): one rule for each, under the old answers and the new. The screen renderers read the same rules from
//! `formDefaults` in ScreenSupport.js, the Rust readers (core's options and server-static templates, the screen lint and
//! `moqui lint --report-defaults`) from here, and the browser's m-drop-down takes [`FORM_DEFAULTS_V2`] for what opening a
//! server search chooses (4.4).
//!
//! [`FORM_DEFAULTS_V2`] says which answers are in force: the new ones, since the sweep that wrote the old value on the
//! sites that must keep it ("How a default is changed safely", plans/archive/Big-Reviews1.md 4.3). `mr-xml-form.xsd` documents
//! each rule, and plans/Parity-Diffs.md each difference from Moqui Java.

use crate::node::MNode;

/// The new answers are in force. The browser client keeps a copy (`formDefaultsV2` in WebrootVue.qvt.js) that a
/// moqui-core test holds to this one.
pub const FORM_DEFAULTS_V2: bool = true;

/// A boolean attribute as every renderer reads one (ScreenSupport's `attrFlag`): unset or empty is `default`; with
/// default false only `true` holds, with default true anything but `false`.
#[must_use]
pub fn flag(written: Option<&str>, default: bool) -> bool {
    match written.filter(|text| !text.is_empty()) {
        None => default,
        Some(text) if default => text != "false",
        Some(text) => text == "true",
    }
}

/// `form-list@skip-form`: no row form. New: unset is true for a list with no `transition` (a row form there posts
/// nowhere); an explicit `false` still asks for one (A1-1). Old: unset is false.
#[must_use]
pub fn skip_form(written: Option<&str>, has_transition: bool, v2: bool) -> bool {
    flag(written, v2 && !has_transition)
}

/// `form-list@header-dialog`: the find fields in a dialog, not in the header row (A1-5). New: unset is true. It matters
/// only for a list with find widgets in its header fields.
#[must_use]
pub fn header_dialog(written: Option<&str>, v2: bool) -> bool {
    flag(written, v2)
}

/// `dynamic-options@server-search` (A1-7). New: unset is true.
#[must_use]
pub fn server_search(written: Option<&str>, v2: bool) -> bool {
    flag(written, v2)
}

/// `dynamic-options@min-length`, the term length a server search starts at (A1-7). New: unset is 0, so the options show
/// on opening; old 1. The renderers pass it as a number either way, since the browser's own default is 1.
#[must_use]
pub fn min_length(written: Option<&str>, v2: bool) -> u32 {
    written
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(if v2 { 0 } else { 1 })
}

/// `drop-down@allow-empty` (A1-6 step 2). New: unset is true in a find field (a `header-field`), where nearly every
/// list writes it; elsewhere false, as before.
#[must_use]
pub fn allow_empty(written: Option<&str>, find_field: bool, v2: bool) -> bool {
    flag(written, v2 && find_field)
}

/// `field@align` of a form-list column, for its head and its cells (A1-11). New: unset is `right` for a column whose
/// display is a number (`number_display`); old, and for any other column, unset is the left of the text.
#[must_use]
pub fn align(written: Option<&str>, number_display: bool, v2: bool) -> String {
    match written.filter(|text| !text.is_empty()) {
        Some(text) => text.to_string(),
        None if v2 && number_display => "right".to_string(),
        None => String::new(),
    }
}

/// A number pattern (`#,##0.00`, `0.0%`), not a date's (`yyyy-MM-dd`): a `#` or `0` and no letter but an exponent's `E`.
#[must_use]
pub fn is_number_format(format: &str) -> bool {
    format.contains(['#', '0']) && !format.chars().any(|ch| ch.is_ascii_alphabetic() && ch != 'E')
}

/// A `display` that shows a number: a currency amount, or a number format (A1-11). Inputs are left out: a number
/// `text-line` in a list is left-aligned by practice.
#[must_use]
pub fn number_display(widget: &MNode) -> bool {
    widget.has_name("display")
        && (widget
            .attribute("currency-unit-field")
            .is_some_and(|unit| !unit.is_empty())
            || widget
                .attribute("format")
                .is_some_and(|format| is_number_format(&format)))
}

/// A form-list field whose `default-field` shows a number ([`number_display`]): the column [`align`] puts right.
#[must_use]
pub fn number_field(field: &MNode) -> bool {
    field
        .first_named("default-field")
        .is_some_and(|sub| sub.child_iter().any(|widget| number_display(&widget)))
}

#[cfg(test)]
#[path = "form_defaults_tests.rs"]
mod tests;
