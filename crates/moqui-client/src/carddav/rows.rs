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

//! A card's flat map (as `moqui_lib::pim::vcard::parse` gives it) to Android's contact data rows and back
//! (plans/archive/Comms-Messaging2.md §4, `rows.rs`).
//!
//! A row is a JSON object with `mimetype` and Android's own `ContactsContract.Data` column names (`data1` to `data15`,
//! `is_primary`, and `group_sourceid` for a group membership), every value text, so the phone copies its keys into
//! `ContentValues` as they are:
//!
//! | Kind | `mimetype` | Columns |
//! |---|---|---|
//! | StructuredName | `vnd.android.cursor.item/name` | `data1` display name, `data2` given, `data3` family, `data4` prefix, `data5` middle, `data6` suffix |
//! | Nickname | `vnd.android.cursor.item/nickname` | `data1` name, `data2` `1` (default) |
//! | Phone | `vnd.android.cursor.item/phone_v2` | `data1` number, `data2` type, `data3` label (type `0`), `is_primary` |
//! | Email | `vnd.android.cursor.item/email_v2` | `data1` address, `data2` type, `data3` label (type `0`), `is_primary` |
//! | StructuredPostal | `vnd.android.cursor.item/postal-address_v2` | `data1` formatted, `data2` type, `data3` label, `data4` street (lines), `data5` PO box, `data7` city, `data8` region, `data9` postal code, `data10` country |
//! | Website | `vnd.android.cursor.item/website` | `data1` URL, `data2` `7` (other) |
//! | Organization | `vnd.android.cursor.item/organization` | `data1` company, `data2` `1` (work), `data4` title, `data5` department |
//! | Note | `vnd.android.cursor.item/note` | `data1` |
//! | Event | `vnd.android.cursor.item/contact_event` | `data1` the birthday (`yyyy-MM-dd` or `--MM-dd`), `data2` `3` (birthday) |
//! | GroupMembership | `vnd.android.cursor.item/group_membership` | `group_sourceid` the book's href (the provider finds the group by it; the phone puts it in the rows it reads too) |
//! | The card | [`CARD_MIMETYPE`] | `data1` the card's UID, kept so an upload keeps it |
//!
//! Phone types: `1` Home, `2` Mobile, `3` Work, `4` Fax, `5` Home Fax, `6` Pager, `7` Other, `12` Main, `0` any other
//! label; the card's preferred one (`* `) is `is_primary` `1`. The photo is not a row: the plan carries it apart
//! (`super::plan`).

use moqui_lib::object::{to_plain_string, Value, ValueMap};
use serde_json::{Map, Value as Json};

/// A data row: `mimetype` and Android's column names, every value text.
pub type Row = Map<String, Json>;

pub const NAME: &str = "vnd.android.cursor.item/name";
pub const NICKNAME: &str = "vnd.android.cursor.item/nickname";
pub const PHONE: &str = "vnd.android.cursor.item/phone_v2";
pub const EMAIL: &str = "vnd.android.cursor.item/email_v2";
pub const POSTAL: &str = "vnd.android.cursor.item/postal-address_v2";
pub const WEBSITE: &str = "vnd.android.cursor.item/website";
pub const ORGANIZATION: &str = "vnd.android.cursor.item/organization";
pub const NOTE: &str = "vnd.android.cursor.item/note";
pub const EVENT: &str = "vnd.android.cursor.item/contact_event";
pub const GROUP_MEMBERSHIP: &str = "vnd.android.cursor.item/group_membership";
/// The app's own row of a raw contact: the card's UID in `data1`. No contacts app shows it.
pub const CARD_MIMETYPE: &str = "vnd.android.cursor.item/vnd.org.moqui.card";

/// Phone's `TYPE`s by the card's label, lower case.
const PHONE_TYPES: [(&str, u32); 21] = [
    ("home", 1),
    ("mobile", 2),
    ("work", 3),
    ("fax", 4),
    ("home fax", 5),
    ("pager", 6),
    ("other", 7),
    ("callback", 8),
    ("car", 9),
    ("company main", 10),
    ("isdn", 11),
    ("main", 12),
    ("other fax", 13),
    ("radio", 14),
    ("telex", 15),
    ("tty", 16),
    ("work mobile", 17),
    ("work pager", 18),
    ("assistant", 19),
    ("mms", 20),
    ("work fax", 4),
];
const EMAIL_TYPES: [(&str, u32); 4] = [("home", 1), ("work", 2), ("other", 3), ("mobile", 4)];
const POSTAL_TYPES: [(&str, u32); 3] = [("home", 1), ("work", 2), ("other", 3)];
/// The type of a value with no label.
const TYPE_OTHER_PHONE: u32 = 7;
const TYPE_OTHER_EMAIL: u32 = 3;
const TYPE_OTHER_POSTAL: u32 = 3;

fn text(card: &ValueMap, key: &str) -> String {
    card.get(key)
        .map(to_plain_string)
        .map(|value| value.trim().to_string())
        .filter(|value| value != "null")
        .unwrap_or_default()
}

