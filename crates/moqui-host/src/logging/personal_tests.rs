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

use std::borrow::Cow;

use super::without_personal_data;

#[test]
fn mail_addresses_keep_their_domain_and_long_numbers_their_last_two_digits() {
    for (text, expected) in [
        ("Code sent to ann.lee+x@example.com.", "Code sent to •••@example.com."),
        (
            "<ann@example.com>, bob@mail.example.org",
            "<•••@example.com>, •••@mail.example.org",
        ),
        ("user=ann@example.com failed", "user=•••@example.com failed"),
        ("löwe@bücher.example", "•••@bücher.example"),
        ("call from +15551234567 ended", "call from •••67 ended"),
        ("call from +44 20 7946 0958, 2 legs", "call from •••58, 2 legs"),
        ("sip:+15551234567@trunk.example.com", "sip:•••@trunk.example.com"),
        (
            "(555) 123-4567 or 555-123-4567 or 555.123.4568",
            "•••67 or •••67 or •••68",
        ),
        ("1-555-123-4567", "•••67"),
        ("SSN 123-45-6789, EIN 12-3456789", "SSN •••89, EIN •••89"),
        ("card 4111 1111 1111 1111 declined", "card •••11 declined"),
        ("card 4111111111111111, 3782-822463-10005", "card •••11, •••05"),
        ("account 000123456789", "account •••89"),
        ("tried 3 555-123-4567", "tried 3 •••67"),
    ] {
        assert_eq!(without_personal_data(text), expected, "{text}");
    }
}

#[test]
fn what_is_no_ones_address_or_number_is_written_as_it_is() {
    for same in [
        "",
        "2026-12-23 09:02:22.805 order 100234 took 1500 ms, 12345678 bytes",
        "at 1767225600000",
        "id 550e8400-e29b-41d4-a716-446655440000 v1.234567890.2 key_1234567890",
        "ratio 0.123456789012",
        "rows 100 200 3000, of 555 123 4567",
        "@media and a@b, root@localhost",
        "version 5.8.0-beta.1 on 10.0.0.12:8443",
    ] {
        assert!(
            matches!(without_personal_data(same), Cow::Borrowed(text) if text == same),
            "{same}: {}",
            without_personal_data(same)
        );
    }
}

#[test]
fn an_address_in_a_url_is_masked_escaped_or_not() {
    for (url, kept) in [
        ("/apps/party/ann@example.com/edit", "ann"),
        ("/apps/party/ann%40example.com/edit", "ann"),
        ("mail=ann%40example.com&page=2", "ann"),
        ("phone=%2B15555550178", "555555"),
        ("phone=(555)%20555-0178", "555-01"),
    ] {
        let masked = super::url_without_personal_data(url);
        assert!(
            !masked.contains(kept) && masked.contains(super::MASK),
            "{url}: {masked}"
        );
    }
    // the control: what has none stays as it was sent
    for url in ["/apps/a%20b/100123", "name=a%26b&page=2"] {
        assert_eq!(super::url_without_personal_data(url), url);
    }
}
