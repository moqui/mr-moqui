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

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::account::Account;
use crate::app::Client;
use crate::conf::ClientConf;
use crate::keys::{FileKeyStore, Keys};
use crate::store::OutboxOp;

/// The refusal the server gives an app older than 99.0.0 (`crates/moqui-host/src/oldest_client.rs`).
const REFUSED: &str =
    "HTTP/1.1 426 Upgrade Required\r\nX-Moqui-Oldest-Client: 99.0.0\r\nContent-Type: application/json\r\n\
    Content-Length: 2\r\nConnection: close\r\n\r\n{}";

/// A server on a local port that gives each of `answers` to one request, in turn; its base URL, and the requests once all
/// are answered.
fn answering(answers: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        answers
            .iter()
            .map(|answer| {
                // one that does not come fails the test, not holds it
                let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(_) if std::time::Instant::now() < until => {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        Err(err) => panic!("no request came: {err}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    let text = String::from_utf8_lossy(&request).to_ascii_lowercase();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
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
                stream.write_all(answer.as_bytes()).unwrap();
                String::from_utf8_lossy(&request).to_ascii_lowercase()
            })
            .collect()
    });
    (base, served)
}

/// A 200 with `body`.
fn ok(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// A client signed in to `server` with a chat message and a draft unsent.
fn client(name: &str, server: &str) -> (Arc<Client>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("moqui-client-outdated-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let keys = Keys::new(Box::new(FileKeyStore::new(&dir.join("keys"))), "file");
    let client = Client::new(&dir, keys, Box::new(ClientConf::default)).unwrap();
    moqui_lib::sync::lock(client.accounts()).put(Account {
        id: "acct".to_string(),
        server: server.to_string(),
        username: "john.doe".to_string(),
        ..Default::default()
    });
    client.keys().set("acct", "the-key").unwrap();
    client
        .with_store("acct", |store| {
            let payload = json!({"clientRef": "op1", "chatRoomId": "R1", "url": "/apps/BasicComms/Chat/send",
                "params": {"body": "<p>unsent</p>"}, "text": "unsent", "hasFiles": false})
            .to_string();
            store
                .outbox_add(&OutboxOp::new("op1", "chat-send", "R1", &payload))
                .unwrap();
            store.put_draft("compose:1", "{\"body\":\"half\"}", &[]).unwrap();
        })
        .unwrap();
    (Arc::new(client), dir)
}

struct NoPages;

impl crate::app::ClientHost for NoPages {
    fn page_account(&self, _page: &str) -> Option<String> {
        None
    }

    fn is_shell(&self, _page: &str) -> bool {
        false
    }

    fn notify_pages(&self, _account: &str, _event: &serde_json::Value) {}

    fn socket_event(&self, _page: &str, _id: u64, _event: &serde_json::Value) {}

    fn check_key(&self, _account: &Account) {
        panic!("an app too old says nothing of its key");
    }
}

/// The message and the draft are as they were, to send after the update.
fn unsent_work_stays(client: &Client) {
    client
        .with_store("acct", |store| {
            let ops = store.outbox_list();
            assert_eq!(ops.len(), 1);
            assert!(
                matches!(
                    ops[0].state,
                    crate::store::OutboxState::Queued | crate::store::OutboxState::Retry
                ),
                "to be sent, neither rejected nor dropped: {:?}",
                ops[0].state
            );
            assert_eq!(ops[0].status, 0);
            assert!(store.draft("compose:1").is_some());
        })
        .unwrap();
    assert_eq!(client.keys().get("acct").as_deref(), Some("the-key"));
}

#[test]
fn an_app_is_older_by_its_version_and_a_server_that_names_none_takes_every_one() {
    assert!(older("0.1.0", "0.2.0") && older("0.9.0", "0.10.0") && older("1.0.0-beta.1", "1.0.0"));
    assert!(!older("0.2.0", "0.2.0") && !older("0.10.0", "0.9.0"));
    assert!(!older("0.1.0", "") && !older("0.1.0", "newest"));
    let of = |oldest: serde_json::Value| by_config(&json!({"server": {"clientApi": 4, "oldestClient": oldest}}));
    assert_eq!(of(json!("99.0.0")).as_deref(), Some("99.0.0"));
    assert_eq!(of(json!(VERSION)), None);
    assert_eq!(by_config(&json!({"server": {"clientApi": 4}})), None);
    assert_eq!(USER_AGENT, format!("moqui-client/{VERSION}"));
}

/// The security proof of OWASP MASVS v2.1.0 MASVS-CODE-2 (docs/security/proofs/clients/README.md), the app's half: a server
/// that refuses this app as too old gets nothing more than the refused request; the queued message and the draft stay to
/// be sent, the key stays, and the app knows which version to ask for, until the server answers it again.
#[test]
fn a_server_that_refuses_this_app_as_too_old_leaves_the_unsent_work_and_the_key() {
    let (base, served) = answering(vec![REFUSED.to_string()]);
    let (client, dir) = client("refused", &base);
    assert_eq!(client.outdated("acct"), None);
    crate::sync::flush::flush_bounded(&client, &NoPages, std::time::Duration::from_secs(5));
    let requests = served.join().unwrap();
    assert!(
        requests[0].contains(&format!("user-agent: moqui-client/{VERSION}")),
        "the app says its version: {}",
        requests[0]
    );
    unsent_work_stays(&client);
    assert_eq!(client.outdated("acct").as_deref(), Some("99.0.0"));
    // the server takes it again: its next answer says so
    let (base, served) = answering(vec![ok("{}")]);
    let account = client.account("acct").unwrap().0;
    moqui_lib::sync::lock(client.accounts()).put(Account {
        server: base.clone(),
        ..account
    });
    let ask = |base: &str| {
        let request = crate::proxy::Request {
            method: "GET".to_string(),
            path: "/qapps/clientConfig".to_string(),
            ..Default::default()
        };
        client
            .proxy()
            .send(base, Some("the-key"), crate::SHELL_ORIGIN, request)
            .map(|upstream| upstream.status)
    };
    assert_eq!(ask(&base).unwrap(), 200);
    served.join().unwrap();
    assert_eq!(client.outdated("acct"), None);
    // a 426 of something else on the way is an answer as any other
    let other = "HTTP/1.1 426 Upgrade Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let (base, served) = answering(vec![other.to_string(), REFUSED.to_string()]);
    assert_eq!(ask(&base).unwrap(), 426);
    assert_eq!(ask(&base).unwrap_err().to_string(), message("99.0.0"));
    served.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server on a local port that answers every request at once with a 500, so that a client that should have asked
/// nothing fails its test in no time; its base URL, and the first line of each request so far, taken.
fn refusing() -> (String, impl Fn() -> Vec<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    // ends with the test's process
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut buffer = [0u8; 16384];
            let read = stream.read(&mut buffer).unwrap_or(0);
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            seen.lock()
                .unwrap()
                .push(request.lines().next().unwrap_or("").to_string());
            let _ = stream
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    (base, move || std::mem::take(&mut *asked.lock().unwrap()))
}

/// The same by the app's own check, where the server's refusal does not come (a proxy in between that drops the
/// `User-Agent`): the kept client config names a newer version, so the outbox, the feeds and the mirror ask the server
/// nothing. The mirror of a server with the feeds (`clientApi` 4) runs them first, so its own check is seen on one
/// without.
#[test]
fn an_app_too_old_by_the_kept_client_config_sends_and_reads_nothing() {
    use crate::sync::{feeds, flush, mirror};
    for client_api in [4, 3] {
        let (base, asked) = refusing();
        let (client, dir) = client(&format!("config-{client_api}"), &base);
        let config = json!({"server": {"clientApi": client_api, "oldestClient": "99.0.0"}}).to_string();
        client
            .with_store("acct", |store| {
                store.put_answer("/qapps/clientConfig", "", "application/json", config.as_bytes())
            })
            .unwrap()
            .unwrap();
        flush::flush_bounded(&client, &NoPages, std::time::Duration::from_secs(5));
        assert_eq!(asked(), Vec::<String>::new(), "the outbox");
        let synced = feeds::run_for(&NoPages, &client, "acct", feeds::Scope::All);
        assert_eq!(asked(), Vec::<String>::new(), "the feeds");
        assert_eq!(synced.ended, Some(mirror::Ended::Offline));
        let mirrored = mirror::run_for(&NoPages, &client, "acct", client.mirror().generation(), true);
        assert_eq!(asked(), Vec::<String>::new(), "the mirror");
        assert_eq!(mirrored, mirror::Ended::Offline);
        unsent_work_stays(&client);
        assert_eq!(client.outdated("acct").as_deref(), Some("99.0.0"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A server that takes this version again is asked for its client config by the app itself, once the kept one is an hour old, and
/// once an hour while it still refuses: nobody need open the app for its unsent work to go.
#[test]
fn an_app_that_waits_for_an_update_asks_again_once_an_hour() {
    let too_old = json!({"server": {"clientApi": 3, "oldestClient": "99.0.0"}}).to_string();
    let taken = json!({"server": {"clientApi": 3, "oldestClient": ""}}).to_string();
    for (answer, waits) in [(&too_old, true), (&taken, false)] {
        let (base, served) = answering(vec![ok(answer)]);
        let (client, dir) = client(&format!("again-{waits}"), &base);
        client
            .with_store("acct", |store| {
                store.put_answer("/qapps/clientConfig", "", "application/json", too_old.as_bytes())
            })
            .unwrap()
            .unwrap();
        let (account, key) = client.account("acct").unwrap();
        let key = key.unwrap();
        let after = |minutes: i64| crate::store::now_ms() + minutes * 60 * 1000;
        // the control: one kept just now is taken at its word (the server gives one answer, below)
        assert!(client.waits_for_update(&account, &key));
        assert_eq!(client.waits_for_update_at(&account, &key, after(61)), waits);
        let requests = served.join().unwrap();
        assert!(requests[0].starts_with("get /qapps/clientconfig"), "{}", requests[0]);
        // asked already: not again within the hour
        assert_eq!(client.waits_for_update_at(&account, &key, after(110)), waits);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A sign-in to a server that takes no app this old ends with the message to update: refused by the server at the
/// password, or by the app at the client config, when it has the server revoke the key just made.
#[test]
fn a_sign_in_of_an_app_too_old_ends_with_the_message_and_no_key() {
    let refusal =
        "HTTP/1.1 426 Upgrade Required\r\nX-Moqui-Oldest-Client: 99.0.0\r\nContent-Type: application/json\r\n\
        Content-Length: 32\r\nConnection: close\r\n\r\n{\"errors\":\"update the app, please\"}";
    let refusal = refusal.replace("Content-Length: 32", "Content-Length: 35");
    let (base, served) = answering(vec![refusal, REFUSED.to_string()]);
    let refused = crate::login::sign_in(&base, "john.doe", "moqui", "", "Phone").unwrap_err();
    assert!(refused.to_string().contains("update the app"), "{refused}");
    let refused = crate::login::new_key_config(&base, "new-key").unwrap_err();
    assert_eq!(refused.to_string(), message("99.0.0"));
    served.join().unwrap();
    let config = json!({"username": "john.doe", "server": {"clientApi": 4, "oldestClient": "99.0.0"}}).to_string();
    let (base, served) = answering(vec![ok(&config), ok("{}")]);
    let refused = crate::login::new_key_config(&base, "new-key").unwrap_err();
    assert_eq!(refused.to_string(), message("99.0.0"));
    let requests = served.join().unwrap();
    assert!(requests[1].starts_with("post /rest/logout "), "{}", requests[1]);
    assert!(requests[1].contains("login_key: new-key") && requests[1].ends_with("revokeloginkey=true"));
}
