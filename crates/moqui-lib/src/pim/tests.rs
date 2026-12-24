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

//! vCard over exports of Google, Apple and Outlook (testdata/), and PHOTO both ways.

use crate::object::{to_plain_string, Value, ValueMap};

use super::{line, vcard};

fn sample(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/pim/testdata")
            .join(name),
    )
    .unwrap()
}

fn text(map: &ValueMap, key: &str) -> String {
    map.get(key).map(to_plain_string).unwrap_or_default()
}

#[test]
fn a_google_vcard_reads_into_the_import_fields() {
    let cards = vcard::parse(&sample("google.vcf"));
    assert_eq!(cards.len(), 2);
    let gina = &cards[0];
    assert_eq!(text(gina, "fullName"), "Gina Googler");
    assert_eq!(text(gina, "firstName"), "Gina");
    assert_eq!(text(gina, "middleName"), "Marie");
    assert_eq!(text(gina, "lastName"), "Googler");
    assert_eq!(text(gina, "prefix"), "Dr.");
    assert_eq!(text(gina, "suffix"), "PhD");
    assert_eq!(text(gina, "nickname"), "Gigi");
    assert_eq!(text(gina, "organizationName"), "Googler Widgets");
    assert_eq!(text(gina, "department"), "Research");
    assert_eq!(text(gina, "jobTitle"), "Chief Widget Officer");
    assert_eq!(text(gina, "birthday"), "1985-04-12");
    assert_eq!(text(gina, "email1"), "gina.home@example.com");
    assert_eq!(text(gina, "email1.label"), "Home");
    assert_eq!(text(gina, "email2"), "gina.googler@example.com");
    assert_eq!(text(gina, "email2.label"), "* Work");
    assert_eq!(text(gina, "phone1.label"), "Mobile");
    assert_eq!(text(gina, "phone2"), "(801) 555-8123");
    assert_eq!(text(gina, "phone2.label"), "Work");
    assert_eq!(text(gina, "phone3.label"), "Home Fax");
    assert_eq!(text(gina, "address1.street"), "123 Main St");
    assert_eq!(text(gina, "address1.street2"), "Building B, Apt 4");
    assert_eq!(text(gina, "address1.city"), "Salt Lake City");
    assert_eq!(text(gina, "address1.region"), "UT");
    assert_eq!(text(gina, "address1.postalCode"), "84101");
    assert_eq!(text(gina, "address1.country"), "United States");
    assert_eq!(text(gina, "address1.label"), "Home");
    assert_eq!(text(gina, "website1"), "https://gina.example.com");
    assert_eq!(text(gina, "notes"), "Met at the fair, 2024\nAsk about widgets");
    assert_eq!(text(gina, "groups"), "* myContacts, Friends, Work");
    assert_eq!(text(&cards[1], "birthday"), "--07-04");
}

#[test]
fn apple_labels_companies_and_groups() {
    let cards = vcard::parse(&sample("apple.vcf"));
    assert_eq!(cards.len(), 2, "the group card is not a contact");
    let johnny = &cards[0];
    assert_eq!(text(johnny, "email1.label"), "* Other");
    assert_eq!(text(johnny, "phone1"), "+1 (408) 555-0199");
    assert_eq!(text(johnny, "phone1.label"), "* iPhone");
    assert_eq!(text(johnny, "phone2.label"), "Work");
    assert_eq!(text(johnny, "address1.city"), "Cupertino");
    assert_eq!(text(johnny, "birthday"), "--06-15");
    assert_eq!(text(johnny, "organizationName"), "Apple Inc.");
    assert_eq!(text(johnny, "groups"), "Hiking Club");
    let acme = &cards[1];
    assert!(
        !acme.contains_key("fullName") && !acme.contains_key("firstName"),
        "{acme:?}"
    );
    assert_eq!(text(acme, "organizationName"), "Acme Rockets");
    assert_eq!(text(acme, "phone1.label"), "Main");
}

