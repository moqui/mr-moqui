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

//! The `moqui://` URI parser and encoder (`cargo test -p moqui-llm --lib mcp::resources`); reads and lists are tested
//! in `mcp/tests.rs` and over HTTP in `crates/moqui-host/tests/it/mcp.rs`.

use super::{encode, encode_path, MoquiUri};

#[test]
fn a_uri_is_taken_apart_with_its_segments_decoded_and_its_query() {
    let uri = MoquiUri::parse("moqui://wiki/PLANS/Guides/My%20Page%C3%A9?version=3&x=").unwrap();
    assert_eq!(uri.kind, "wiki");
    assert_eq!(uri.segments, ["PLANS", "Guides", "My Pageé"]);
    assert_eq!(uri.param("version"), Some("3"));
    assert_eq!(uri.param("x"), None, "an empty value is no value");
    assert_eq!(
        MoquiUri::parse("moqui://constitution").unwrap().segments,
        Vec::<String>::new()
    );
}

#[test]
fn a_uri_this_server_could_not_have_named_is_refused() {
    for uri in [
        "https://example.com/x",
        "moqui://",
        "moqui:///skill",
        "moqui://Skill/x",
        "moqui://skill//x",
        "moqui://skill/x/",
        "moqui://wiki/S/../other",
        "moqui://wiki/S/%2E%2E/other",
        "moqui://wiki/S/a%2Fb",
        "moqui://wiki/S/a%00b",
        "moqui://wiki/S/%ZZ",
        "moqui://wiki/S/%C3",
        "moqui://skill/x#section",
    ] {
        assert!(MoquiUri::parse(uri).is_none(), "{uri}");
    }
}

#[test]
fn names_are_encoded_so_they_parse_back() {
    assert_eq!(encode("My Page/é?#"), "My%20Page%2F%C3%A9%3F%23");
    assert_eq!(encode_path("/Guides//My Page/"), "Guides/My%20Page");
    let uri = MoquiUri::parse(&format!("moqui://wiki/S/{}", encode_path("Guides/My Page?#"))).unwrap();
    assert_eq!(uri.segments, ["S", "Guides", "My Page?#"]);
}

#[test]
fn spreadsheet_rows_are_csv_with_quotes_where_needed() {
    use moqui_lib::object::Value;
    let rows = Value::List(vec![
        Value::List(vec![Value::string("Name"), Value::string("Note")]),
        Value::List(vec![Value::string("Ann, B."), Value::string("said \"hi\"\nthen left")]),
        Value::List(vec![Value::I64(3), Value::Null]),
    ]);
    assert_eq!(
        super::drive::csv(Some(&rows)),
        "Name,Note\n\"Ann, B.\",\"said \"\"hi\"\"\nthen left\"\n3,"
    );
    assert_eq!(super::drive::csv(None), "");
}
