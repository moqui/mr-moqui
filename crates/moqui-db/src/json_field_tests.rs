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
//! The rules of a json field's keys and values: what is a key, the stored form of each value, and a merge patch.

use moqui_lib::object::Value;

use super::*;

fn map(json: &str) -> Value {
    from_json(&serde_json::from_str(json).unwrap())
}

#[test]
fn only_letters_and_digits_make_a_key() {
    let longest = "a".repeat(KEY_MAX);
    for key in ["a", "severity", "weightKg2", longest.as_str()] {
        assert!(is_key(key), "{key}");
        assert!(JsonKey::new("customFields", key, None).is_ok(), "{key}");
    }
    let too_long = "a".repeat(KEY_MAX + 1);
    for key in [
        "",
        "Severity",
        "2nd",
        "_a",
        "a_b",
        "a-b",
        "a b",
        "a.b",
        "a'b",
        "a\"b",
        "a')) OR 1=1 --",
        "a$",
        "a[0]",
        "a?",
        "a;",
        "a\\",
        "a\0",
        "a\n",
        "é",
        "aé",
        "ａ",
        "a\u{202e}",
        too_long.as_str(),
    ] {
        assert!(!is_key(key), "{key:?}");
        assert!(JsonKey::new("customFields", key, None).is_err(), "{key:?}");
        assert!(document("customFields", &{
            let mut entries = ValueMap::default();
            entries.insert(key.to_string(), Value::string("x"));
            Value::Map(entries)
        })
        .is_err());
    }
}

#[test]
fn a_key_says_the_type_it_compares_as() {
    let plain = JsonKey::of("customFields", "severity").unwrap();
    assert_eq!((plain.kind(), plain.java_type()), (KeyKind::Text, "String"));
    let weight = JsonKey::of("customFields", "weight:number-decimal").unwrap();
    assert_eq!((weight.kind(), weight.java_type()), (KeyKind::Number, "BigDecimal"));
    assert_eq!(weight.name(), "customFields.weight");
    for rest in [
        "weight:",
        "weight:numeric",
        "weight:number-decimal)",
        "weight:json",
        "weight:text-fts",
        "weight:date:date",
        ":date",
    ] {
        assert!(JsonKey::of("customFields", rest).is_err(), "{rest}");
    }
}

