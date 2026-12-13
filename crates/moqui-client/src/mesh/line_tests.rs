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

use super::*;

#[test]
fn a_client_ref_s_short_form_is_ten_hex_digits_of_its_sha256() {
    // SHA-256("abc") is ba7816bf 8f01cfea 414140de … (FIPS 180-2)
    let short = short_ref("abc");
    assert_eq!(short, "ba7816bf8f");
    assert_eq!(short.len(), REF_LEN);
}

#[test]
fn the_app_s_line_names_its_room_by_tag_or_id_and_fits_the_limit() {
    assert_eq!(
        post_line(&room_token(Some(2), "R1"), "ba7816bf8f", "running\nlate"),
        "2~ba7816bf8f running late"
    );
    assert_eq!(
        post_line(&room_token(None, "100234"), "ba7816bf8f", "hi"),
        "#100234~ba7816bf8f hi"
    );
    // 160 less `2~` and the ref and a space
    assert_eq!(text_room("2", 160, false), 147);
    assert_eq!(text_room("#100234", 160, false), 141);
    // a command to the node's room with its MAC: 24 bytes less
    assert_eq!(text_room("0", 160, true), 123);
}

#[test]
fn the_command_mac_is_the_server_s() {
    // the vector of moqui-core's mesh_admin tests (the_command_mac_is_the_decided_bytes)
    let key: Vec<u8> = (0_u8..32).collect();
    let text = "!service org.moqui.Foo.update#Bar";
    assert_eq!(command_mac(&key, 7, text), "PYa9zudB0W0");
    assert_eq!(with_mac(text, &key, 7), format!("{text} ~7.PYa9zudB0W0"));
}

#[test]
fn the_server_s_lines_are_read() {
    assert_eq!(
        parse_server("~ba7816bf8f 1042 3"),
        ServerLine::Posted {
            reference: "ba7816bf8f".to_string(),
            event_seq: 1042,
            tag: Some(3)
        }
    );
    assert_eq!(
        parse_server("~BA7816BF8F no encryptedRoom"),
        ServerLine::Refused {
            reference: "ba7816bf8f".to_string(),
            reason: "encryptedRoom".to_string()
        }
    );
    assert_eq!(
        parse_server("1 Bob Brown: the gate is open: come"),
        ServerLine::Room {
            tag: 1,
            sender: "Bob Brown".to_string(),
            text: "the gate is open: come".to_string()
        }
    );
    // the node's answer and a digest have no sender
    assert_eq!(
        parse_server("0 jobs: 3 waiting"),
        ServerLine::Room {
            tag: 0,
            sender: String::new(),
            text: "jobs: 3 waiting".to_string()
        }
    );
    assert_eq!(
        parse_server("2 3 new in Ops"),
        ServerLine::Room {
            tag: 2,
            sender: String::new(),
            text: "3 new in Ops".to_string()
        }
    );
    for other in [
        "Linked to John Doe. Send help for what you can do here",
        "~short 1",
        "1000 people: hi",
        "rooms",
    ] {
        assert_eq!(parse_server(other), ServerLine::Other(other.to_string()));
    }
}

#[test]
fn the_servers_addresses_are_read_from_its_here_line() {
    assert_eq!(
        parse_server("Here: 192.168.7.2:8443, [fd00::1]:8443, moqui.lan:8443"),
        ServerLine::Where(vec![
            "192.168.7.2:8443".to_string(),
            "[fd00::1]:8443".to_string(),
            "moqui.lan:8443".to_string()
        ])
    );
    // not an address list: the radio's own words
    for other in [
        "Here: nowhere",
        "Here: 192.168.7.2",
        "No local address is published here.",
    ] {
        assert_eq!(parse_server(other), ServerLine::Other(other.to_string()));
    }
}
