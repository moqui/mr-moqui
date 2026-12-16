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
fn a_push_service_answer_decides_the_subscription() {
    assert_eq!(outcome(Some(201)), Outcome::Delivered);
    assert_eq!(outcome(Some(200)), Outcome::Delivered);
    assert_eq!(outcome(Some(410)), Outcome::Gone);
    assert_eq!(outcome(Some(404)), Outcome::Gone);
    assert_eq!(outcome(Some(413)), Outcome::Failed);
    assert_eq!(outcome(Some(429)), Outcome::Failed);
    assert_eq!(outcome(Some(500)), Outcome::Failed);
    assert_eq!(outcome(None), Outcome::Failed);
}

#[test]
fn long_titles_are_cut_with_an_ellipsis() {
    assert_eq!(truncated("short", 10), "short");
    let cut = truncated(&"é".repeat(20), 10);
    assert_eq!(cut.chars().count(), 10);
    assert!(cut.ends_with('…'));
}

#[test]
fn an_endpoint_is_keyed_by_its_sha256() {
    assert_eq!(
        endpoint_hash("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

/// push/web@allow-loopback lets a push go to a push service on this host only (a local ntfy server for a test run): off
/// by default and refused on a production instance; `localhost` goes to 127.0.0.1 (no resolver), an IPv6 loopback with
/// or without a port is taken, and another internal address, a name that only starts like localhost and a URL with a
/// user are still refused.
#[test]
fn a_push_to_this_hosts_own_push_service_only_with_allow_loopback() {
    for (endpoint, url) in [
        ("http://localhost:18680/upAbc?up=1", "http://127.0.0.1:18680/upAbc?up=1"),
        ("http://localhost/upAbc", "http://127.0.0.1/upAbc"),
        ("http://127.0.0.1:18680/upAbc", "http://127.0.0.1:18680/upAbc"),
        ("http://[::1]:18680/upAbc", "http://[::1]:18680/upAbc"),
        ("http://[::1]/upAbc", "http://[::1]/upAbc"),
    ] {
        assert_eq!(
            loopback_url(endpoint, "true", false).as_deref(),
            Some(url),
            "{endpoint}"
        );
        assert_eq!(loopback_url(endpoint, "false", false), None, "{endpoint}");
        assert_eq!(loopback_url(endpoint, "", false), None, "{endpoint}");
        // never on a production instance, whatever the setting says
        assert_eq!(loopback_url(endpoint, "true", true), None, "{endpoint}");
    }
    for endpoint in [
        "http://10.0.2.2:18680/upAbc",
        "http://192.168.1.5/upAbc",
        "http://[::2]/upAbc",
        "http://localhost.evil.example/upAbc",
        "http://user@localhost/upAbc",
        "https://ntfy.sh/upAbc",
    ] {
        assert_eq!(loopback_url(endpoint, "true", false), None, "{endpoint}");
    }
}