/// SEC-FIL-95: a card's grouped labels are read once, and a card keeps at most 10,000 properties, so a hostile card's
/// reading stays bounded.
#[test]
fn a_card_with_many_grouped_lines_reads_its_labels_and_stops_at_its_cap() {
    let mut body = String::from("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Many\r\nitem1.X-ABLabel:Desk\r\n");
    for index in 0..12_000 {
        body.push_str(&format!("item1.TEL:+1 555 {index:05}\r\n"));
    }
    body.push_str("END:VCARD\r\n");
    let cards = vcard::parse(&body);
    let card = &cards[0];
    assert_eq!(text(card, "phone1.label"), "Desk");
    assert_eq!(text(card, "phone9998"), "+1 555 09997");
    assert!(
        !card.contains_key("phone9999"),
        "past the cap: FN and the label are two of the 10,000"
    );
}

#[test]
fn outlook_21_quoted_printable_and_charsets() {
    let cards = vcard::parse(&sample("outlook21.vcf"));
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(text(card, "lastName"), "Müller");
    assert_eq!(text(card, "firstName"), "Jürgen");
    assert_eq!(text(card, "fullName"), "Jürgen Müller");
    assert_eq!(text(card, "phone1.label"), "Work");
    assert_eq!(text(card, "phone2.label"), "Mobile");
    assert_eq!(text(card, "address1.street"), "Hauptstraße 1");
    assert_eq!(text(card, "address1.street2"), "Hinterhaus");
    assert_eq!(text(card, "address1.country"), "Deutschland");
    assert_eq!(text(card, "address1.formatted"), "Hauptstraße 1\r\n10115 Berlin");
    assert_eq!(text(card, "email1.label"), "*");
    assert_eq!(text(card, "notes"), "Zeile eins\r\nZeile zwei");
}

#[test]
fn rfc_6350_cards_with_uris_lists_and_organizations() {
    let cards = vcard::parse(&sample("rfc6350.vcf"));
    let simon = &cards[0];
    assert_eq!(text(simon, "suffix"), "ing. jr M.Sc.");
    assert_eq!(text(simon, "birthday"), "--02-03");
    assert_eq!(text(simon, "phone1"), "+1 418 656 9254 ext. 102");
    assert_eq!(text(simon, "phone1.label"), "* Work");
    assert_eq!(text(simon, "phone2.label"), "Mobile");
    assert_eq!(text(simon, "address1.street2"), "Suite D2-630");
    let abc = &cards[1];
    assert_eq!(text(abc, "organizationName"), "ABC, Inc.");
    assert_eq!(text(abc, "department"), "North American Division, Marketing");
}