#[test]
fn each_value_has_one_stored_form() {
    let given = |value: Value| {
        let mut entries = ValueMap::default();
        entries.insert("k".to_string(), value);
        document("f", &Value::Map(entries)).map(|document| match document {
            Value::Map(entries) => entries["k"].clone(),
            other => other,
        })
    };
    let typed = |value: &str, java_type: &str| basic_convert(&Value::string(value), java_type).value;
    assert_eq!(given(typed("1.500", "BigDecimal")).unwrap(), Value::string("1.5"));
    assert_eq!(given(typed("-0.00", "BigDecimal")).unwrap(), Value::string("0"));
    assert_eq!(given(typed("1200", "BigDecimal")).unwrap(), Value::string("1200"));
    assert_eq!(given(Value::I64(7)).unwrap(), Value::I64(7));
    assert_eq!(given(Value::F64(7.0)).unwrap(), Value::I64(7));
    assert_eq!(given(Value::F64(0.25)).unwrap(), Value::string("0.25"));
    assert_eq!(given(Value::I64(1 << 53)).unwrap(), Value::I64(1 << 53));
    assert_eq!(given(Value::Bool(true)).unwrap(), Value::string("Y"));
    assert_eq!(given(typed("2027-01-05", "Date")).unwrap(), Value::string("2027-01-05"));
    let stamp = given(typed("2027-01-05T03:04:05.6Z", "Timestamp")).unwrap();
    assert_eq!(stamp, Value::string("2027-01-05T03:04:05.600Z"));
    assert_eq!(given(map(r#"["a", 2, null, ""]"#)).unwrap(), map(r#"["a", "2"]"#));
    assert_eq!(given(map("[]")).unwrap(), Value::Null);

    assert!(given(Value::I64((1 << 53) + 1)).is_err());
    assert!(given(Value::F64((1_u64 << 60) as f64)).is_err());
    assert!(given(typed("12345678901234567890", "BigDecimal")).is_err());
    assert!(given(map(r#"{"a": 1}"#)).is_err());
    assert!(given(map(r#"[["a"]]"#)).is_err());
    assert!(given(Value::Bytes(vec![1])).is_err());
}

/// A key named with its type is stored under the plain key in the type's one form, whatever spelling it is given in.
#[test]
fn a_typed_key_is_stored_in_the_form_of_its_type() {
    let given = |name: &str, value: Value| {
        document("f", &Value::Map([(name.to_string(), value)].into_iter().collect())).map(|document| match document {
            Value::Map(entries) if entries.len() == 1 => entries["k"].clone(),
            other => panic!("{other:?}"),
        })
    };
    let text = |value: &str| Value::string(value);
    let typed = |value: &str, java_type: &str| basic_convert(&text(value), java_type).value;
    let stamp = text("2027-01-05T03:04:05.600Z");
    for (name, value, stored) in [
        ("k:number-decimal", text("2.50"), text("2.5")),
        ("k:number-decimal", text("+02.5e0"), text("2.5")),
        ("k:number-decimal", Value::I64(3), text("3")),
        ("k:number-decimal", Value::F64(0.1), text("0.1")),
        (
            "k:number-decimal",
            text("12345678901234567890"),
            text("12345678901234567890"),
        ),
        ("k:currency-amount", typed("9.90", "BigDecimal"), text("9.9")),
        ("k:number-integer", text("7.0"), Value::I64(7)),
        ("k:number-integer", typed("7", "BigDecimal"), Value::I64(7)),
        ("k:date", text("2027-01-05"), text("2027-01-05")),
        ("k:date", typed("2027-01-05", "Date"), text("2027-01-05")),
        // a script's date-time is the text of its epoch milliseconds
        ("k:date-time", text("1799118245600"), stamp.clone()),
        ("k:date-time", Value::I64(1_799_118_245_600), stamp.clone()),
        ("k:date-time", text("2027-01-05T03:04:05.6Z"), stamp.clone()),
        ("k:date-time", typed("2027-01-05T03:04:05.6Z", "Timestamp"), stamp),
        ("k:text-indicator", Value::Bool(false), text("N")),
        ("k:text-indicator", text("Y"), text("Y")),
        ("k:text-medium", Value::I64(7), text("7")),
        ("k:id", map(r#"["a", 2]"#), map(r#"["a", "2"]"#)),
        ("k:number-decimal", text(""), Value::Null),
        ("k:date", Value::Null, Value::Null),
    ] {
        let shown = format!("{name} {value:?}");
        assert_eq!(given(name, value).unwrap(), stored, "{shown}");
    }
    for (name, value) in [
        ("k:number-decimal", text("abc")),
        ("k:number-decimal", text("1.2.3")),
        ("k:number-decimal", Value::Bool(true)),
        ("k:number-decimal", map("[1]")),
        ("k:number-integer", text("2.5")),
        ("k:number-integer", Value::I64((1 << 53) + 1)),
        ("k:date", text("soon")),
        ("k:date-time", map(r#"["2027-01-05"]"#)),
        ("k:text-indicator", text("maybe")),
        ("k:text-indicator", map(r#"["Y"]"#)),
        ("k:text-medium", map(r#"{"a": 1}"#)),
    ] {
        let shown = format!("{name} {value:?}");
        let err = given(name, value).unwrap_err();
        let (_, type_name) = name.split_once(':').unwrap();
        let named = err.message().contains("f.k") && (type_name == "text-medium" || err.message().contains(type_name));
        assert!(named, "{shown}: {err}");
    }
    // one value for a key, and the same one parser of names as a find
    for twice in [
        r#"{"k": 1, "k:number-integer": 1}"#,
        r#"{"k:id": null, "k:date": null}"#,
    ] {
        assert!(
            document("f", &map(twice)).unwrap_err().message().contains("twice"),
            "{twice}"
        );
    }
    for name in ["k:numeric", "k:json", "k:", ":date", "k:date:date", "K:date"] {
        assert!(given(name, text("1")).is_err(), "{name}");
    }
}

/// No path rounds a number: it is stored with its digits, or refused.
#[test]
fn a_number_keeps_its_digits_or_is_refused() {
    let decimal = |text: &str| exact_decimal(text).map(decimal_text);
    for (given, kept) in [
        ("0.1234567890123456789012345678", "0.1234567890123456789012345678"),
        ("1234567890123456789012345678", "1234567890123456789012345678"),
        ("1.50e3", "1500"),
        ("25e-1", "2.5"),
        ("-.5", "-0.5"),
        ("000.000", "0"),
        ("0e99", "0"),
        ("1e-28", "0.0000000000000000000000000001"),
    ] {
        assert_eq!(decimal(given).as_deref(), Some(kept), "{given}");
    }
    for given in [
        "1e-29",
        "1e40",
        "1e2000000000",
        "0.12345678901234567890123456789",
        "123456789012345678901234567890",
        "",
        ".",
        "-",
        "1.2.3",
        "2026-12-31",
        "1_000",
        "1,5",
        "0x10",
        "NaN",
        "e5",
    ] {
        assert_eq!(decimal(given), None, "{given}");
    }
    let from_text = |number: &str| document("f", &Value::string(format!(r#"{{"k": {number}}}"#)));
    assert_eq!(
        from_text("0.1234567890123456789012345678").unwrap(),
        map(r#"{"k": "0.1234567890123456789012345678"}"#)
    );
    for lost in [
        "1e-40",
        "0.12345678901234567890123456789",
        "12345678901234567890",
        "1e60",
    ] {
        assert!(from_text(lost).is_err(), "{lost}");
    }
}

#[test]
fn a_document_is_a_map_or_its_json_text() {
    assert_eq!(
        document("f", &Value::string(r#"{"a": "x", "b": null}"#)).unwrap(),
        map(r#"{"a": "x", "b": null}"#)
    );
    assert_eq!(document("f", &Value::string(" ")).unwrap(), Value::Null);
    for given in ["[1]", "x", "3", "{\"a\": "] {
        assert!(document("f", &Value::string(given)).is_err(), "{given}");
    }
    assert!(document("f", &Value::I64(1)).is_err());
    assert_eq!(from_database("f", Value::string("{}")), Value::Null);
    assert_eq!(from_database("f", Value::string("[1]")), Value::Null);
    assert_eq!(from_database("f", Value::string(r#"{"a":1}"#)), map(r#"{"a":1}"#));
}

#[test]
fn a_patch_changes_only_its_keys() {
    let stored = map(r#"{"a": "1", "b": "2", "c": ["x"]}"#);
    let patch = map(r#"{"a": "9", "b": null, "d": "4", "e": null}"#);
    let merged = merge(Some(&stored), &patch);
    assert_eq!(merged, map(r#"{"a": "9", "c": ["x"], "d": "4"}"#));
    assert_eq!(merge(Some(&stored), &Value::Null), stored);
    assert_eq!(merge(Some(&map(r#"{"a": "1"}"#)), &map(r#"{"a": null}"#)), Value::Null);

    let mut changed = changes(Some(&stored), &patch);
    changed.sort_by(|left, right| left.0.cmp(&right.0));
    let expected = [("a", Value::string("9"), "1"), ("b", Value::Null, "2")];
    assert_eq!(changed.len(), 3);
    for ((key, new, old), (expected_key, expected_new, expected_old)) in changed.iter().zip(expected) {
        assert_eq!(
            (key.as_str(), new, old),
            (expected_key, &expected_new, &Value::string(expected_old))
        );
    }
    assert_eq!(changed[2], ("d".to_string(), Value::string("4"), Value::Null));

    // a later patch on an earlier one keeps the removals, for the database to make
    assert_eq!(
        merge_patches(Some(&map(r#"{"a": "1", "b": null}"#)), &map(r#"{"a": null, "c": "3"}"#)),
        map(r#"{"a": null, "b": null, "c": "3"}"#)
    );
}

#[test]
fn a_key_reads_and_binds_by_its_type() {
    let stored = map(r#"{"weight": "12.50", "count": 3, "name": "x", "day": "2026-12-31", "version": "1.2.3"}"#);
    let key = |rest: &str| JsonKey::of("f", rest).unwrap();
    assert_eq!(
        key("weight:number-decimal").read(Some(&stored)),
        basic_convert(&Value::string("12.5"), "BigDecimal").value
    );
    for no_number in ["name:number-decimal", "day:number-decimal", "version:number-decimal"] {
        assert_eq!(key(no_number).read(Some(&stored)), Value::Null, "{no_number}");
    }
    assert_eq!(key("missing").read(Some(&stored)), Value::Null);
    assert!(key("weight:number-decimal").has(Some(&stored), &Value::string("12.500")));
    assert!(key("count").has(Some(&stored), &Value::string("3")));
    let listed = map(r#"{"tags": ["a", "b"]}"#);
    assert!(key("tags").has(Some(&listed), &Value::string("b")));
    assert!(!key("tags").has(Some(&listed), &Value::string("ab")));
    assert_eq!(key("tags").read(Some(&listed)), Value::string(r#"["a","b"]"#));
    assert_eq!(key("count:number-integer").selected(&Value::string("3")), Value::I64(3));
    assert_eq!(
        key("weight:number-decimal").text_of(&Value::string("12.50")).unwrap(),
        "12.5"
    );
    assert!(key("weight:number-decimal").text_of(&Value::string("1; DROP")).is_err());
    assert!(key("due:date").text_of(&Value::string("soon")).is_err());
}
