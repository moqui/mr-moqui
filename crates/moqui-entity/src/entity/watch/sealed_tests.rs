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
use std::str::FromStr;

use super::*;

fn key(byte: u8) -> Key32 {
    Key32::from_bytes([byte; 32])
}

#[test]
fn the_values_of_a_key_come_back_as_they_were() {
    let values = [
        Value::String("K1, \"two\"".to_string()),
        Value::I64(-7),
        Value::I32(8),
        Value::Decimal(FromStr::from_str("1.50").unwrap()),
        Value::Timestamp("2026-12-30T10:11:12.123456789Z".parse().unwrap()),
        Value::Date("2026-12-30".parse().unwrap()),
    ];
    let names = ["a", "b", "c", "d", "e", "f"];
    let sealed = seal(&key(1), "moqui.test.One", &names, &values).unwrap();
    assert_eq!(open(&key(1), "moqui.test.One", &names, &sealed).unwrap(), values);
    let again = seal(&key(1), "moqui.test.One", &names, &values).unwrap();
    assert_ne!(sealed, again, "each has a nonce of its own");
    assert!(!sealed.windows(2).any(|part| part == b"K1"));
    let salt = salt();
    let of_one = of_message(&key(1), &salt);
    assert_eq!(of_one.as_bytes(), of_message(&key(1), &salt).as_bytes());
    assert_ne!(
        of_one.as_bytes(),
        of_message(&key(1), &[0; 16]).as_bytes(),
        "each message has its own"
    );
    // one that has no form here is not sent
    assert_eq!(seal(&key(1), "moqui.test.One", &["a"], &[Value::Bytes(vec![1])]), None);
}

#[test]
fn a_key_is_good_for_its_entity_and_fields_alone() {
    let values = [Value::String("K1".to_string())];
    let sealed = seal(&key(1), "moqui.test.One", &["a"], &values).unwrap();
    assert_eq!(
        open(&key(2), "moqui.test.One", &["a"], &sealed),
        None,
        "of another cluster"
    );
    assert_eq!(open(&key(1), "moqui.test.Two", &["a"], &sealed), None);
    assert_eq!(open(&key(1), "moqui.test.One", &["b"], &sealed), None);
    for at in 0..sealed.len() {
        let mut other = sealed.clone();
        other[at] ^= 1;
        assert_eq!(open(&key(1), "moqui.test.One", &["a"], &other), None);
        assert_eq!(open(&key(1), "moqui.test.One", &["a"], &sealed[..at]), None);
    }
}
