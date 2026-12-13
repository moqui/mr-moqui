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

//! A card to Android's data rows and back.

use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::pim::vcard;

use super::*;

const BOOK: &str = "/dav/addressbooks/joe/B1/";

const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:card-1\r\nFN:Dr. Ann B. Lee Jr.\r\nN:Lee;Ann;B.;Dr.;Jr.\r\n\
NICKNAME:Annie\r\nORG:Lee Widgets;Sales\r\nTITLE:CEO\r\nBDAY:1985-04-12\r\n\
TEL;TYPE=CELL,PREF:+1 801 555 0100\r\nTEL;TYPE=HOME,FAX:801 555 0101\r\nTEL;TYPE=PAGER:801 555 0102\r\n\
item1.TEL:801 555 0103\r\nitem1.X-ABLabel:Boat\r\n\
EMAIL;TYPE=INTERNET,WORK:ann@example.com\r\nEMAIL;TYPE=INTERNET,HOME,PREF:ann@home.example.com\r\n\
ADR;TYPE=HOME:;Apt 4;123 Main St;Salt Lake City;UT;84101;USA\r\nURL:https://ann.example.com\r\n\
NOTE:Met at the fair\r\nEND:VCARD\r\n";

fn of_mimetype<'a>(rows: &'a [Row], mimetype: &str) -> Vec<&'a Row> {
    rows.iter().filter(|row| column(row, "mimetype") == mimetype).collect()
}

fn text(card: &ValueMap, key: &str) -> String {
    card.get(key).map(to_plain_string).unwrap_or_default()
}

#[test]
fn a_card_becomes_androids_rows() {
    let card = vcard::parse(CARD).remove(0);
    let rows = rows_of(&card, BOOK);
    let name = of_mimetype(&rows, NAME)[0];
    assert_eq!(column(name, "data1"), "Dr. Ann B. Lee Jr.");
    assert_eq!(
        ["data2", "data3", "data4", "data5", "data6"].map(|c| column(name, c)),
        ["Ann", "Lee", "Dr.", "B.", "Jr."]
    );
    let phones = of_mimetype(&rows, PHONE);
    let phone = |index: usize| {
        (
            column(phones[index], "data1"),
            column(phones[index], "data2"),
            column(phones[index], "data3"),
            column(phones[index], "is_primary"),
        )
    };
    assert_eq!(phone(0), ("+1 801 555 0100".into(), "2".into(), "".into(), "1".into()));
    assert_eq!(phone(1).1, "5", "Home Fax");
    assert_eq!(phone(2).1, "6", "Pager");
    assert_eq!(
        (phone(3).1, phone(3).2),
        ("0".into(), "Boat".into()),
        "a label of its own"
    );
    let emails = of_mimetype(&rows, EMAIL);
    assert_eq!(column(emails[0], "data2"), "2");
    assert_eq!(column(emails[1], "data2"), "1");
    assert_eq!(column(emails[1], "is_primary"), "1");
    let postal = of_mimetype(&rows, POSTAL)[0];
    assert_eq!(column(postal, "data4"), "123 Main St\nApt 4");
    assert_eq!(
        ["data7", "data8", "data9", "data10", "data2"].map(|c| column(postal, c)),
        ["Salt Lake City", "UT", "84101", "USA", "1"]
    );
    let organization = of_mimetype(&rows, ORGANIZATION)[0];
    assert_eq!(
        ["data1", "data4", "data5"].map(|c| column(organization, c)),
        ["Lee Widgets", "CEO", "Sales"]
    );
    assert_eq!(column(of_mimetype(&rows, NICKNAME)[0], "data1"), "Annie");
    assert_eq!(
        column(of_mimetype(&rows, WEBSITE)[0], "data1"),
        "https://ann.example.com"
    );
    assert_eq!(column(of_mimetype(&rows, NOTE)[0], "data1"), "Met at the fair");
    let event = of_mimetype(&rows, EVENT)[0];
    assert_eq!(
        (column(event, "data1"), column(event, "data2")),
        ("1985-04-12".into(), "3".into())
    );
    assert_eq!(column(of_mimetype(&rows, GROUP_MEMBERSHIP)[0], "group_sourceid"), BOOK);
    assert_eq!(column(of_mimetype(&rows, CARD_MIMETYPE)[0], "data1"), "card-1");
    assert_eq!(book_of(&rows).as_deref(), Some(BOOK));
    assert!(rows.iter().all(|row| row.values().all(serde_json::Value::is_string)));
}

#[test]
fn rows_become_a_card_again() {
    let card = vcard::parse(CARD).remove(0);
    let back = card_of(&rows_of(&card, BOOK));
    for key in [
        "fullName",
        "firstName",
        "lastName",
        "middleName",
        "prefix",
        "suffix",
        "nickname",
        "organizationName",
        "department",
        "jobTitle",
        "birthday",
        "notes",
        "uid",
        "phone1",
        "phone1.label",
        "phone2.label",
        "phone4.label",
        "email2.label",
        "address1.street",
        "address1.street2",
        "address1.city",
        "address1.postalCode",
        "address1.label",
        "website1",
    ] {
        assert_eq!(text(&back, key), text(&card, key), "{key}");
    }
    // and writes as a vCard that reads back the same
    let written = vcard::write(&[Value::Map(back)], "3.0").unwrap();
    let again = vcard::parse(&written).remove(0);
    assert_eq!(text(&again, "phone1.label"), "* Mobile");
    assert_eq!(text(&again, "uid"), "card-1");
    // the preferred email is written first
    assert_eq!(text(&again, "email1"), "ann@home.example.com");
    assert_eq!(text(&again, "email1.label"), "* Home");
}

#[test]
fn a_contact_made_on_the_phone_and_a_company() {
    let rows: Vec<Row> = serde_json::from_value(serde_json::json!([
        {"mimetype": NAME, "data1": "Neo Anders", "data2": "Neo", "data3": "Anders"},
        {"mimetype": PHONE, "data1": "555-0100", "data2": "3", "is_primary": "1"},
        {"mimetype": PHONE, "data1": "555-0101", "data2": "0", "data3": "Lab"},
        {"mimetype": EMAIL, "data1": "neo@example.com", "data2": "4"},
        {"mimetype": EVENT, "data1": "--04-12", "data2": "3"},
        {"mimetype": EVENT, "data1": "2020-01-01", "data2": "1"},
        {"mimetype": GROUP_MEMBERSHIP, "group_sourceid": BOOK}
    ]))
    .unwrap();
    let card = card_of(&rows);
    assert_eq!(text(&card, "phone1.label"), "* Work");
    assert_eq!(text(&card, "phone2.label"), "Lab");
    assert_eq!(text(&card, "email1.label"), "Mobile");
    assert_eq!(
        text(&card, "birthday"),
        "--04-12",
        "the anniversary is not the birthday"
    );
    assert!(!card.contains_key("uid"));
    assert_eq!(book_of(&rows).as_deref(), Some(BOOK));
    // a company alone is an organization card
    let company: Vec<Row> = serde_json::from_value(serde_json::json!([
        {"mimetype": NAME, "data1": "Acme"},
        {"mimetype": ORGANIZATION, "data1": "Acme", "data2": "1"}
    ]))
    .unwrap();
    let written = vcard::write(&[Value::Map(card_of(&company))], "4.0").unwrap();
    assert!(written.contains("KIND:org"), "{written}");
}