#[test]
fn vcards_write_as_the_mantle_export_does_and_read_back() {
    let export: Value = serde_json::from_str::<serde_json::Value>(
        r#"{"partyId": "100050", "isOrganization": false, "firstName": "Gina", "middleName": null, "lastName": "Googler",
        "personalTitle": null, "suffix": null, "nickname": null, "organizationName": "Googler Widgets", "jobTitle": "CWO",
        "birthDate": "1985-04-12", "comments": "Met at the fair, 2024", "name": "Gina Googler",
        "emails": [{"emailAddress": "gina.googler@example.com", "contactMechPurposeId": "EmailPrimary"}],
        "phones": [{"countryCode": "1", "areaCode": "801", "contactNumber": "555-8142", "contactMechPurposeId": "PhoneMobile"},
                   {"areaCode": "801", "contactNumber": "555-8123", "contactMechPurposeId": "PhoneWork"}],
        "addresses": [{"address1": "123 Main St", "address2": "Apt 4", "city": "Salt Lake City", "stateGeoCodeAlpha2": "UT",
                       "postalCode": "84101", "countryName": "United States", "contactMechPurposeId": "PostalHome"}],
        "websites": [{"webAddress": "https://gina.example.com"}], "groupNames": ["Friends", "Work, Play"], "isFavorite": true}"#,
    )
    .map(|json| crate::json::from_json(&json))
    .unwrap();
    let text4 = vcard::write(std::slice::from_ref(&export), "4.0").unwrap();
    // the lines Mantle's ContactBooks spec reads
    assert!(text4.starts_with("BEGIN:VCARD\r\nVERSION:4.0\r\n"), "{text4}");
    for line in [
        "UID:urn:moqui:mantle.party.Party:100050",
        "FN:Gina Googler",
        "N:Googler;Gina;;;",
        "EMAIL;TYPE=home;PREF=1:gina.googler@example.com",
        "TEL;TYPE=cell;PREF=1:+1 801 555-8142",
        "TEL;TYPE=work:801 555-8123",
        "ADR;TYPE=home:;Apt 4;123 Main St;Salt Lake City;UT;84101;United States",
        "BDAY:19850412",
        "NOTE:Met at the fair\\, 2024",
        "ORG:Googler Widgets",
        "CATEGORIES:starred,Friends,Work\\, Play",
    ] {
        assert!(text4.contains(&format!("\r\n{line}\r\n")), "{line} in\n{text4}");
    }
    assert!(text4.ends_with("END:VCARD\r\n"));
    let text3 = vcard::write(std::slice::from_ref(&export), "3.0").unwrap();
    assert!(
        text3.contains("\r\nEMAIL;TYPE=INTERNET,HOME,PREF:gina.googler@example.com\r\n"),
        "{text3}"
    );
    assert!(text3.contains("\r\nBDAY:1985-04-12\r\n"), "{text3}");
    // what was written reads back
    let read = vcard::parse(&text4);
    assert_eq!(text(&read[0], "firstName"), "Gina");
    assert_eq!(text(&read[0], "email1.label"), "* Home");
    assert_eq!(text(&read[0], "phone1.label"), "* Mobile");
    assert_eq!(text(&read[0], "groups"), "* starred, Friends, Work, Play");
    // and a read card writes again
    let again = vcard::write(&[Value::Map(vcard::parse(&sample("google.vcf")).remove(0))], "4.0").unwrap();
    assert!(
        again.contains("\r\nEMAIL;TYPE=work;PREF=1:gina.googler@example.com\r\n"),
        "{again}"
    );
    assert!(again.contains("\r\nTEL;TYPE=fax,home:801 555 8199\r\n"), "{again}");
    assert!(vcard::write(&[], "2.1").is_err());
    assert_eq!(vcard::write(&[], "").unwrap(), "");
}

#[test]
fn a_vcard_keeps_its_uid() {
    let cards =
        vcard::parse("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:card-77\r\nFN:Una Uid\r\nN:Uid;Una;;;\r\nEND:VCARD\r\n");
    assert_eq!(text(&cards[0], "uid"), "card-77");
}

/// A group card names its members by UID; each contact has each of its groups once, a long name cut.
#[test]
fn a_contact_has_the_groups_whose_cards_name_it() {
    let card = |uid: &str| format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{uid}\r\nEND:VCARD\r\n");
    let group = |name: &str, members: &[&str]| {
        let members: String = members
            .iter()
            .map(|uid| format!("X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:{uid}\r\n"))
            .collect();
        format!("BEGIN:VCARD\r\nVERSION:3.0\r\nX-ADDRESSBOOKSERVER-KIND:group\r\nFN:{name}\r\n{members}END:VCARD\r\n")
    };
    let long = "n".repeat(400);
    let file = [
        card("ann"),
        card("bob"),
        card("cid"),
        group("Friends", &["ann", "bob", "ann"]),
        group("Work", &["ann"]),
        group("friends", &["ann"]),
        group(&long, &["bob"]),
    ]
    .concat();
    let cards = vcard::parse(&file);
    assert_eq!(cards.len(), 3);
    assert_eq!(text(&cards[0], "groups"), "Friends, Work");
    assert_eq!(text(&cards[1], "groups"), format!("Friends, {}", &long[..255]));
    assert_eq!(text(&cards[2], "groups"), "");
}