/// The numbered slots of a flat key (`phone` gives 1 for `phone1` and `phone1.label`), ascending.
fn slots(card: &ValueMap, prefix: &str) -> Vec<usize> {
    let mut numbers: Vec<usize> = card
        .keys()
        .filter_map(|key| key.strip_prefix(prefix))
        .filter_map(|rest| rest.split('.').next())
        .filter_map(|number| number.parse::<usize>().ok())
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

fn row(mimetype: &str, columns: &[(&str, String)]) -> Option<Row> {
    let mut row = Row::new();
    for (column, value) in columns {
        if !value.is_empty() {
            row.insert((*column).to_string(), Json::String(value.clone()));
        }
    }
    if row.is_empty() {
        return None;
    }
    row.insert("mimetype".to_string(), Json::String(mimetype.to_string()));
    Some(row)
}

/// A label's type among `types`, its custom label when it is none of them, and whether it is the preferred one.
fn typed(label: &str, types: &[(&str, u32)], other: u32) -> (u32, String, bool) {
    let primary = label.trim_start().starts_with('*');
    let label = label.trim_start_matches('*').trim();
    if label.is_empty() {
        return (other, String::new(), primary);
    }
    let lower = label.to_ascii_lowercase();
    match types.iter().find(|(name, _)| *name == lower) {
        Some((_, kind)) => (*kind, String::new(), primary),
        None => (0, label.to_string(), primary),
    }
}

/// A type's label (`0` its custom label), `* ` before it when it is the preferred one.
fn label_of(row: &Row, types: &[(&str, u32)]) -> String {
    let kind = column(row, "data2").parse::<u32>().unwrap_or(0);
    let label = if kind == 0 {
        column(row, "data3")
    } else {
        types
            .iter()
            .find(|(_, known)| *known == kind)
            .map(|(name, _)| title_case(name))
            .unwrap_or_default()
    };
    if column(row, "is_primary") == "1" {
        format!("* {label}")
    } else {
        label
    }
}

/// `home fax` as `Home Fax`; `tty`, `isdn` and `mms` upper case.
fn title_case(name: &str) -> String {
    name.split(' ')
        .map(|word| match word {
            "tty" | "isdn" | "mms" => word.to_ascii_uppercase(),
            _ => {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A column of a row as text.
pub fn column(row: &Row, name: &str) -> String {
    match row.get(name) {
        Some(Json::String(text)) => text.trim().to_string(),
        Some(Json::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// The data rows of a card read from the server, in the book at `book` (its group membership).
pub fn rows_of(card: &ValueMap, book: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let t = |key: &str| text(card, key);
    let mut display = t("fullName");
    if display.is_empty() {
        display = t("organizationName");
    }
    rows.extend(row(
        NAME,
        &[
            ("data1", display),
            ("data2", t("firstName")),
            ("data3", t("lastName")),
            ("data4", t("prefix")),
            ("data5", t("middleName")),
            ("data6", t("suffix")),
        ],
    ));
    if !t("nickname").is_empty() {
        rows.extend(row(NICKNAME, &[("data1", t("nickname")), ("data2", "1".into())]));
    }
    for slot in slots(card, "phone") {
        let number = t(&format!("phone{slot}"));
        if number.is_empty() {
            continue;
        }
        let (kind, label, primary) = typed(&t(&format!("phone{slot}.label")), &PHONE_TYPES, TYPE_OTHER_PHONE);
        rows.extend(row(
            PHONE,
            &[
                ("data1", number),
                ("data2", kind.to_string()),
                ("data3", label),
                ("is_primary", if primary { "1".into() } else { String::new() }),
            ],
        ));
    }
    for slot in slots(card, "email") {
        let address = t(&format!("email{slot}"));
        if address.is_empty() {
            continue;
        }
        let (kind, label, primary) = typed(&t(&format!("email{slot}.label")), &EMAIL_TYPES, TYPE_OTHER_EMAIL);
        rows.extend(row(
            EMAIL,
            &[
                ("data1", address),
                ("data2", kind.to_string()),
                ("data3", label),
                ("is_primary", if primary { "1".into() } else { String::new() }),
            ],
        ));
    }
    for slot in slots(card, "address") {
        let part = |name: &str| t(&format!("address{slot}.{name}"));
        let street = [part("street"), part("street2")]
            .into_iter()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let fields = [
            ("data1", part("formatted")),
            ("data4", street),
            ("data5", part("poBox")),
            ("data7", part("city")),
            ("data8", part("region")),
            ("data9", part("postalCode")),
            ("data10", part("country")),
        ];
        if fields.iter().all(|(_, value)| value.is_empty()) {
            continue;
        }
        let (kind, label, _) = typed(&part("label"), &POSTAL_TYPES, TYPE_OTHER_POSTAL);
        let mut columns = fields.to_vec();
        columns.push(("data2", kind.to_string()));
        columns.push(("data3", label));
        rows.extend(row(POSTAL, &columns));
    }
    for slot in slots(card, "website") {
        let url = t(&format!("website{slot}"));
        if !url.is_empty() {
            rows.extend(row(WEBSITE, &[("data1", url), ("data2", "7".into())]));
        }
    }
    let organization = [
        ("data1", t("organizationName")),
        ("data4", t("jobTitle")),
        ("data5", t("department")),
    ];
    if organization.iter().any(|(_, value)| !value.is_empty()) {
        let mut columns = organization.to_vec();
        columns.push(("data2", "1".into()));
        rows.extend(row(ORGANIZATION, &columns));
    }
    rows.extend(row(NOTE, &[("data1", t("notes"))]));
    if !t("birthday").is_empty() {
        rows.extend(row(EVENT, &[("data1", t("birthday")), ("data2", "3".into())]));
    }
    if !book.is_empty() {
        rows.extend(row(GROUP_MEMBERSHIP, &[("group_sourceid", book.to_string())]));
    }
    rows.extend(row(CARD_MIMETYPE, &[("data1", t("uid"))]));
    rows
}

/// The book a raw contact's rows put it in: its first group membership's `group_sourceid`.
pub fn book_of(rows: &[Row]) -> Option<String> {
    rows.iter()
        .filter(|row| column(row, "mimetype") == GROUP_MEMBERSHIP)
        .map(|row| column(row, "group_sourceid"))
        .find(|book| !book.is_empty())
}

/// The flat card map of a raw contact's data rows, for `vcard::write`: the reverse of [`rows_of`].
pub fn card_of(rows: &[Row]) -> ValueMap {
    let mut card = ValueMap::default();
    let mut put = |key: String, value: String| {
        let value = value.trim().to_string();
        if !value.is_empty() {
            card.insert(key, Value::String(value));
        }
    };
    let (mut phones, mut emails, mut addresses, mut websites) = (0, 0, 0, 0);
    let mut notes: Vec<String> = Vec::new();
    let mut nicknames: Vec<String> = Vec::new();
    let mut named = false;
    let mut display = String::new();
    let mut company = String::new();
    for row in rows {
        let c = |name: &str| column(row, name);
        match c("mimetype").as_str() {
            NAME if !named => {
                named = true;
                display = c("data1");
                put("firstName".into(), c("data2"));
                put("lastName".into(), c("data3"));
                put("prefix".into(), c("data4"));
                put("middleName".into(), c("data5"));
                put("suffix".into(), c("data6"));
            }
            NICKNAME => nicknames.push(c("data1")),
            PHONE if !c("data1").is_empty() => {
                phones += 1;
                put(format!("phone{phones}"), c("data1"));
                put(format!("phone{phones}.label"), label_of(row, &PHONE_TYPES));
            }
            EMAIL if !c("data1").is_empty() => {
                emails += 1;
                put(format!("email{emails}"), c("data1"));
                put(format!("email{emails}.label"), label_of(row, &EMAIL_TYPES));
            }
            POSTAL => {
                addresses += 1;
                let street = c("data4");
                let mut lines = street.lines().map(str::trim).filter(|line| !line.is_empty());
                put(
                    format!("address{addresses}.street"),
                    lines.next().unwrap_or_default().to_string(),
                );
                put(
                    format!("address{addresses}.street2"),
                    lines.collect::<Vec<_>>().join(", "),
                );
                put(format!("address{addresses}.poBox"), c("data5"));
                put(format!("address{addresses}.city"), c("data7"));
                put(format!("address{addresses}.region"), c("data8"));
                put(format!("address{addresses}.postalCode"), c("data9"));
                put(format!("address{addresses}.country"), c("data10"));
                put(format!("address{addresses}.formatted"), c("data1"));
                put(
                    format!("address{addresses}.label"),
                    label_of(row, &POSTAL_TYPES).trim_start_matches("* ").to_string(),
                );
            }
            WEBSITE if !c("data1").is_empty() => {
                websites += 1;
                put(format!("website{websites}"), c("data1"));
            }
            ORGANIZATION => {
                company = c("data1");
                put("organizationName".into(), c("data1"));
                put("jobTitle".into(), c("data4"));
                put("department".into(), c("data5"));
            }
            NOTE => notes.push(c("data1")),
            // the birthday; another event (an anniversary) the server does not keep
            EVENT if c("data2") == "3" => put("birthday".into(), c("data1")),
            CARD_MIMETYPE => put("uid".into(), c("data1")),
            _ => {}
        }
    }
    put("nickname".into(), nicknames.join(", "));
    put("notes".into(), notes.join("\n"));
    let has_person_name = ["firstName", "lastName", "middleName", "prefix", "suffix"]
        .iter()
        .any(|key| card.contains_key(*key));
    // a company alone, its name shown as the display name, is an organization card
    if has_person_name || display != company {
        let mut put = |key: String, value: String| {
            if !value.trim().is_empty() {
                card.insert(key, Value::String(value.trim().to_string()));
            }
        };
        put("fullName".into(), display);
    }
    card
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
