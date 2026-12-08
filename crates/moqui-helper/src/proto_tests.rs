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

//! The framing every helper protocol shares (`cargo test -p moqui-helper --lib proto`); the bounded reader and the
//! splitter moved here from moqui-mesh's protocol tests with their code.

use std::io::Cursor;

use serde::Deserialize;

use super::*;

#[test]
fn read_line_drops_a_long_line_and_goes_on() {
    let mut input = Vec::new();
    input.extend_from_slice(b"{\"type\":\"accepted\",\"id\":1}\r\n");
    input.extend(std::iter::repeat_n(b'z', MAX_LINE + 10));
    input.extend_from_slice(b"\n");
    input.extend_from_slice(&[0xff, 0xfe, b'\n']);
    input.extend_from_slice(&vec![b'a'; MAX_LINE]);
    input.extend_from_slice(b"\n{\"type\":\"accepted\",\"id\":2}");
    // A small buffer, so lines arrive in many pieces.
    let mut reader = std::io::BufReader::with_capacity(7, Cursor::new(input));
    assert_eq!(
        read_line(&mut reader).unwrap(),
        ReadLine::Line(r#"{"type":"accepted","id":1}"#.into())
    );
    assert_eq!(read_line(&mut reader).unwrap(), ReadLine::TooLong(MAX_LINE + 10));
    assert_eq!(read_line(&mut reader).unwrap(), ReadLine::NotUtf8);
    assert_eq!(read_line(&mut reader).unwrap(), ReadLine::Line("a".repeat(MAX_LINE)));
    assert_eq!(
        read_line(&mut reader).unwrap(),
        ReadLine::Line(r#"{"type":"accepted","id":2}"#.into())
    );
    assert_eq!(read_line(&mut reader).unwrap(), ReadLine::Eof);
}

#[test]
fn the_splitter_bounds_lines_fed_in_any_pieces() {
    let mut input = Vec::new();
    input.extend_from_slice(b"{\"type\":\"accepted\",\"id\":1}\r\n");
    input.extend(std::iter::repeat_n(b'z', MAX_LINE + 10));
    input.extend_from_slice(b"\n");
    input.extend_from_slice(&[0xff, 0xfe, b'\n']);
    input.extend_from_slice(&vec![b'a'; MAX_LINE]);
    input.extend_from_slice(b"\n{\"type\":\"accepted\",\"id\":2}");
    for piece in [1, 7, 4096, input.len()] {
        let mut splitter = LineSplitter::new();
        let mut lines = Vec::new();
        for chunk in input.chunks(piece) {
            lines.extend(splitter.feed(chunk));
        }
        lines.extend(splitter.finish());
        assert_eq!(
            lines,
            vec![
                ReadLine::Line(r#"{"type":"accepted","id":1}"#.into()),
                ReadLine::TooLong(MAX_LINE + 10),
                ReadLine::NotUtf8,
                ReadLine::Line("a".repeat(MAX_LINE)),
                ReadLine::Line(r#"{"type":"accepted","id":2}"#.into()),
            ],
            "pieces of {piece}"
        );
        assert_eq!(splitter.finish(), None);
    }
}

#[test]
fn versions_meet_at_the_highest_both_speak_and_an_agreed_one_must_be_ours() {
    assert_eq!(negotiate((1, 1), (1, 1)), Some(1));
    assert_eq!(negotiate((1, 3), (2, 5)), Some(3));
    assert_eq!(negotiate((1, 1), (2, 2)), None);
    assert_eq!(agreed(2, (1, 3)), Some(2));
    assert_eq!(agreed(4, (1, 3)), None);
    assert_eq!(agreed(0, (1, 3)), None);
}

#[derive(Debug, PartialEq, Deserialize, serde::Serialize)]
struct Body {
    id: u64,
    name: String,
}

impl Check for Body {
    fn check(&self) -> Result<(), &'static str> {
        if self.name.len() > 4 {
            Err("a name is too long")
        } else {
            Ok(())
        }
    }
}

#[test]
fn a_typed_line_round_trips_and_its_errors_name_the_rule_never_the_value() {
    let line = encode_line(
        "thing",
        object(&Body {
            id: 7,
            name: "ann".into(),
        }),
    )
    .unwrap();
    let (type_name, fields) = parse_line(&format!("{line}\r\n")).unwrap();
    assert_eq!(type_name, "thing");
    let body: Body = decode_body(&type_name, Some(7), fields).unwrap();
    assert_eq!(body.name, "ann");
    // a check broken: the rule and the id, not the value
    let (type_name, fields) = parse_line(r#"{"type":"thing","id":8,"name":"secret-value"}"#).unwrap();
    let error = decode_body::<Body>(&type_name, Some(8), fields).unwrap_err();
    assert_eq!(error.request_id(), Some(8));
    assert!(!error.to_string().contains("secret"), "{error}");
    // a field of the wrong kind
    let (type_name, fields) = parse_line(r#"{"type":"thing","id":9,"name":["secret"]}"#).unwrap();
    let error = decode_body::<Body>(&type_name, Some(9), fields).unwrap_err();
    assert!(!error.to_string().contains("secret"), "{error}");
    // not a typed object
    assert!(matches!(parse_line("[1]"), Err(ProtoError::NotObject)));
    assert!(matches!(parse_line(r#"{"id":1}"#), Err(ProtoError::NoType)));
    assert!(matches!(parse_line("{"), Err(ProtoError::Json(_))));
    // over the limit, either way
    let long = format!(r#"{{"type":"thing","name":"{}"}}"#, "x".repeat(MAX_LINE));
    assert!(matches!(parse_line(&long), Err(ProtoError::TooLong { .. })));
    let mut fields = Map::new();
    fields.insert("name".into(), Value::from("x".repeat(MAX_LINE)));
    assert!(matches!(encode_line("thing", fields), Err(ProtoError::TooLong { .. })));
    // a long type is cut on a character
    assert_eq!(logged(&"é".repeat(40)).len(), 64);
}

crate::open_enum! {
    /// A test's open set.
    Colour {
        Red = "red",
    }
}

#[test]
fn an_open_enum_keeps_a_value_it_does_not_know() {
    assert_eq!(Colour::parse("red"), Colour::Red);
    assert_eq!(Colour::parse("teal"), Colour::Other("teal".into()));
    assert_eq!(serde_json::to_string(&Colour::Red).unwrap(), r#""red""#);
    let read: Colour = serde_json::from_str(r#""teal""#).unwrap();
    assert_eq!(read.to_string(), "teal");
}