/// A value over many physical lines is one value: a folded photo, a 2.1 quoted-printable note with soft line breaks, and
/// a head folded within a quoted parameter.
#[test]
fn a_value_over_many_lines_is_read_whole() {
    let photo = "QUJD".repeat(20_000);
    let folded: Vec<&str> = photo
        .as_bytes()
        .chunks(75)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    let note = "caf=C3=A9 =\r\n".repeat(2_000);
    let cards = vcard::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:2.1\r\nN:Old;Otto\r\nPHOTO;JPEG;ENCODING=BASE64:{}\r\n\r\n\
         NOTE;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:{note}end\r\nTEL;CELL:555-0100\r\nEND:VCARD\r\n",
        folded.join("\r\n ")
    ));
    assert_eq!(text(&cards[0], "photo"), photo);
    assert_eq!(text(&cards[0], "notes"), format!("{}end", "caf\u{e9} ".repeat(2_000)));
    assert_eq!(text(&cards[0], "phone1"), "555-0100");
    let lines =
        line::unfold("ADR;LABEL=\"One: \r\n Main St\";ENCODING=QUOTED-PRINTABLE:a=\r\nb\r\nURL:x?a=\r\nNOTE:y\r\n");
    assert_eq!(
        lines,
        [
            "ADR;LABEL=\"One: Main St\";ENCODING=QUOTED-PRINTABLE:ab",
            "URL:x?a=",
            "NOTE:y"
        ]
    );
}

/// A PNG of one pixel, as base64.
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn contact(json: serde_json::Value) -> Value {
    crate::json::from_json(&json)
}

#[test]
fn a_photo_reads_from_each_version() {
    // 2.1: bare JPEG and BASE64 parameters, the base64 on indented lines
    let cards = vcard::parse(
        "BEGIN:VCARD\r\nVERSION:2.1\r\nN:Old;Otto\r\nPHOTO;JPEG;ENCODING=BASE64:\r\n  /9j/4AAQSkZJRg\r\n  \
         ABAQEASABIAAD\r\n\r\nEND:VCARD\r\n",
    );
    assert_eq!(text(&cards[0], "photo"), "/9j/4AAQSkZJRgABAQEASABIAAD");
    assert_eq!(text(&cards[0], "photo.type"), "image/jpeg");
    assert_eq!(text(&cards[0], "lastName"), "Old");
    // 3.0: ENCODING=b with TYPE, folded, and the server's id
    let folded = format!(
        "PHOTO;ENCODING=b;TYPE=PNG;X-MOQUI-ID=PC100:{}\r\n {}",
        &PIXEL[..40],
        &PIXEL[40..]
    );
    let cards = vcard::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Tess\r\n{folded}\r\nEND:VCARD\r\n"
    ));
    assert_eq!(text(&cards[0], "photo"), PIXEL);
    assert_eq!(text(&cards[0], "photo.type"), "image/png");
    assert_eq!(text(&cards[0], "photo.id"), "PC100");
    // 3.0 VALUE=uri, as the phone sends a photo it did not change
    let cards = vcard::parse(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ura\r\nPHOTO;VALUE=uri:urn:moqui:mantle.party.PartyContent:PC100\r\n\
         END:VCARD\r\n",
    );
    assert_eq!(
        text(&cards[0], "photo.uri"),
        "urn:moqui:mantle.party.PartyContent:PC100"
    );
    assert!(!cards[0].contains_key("photo"));
    // 4.0: a data: URI, its type sniffed when the URI has none, and any other URI
    let cards = vcard::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Fay\r\nPHOTO;X-MOQUI-ID=PC7:data:image/png;base64,{PIXEL}\r\nEND:VCARD\r\n\
         BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Gus\r\nPHOTO:data:;base64,R0lGODlhAQABAAAAACw=\r\nEND:VCARD\r\n\
         BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Hal\r\nPHOTO;MEDIATYPE=image/jpeg:https://example.com/hal.jpg\r\nEND:VCARD\r\n"
    ));
    assert_eq!(text(&cards[0], "photo"), PIXEL);
    assert_eq!(text(&cards[0], "photo.type"), "image/png");
    assert_eq!(text(&cards[0], "photo.id"), "PC7");
    assert_eq!(text(&cards[1], "photo.type"), "image/gif");
    assert_eq!(text(&cards[2], "photo.uri"), "https://example.com/hal.jpg");
    assert!(!cards[2].contains_key("photo"));
}

