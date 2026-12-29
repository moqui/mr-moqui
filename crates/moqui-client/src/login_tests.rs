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

use serde_json::json;

use super::*;

#[test]
fn the_current_device_row_gives_the_key_period_as_millis_or_text() {
    let list = json!({"deviceList": [
        {"deviceName": "Phone", "current": false, "fromDate": 1, "thruDate": 2},
        {"deviceName": "Laptop", "current": true, "fromDate": "1000", "thruDate": 4000},
    ]});
    assert_eq!(current_period(&list), Some((1000, 4000)));
    assert_eq!(current_period(&json!({"deviceList": []})), None);
}

#[test]
fn a_key_is_renewed_when_less_than_a_third_of_its_life_is_left() {
    assert!(!renew_due(0, 90, 59));
    assert!(renew_due(0, 90, 61));
    assert!(
        renew_due(0, 90, 100),
        "an expired key is due too, though the server will refuse it"
    );
}

#[test]
fn a_server_with_no_client_api_is_the_first() {
    assert_eq!(server_client_api(&json!({"server": {"name": "x"}})), 1);
    assert_eq!(server_client_api(&json!({"server": {"clientApi": 3}})), 3);
}

#[test]
fn this_client_knows_the_sync_contracts() {
    // 4: the changes feeds, clientRef on more mutations, conflicts and chunked uploads (MD5)
    assert_eq!(CLIENT_API, 4);
    assert!(server_client_api(&json!({"server": {"clientApi": 4}})) <= CLIENT_API);
    assert!(server_client_api(&json!({"server": {"clientApi": 5}})) > CLIENT_API);
}

#[test]
fn the_server_sync_is_read_from_the_client_config() {
    let md4 = ServerSync::of(&json!({"server": {"clientApi": 3, "features": {"internalSendRef": true}}}));
    assert!(!md4.syncs() && !md4.internal_send());
    let basic = ServerSync::of(&json!({"server": {"clientApi": 4, "features": {}}}));
    assert!(basic.syncs() && !basic.internal_send() && basic.mail_uncovered.is_empty());
    // at the top level is not where the server puts them
    assert!(
        !ServerSync::of(&json!({"server": {"clientApi": 4}, "features": {"internalSendRef": true}})).internal_send()
    );
    let boss = ServerSync::of(&json!({"server": {"clientApi": 4,
        "features": {"internalSendRef": true, "mailChangesUncovered": ["internal"], "nativePush": {}}}}));
    assert!(boss.internal_send());
    assert_eq!(boss.mail_uncovered, vec!["internal".to_string()]);
    assert!(
        boss.web_hosts.is_empty() && boss.media_hosts.is_empty(),
        "none allows nothing"
    );
    let hosts = ServerSync::of(&json!({"server": {"clientApi": 4,
        "features": {"webHosts": ["api.example.com", 7], "mediaHosts": ["*.media.example.com"]}}}));
    assert_eq!(hosts.web_hosts, vec!["api.example.com".to_string()]);
    assert_eq!(hosts.media_hosts, vec!["*.media.example.com".to_string()]);
    assert_eq!(ServerSync::default().client_api, 0);
    // the contacts sync is offered only where the server has address books
    assert_eq!(boss.contacts_url, None);
    let contacts = ServerSync::of(&json!({"server": {"clientApi": 4,
        "features": {"contacts": {"addressBooksUrl": "https://moqui.example.com/dav/addressbooks/joe/"}}}}));
    assert_eq!(
        contacts.contacts_url.as_deref(),
        Some("https://moqui.example.com/dav/addressbooks/joe/")
    );
    let empty = ServerSync::of(&json!({"server": {"features": {"contacts": {"addressBooksUrl": null}}}}));
    assert_eq!(empty.contacts_url, None);
}

