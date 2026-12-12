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

use super::{is_json, loopback_host};

#[test]
fn loopback_hosts_are_this_machines_own_names() {
    for host in [
        "localhost",
        "localhost.",
        "LocalHost:1",
        "127.0.0.1",
        "127.9.9.9:80",
        "[::1]",
        "[::1]:8090",
        "[::ffff:127.0.0.1]:1",
    ] {
        assert!(loopback_host(host), "{host}");
    }
    for host in [
        "",
        "localhost.attacker.example",
        "attacker.example",
        "192.168.1.2:80",
        "[::2]:80",
        "0.0.0.0",
        "localhost:",
        "[::1]x",
        "[::1]:",
        "[::1]:80x",
        "127.0.0.1:80:80",
        "127.0.0.1.nip.io",
    ] {
        assert!(!loopback_host(host), "{host}");
    }
}

#[test]
fn json_is_its_media_type_with_or_without_parameters() {
    assert!(is_json(Some("application/json")));
    assert!(is_json(Some("Application/JSON; charset=utf-8")));
    for other in [
        None,
        Some("text/plain"),
        Some("application/x-www-form-urlencoded"),
        Some("multipart/form-data; boundary=x"),
        Some("application/jsonx"),
    ] {
        assert!(!is_json(other), "{other:?}");
    }
}