#[test]
fn a_photo_over_the_cap_is_left_out_and_the_card_read() {
    let big = "A".repeat(vcard::MAX_PHOTO_TEXT + 1);
    let cards = vcard::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Big Pic\r\nPHOTO;ENCODING=b;TYPE=JPEG:{big}\r\nEMAIL:big@example.com\r\n\
         END:VCARD\r\n"
    ));
    assert!(!cards[0].contains_key("photo"));
    assert_eq!(text(&cards[0], "fullName"), "Big Pic");
    assert_eq!(text(&cards[0], "email1"), "big@example.com");
}

#[test]
fn a_photo_writes_in_3_and_4_folded_and_reads_back() {
    let pia = contact(serde_json::json!({
        "firstName": "Pia", "lastName": "Pic",
        "photo": {"data": PIXEL, "mediaType": "image/png", "id": "PC100"}
    }));
    let text4 = vcard::write(std::slice::from_ref(&pia), "4.0").unwrap();
    assert!(
        line::unfold(&text4).contains(&format!("PHOTO;X-MOQUI-ID=PC100:data:image/png;base64,{PIXEL}")),
        "{text4}"
    );
    assert!(
        text4.split("\r\n").all(|physical| physical.len() <= 75),
        "folded: {text4}"
    );
    let text3 = vcard::write(std::slice::from_ref(&pia), "3.0").unwrap();
    assert!(
        line::unfold(&text3).contains(&format!("PHOTO;ENCODING=b;TYPE=PNG;X-MOQUI-ID=PC100:{PIXEL}")),
        "{text3}"
    );
    assert!(
        text3.split("\r\n").all(|physical| physical.len() <= 75),
        "folded: {text3}"
    );
    for written in [&text3, &text4] {
        let read = vcard::parse(written);
        assert_eq!(text(&read[0], "photo"), PIXEL);
        assert_eq!(text(&read[0], "photo.type"), "image/png");
        assert_eq!(text(&read[0], "photo.id"), "PC100");
    }
    // a read card writes its photo again
    let read = vcard::parse(&text3).remove(0);
    let again = vcard::write(&[Value::Map(read)], "4.0").unwrap();
    assert!(line::unfold(&again).contains(&format!("PHOTO;X-MOQUI-ID=PC100:data:image/png;base64,{PIXEL}")));
    // a URI alone
    let ura = contact(serde_json::json!({
        "fullName": "Ura", "photo.uri": "urn:moqui:mantle.party.PartyContent:PC100"
    }));
    let uri3 = vcard::write(std::slice::from_ref(&ura), "3.0").unwrap();
    assert!(
        uri3.contains("\r\nPHOTO;VALUE=uri:urn:moqui:mantle.party.PartyContent:PC100\r\n"),
        "{uri3}"
    );
    let uri4 = vcard::write(std::slice::from_ref(&ura), "4.0").unwrap();
    assert!(
        uri4.contains("\r\nPHOTO:urn:moqui:mantle.party.PartyContent:PC100\r\n"),
        "{uri4}"
    );
    // no photo, no PHOTO line
    let nan = contact(serde_json::json!({"fullName": "Nan"}));
    assert!(!vcard::write(&[nan], "4.0").unwrap().contains("PHOTO"));
}