/// SEC-CLI-108: a key the server did not hear signed out is revoked at a later pass: one the server answers goes, one
/// it does not stays and is tried again only after five minutes, and one past a device key's life goes untried.
#[test]
fn a_key_signed_out_unheard_is_revoked_at_a_later_pass() {
    use std::cell::RefCell;
    let dir = std::env::temp_dir().join(format!("moqui-client-revoke-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let keys = crate::keys::Keys::new(Box::new(crate::keys::FileKeyStore::new(&dir)), "file");
    let now = 100 * 24 * 60 * 60 * 1000;
    keys.add_pending_revoke("https://up.example.com", "up", now - 1_000)
        .unwrap();
    keys.add_pending_revoke("https://down.example.com", "down", now - 1_000)
        .unwrap();
    keys.add_pending_revoke("https://old.example.com", "old", now - crate::keys::PENDING_MILLIS - 1)
        .unwrap();
    let tried = RefCell::new(Vec::new());
    let revoke = |server: &str, key: &str| -> Result<(), Error> {
        tried.borrow_mut().push(key.to_string());
        if server.contains("down") {
            Err(Error::new("unreachable"))
        } else {
            Ok(())
        }
    };
    assert_eq!(revoke_pending(&keys, now, &revoke), 1);
    assert_eq!(tried.borrow().clone(), ["up", "down"]);
    let left = keys.pending_revokes();
    assert_eq!(
        left.iter().map(|entry| entry.key.as_str()).collect::<Vec<_>>(),
        ["down"]
    );
    assert_eq!(left[0].tried, now);
    // a minute later it waits; five minutes later it is tried, and answered, it goes
    tried.borrow_mut().clear();
    assert_eq!(revoke_pending(&keys, now + 60_000, &revoke), 0);
    assert!(tried.borrow().is_empty());
    let revoke_up = |_: &str, _: &str| -> Result<(), Error> { Ok(()) };
    assert_eq!(revoke_pending(&keys, now + 5 * 60_000, &revoke_up), 1);
    assert!(keys.pending_revokes().is_empty());
    // a key that comes to wait while the servers are asked stays, for the next pass
    keys.add_pending_revoke("https://up.example.com", "first", now).unwrap();
    let revoke_meanwhile = |server: &str, _: &str| keys.add_pending_revoke(server, "meanwhile", now);
    assert_eq!(revoke_pending(&keys, now, &revoke_meanwhile), 1);
    let left: Vec<String> = keys.pending_revokes().into_iter().map(|entry| entry.key).collect();
    assert_eq!(left, ["meanwhile"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-AUTH-1 (docs/security/proofs/clients/README.md): a sign-out posts
/// `revokeLoginKey=true` to the account's server with its key as the `login_key` header, so the server ends the key. A
/// server that refuses is an error, which keeps the key to revoke later; its 401 is not, as the key is dead there.
#[test]
fn a_sign_out_asks_the_server_to_revoke_the_key() {
    use std::io::{Read as _, Write as _};
    for (status, heard) in [
        ("200 OK", true),
        ("401 Unauthorized", true),
        ("403 Forbidden", false),
        ("500 Internal Server Error", false),
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            // to the end of the body, as long as the head says
            loop {
                let text = String::from_utf8_lossy(&request).into_owned();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let head = head.to_ascii_lowercase();
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .map_or(0, |length| length.trim().parse::<usize>().unwrap());
                    if body.len() >= length {
                        break;
                    }
                }
                match stream.read(&mut buffer).unwrap() {
                    0 => break,
                    read => request.extend_from_slice(&buffer[..read]),
                }
            }
            let answer = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            stream.write_all(answer.as_bytes()).unwrap();
            String::from_utf8(request).unwrap()
        });
        assert_eq!(sign_out(&base, "the-key").is_ok(), heard, "{status}");
        let request = served.join().unwrap();
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /rest/logout HTTP/1.1\r\n"), "{head}");
        assert!(
            head.lines().any(|line| line.eq_ignore_ascii_case("login_key: the-key")),
            "{head}"
        );
        assert_eq!(body, "revokeLoginKey=true");
    }
}

/// A sign-in that reaches no server (the Android app's first open with no network, Mobile-Desktop-Exit-Checks MD6
/// check 2) says so in words the sign-in page shows, not the transport's "error sending request".
#[test]
fn a_sign_in_that_reaches_no_server_says_so() {
    // a port nothing listens on: bound, then let go
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let base = format!("http://127.0.0.1:{port}");
    let err = sign_in(&base, "ann", "secret", "", "a phone").unwrap_err();
    assert!(
        err.message().starts_with(moqui_lib::remote_login::UNREACHABLE),
        "{}",
        err.message()
    );
    assert!(
        err.message().contains(&format!("{base}/rest/login")),
        "{}",
        err.message()
    );
    let err = send_code(&base, "ann", "secret", "factor").unwrap_err();
    assert!(
        err.message().starts_with(moqui_lib::remote_login::UNREACHABLE),
        "{}",
        err.message()
    );
}

/// A sign-in's request that reached the server and got no answer in time says so, not that the server could not be
/// reached: a server that takes the connection and the request and never answers.
#[test]
fn a_sign_in_the_server_does_not_answer_in_time_is_not_told_unreachable() {
    use std::io::Read as _;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let held = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 4096];
        let _ = stream.read(&mut buffer);
        std::thread::sleep(std::time::Duration::from_secs(3));
    });
    let client = crate::http::client_with(std::time::Duration::from_secs(1)).unwrap();
    let url = format!("http://127.0.0.1:{port}/rest/login");
    let err = post_form(&client, &url, &[("username", "ann")], &[]).unwrap_err();
    assert!(
        err.message().starts_with(moqui_lib::remote_login::NO_ANSWER),
        "{}",
        err.message()
    );
    held.join().unwrap();
}
