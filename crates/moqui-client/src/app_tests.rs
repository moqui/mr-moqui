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

use std::time::Instant;

use super::*;
use crate::keys::FileKeyStore;

/// A host with no pages.
struct NoPages;

impl ClientHost for NoPages {
    fn page_account(&self, _page: &str) -> Option<String> {
        None
    }

    fn is_shell(&self, page: &str) -> bool {
        page == "shell"
    }

    fn notify_pages(&self, _account: &str, _event: &Value) {}

    fn socket_event(&self, _page: &str, _id: u64, _event: &Value) {}

    fn check_key(&self, _account: &Account) {}
}

fn client(name: &str) -> (Arc<Client>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("moqui-client-app-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let keys = Keys::new(Box::new(FileKeyStore::new(&dir.join("keys"))), "file");
    let client = Client::new(&dir, keys, Box::new(ClientConf::default)).unwrap();
    (Arc::new(client), dir)
}

#[test]
fn the_threads_end_and_let_the_client_go_after_a_shutdown() {
    let (client, dir) = client("shutdown");
    let host: Arc<dyn ClientHost> = Arc::new(NoPages);
    crate::sync::flush::start(&client, &host);
    crate::renewal::start(&client, &host);
    assert!(Arc::strong_count(&client) > 1, "the threads hold the client");
    assert!(!client.is_stopped());
    client.shutdown();
    assert!(client.is_stopped());
    let started = Instant::now();
    while Arc::strong_count(&client) > 1 {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the threads still hold the client"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // nothing starts again on a client shut down
    crate::sync::mirror::start(&client, &host, "a");
    assert_eq!(Arc::strong_count(&client), 1);
    assert_eq!(
        crate::bridge::open_remote(&client, &host, "shell", "/notws"),
        Err("The client is stopped".to_string())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_wait_ends_at_its_timeout_or_the_shutdown() {
    let (client, dir) = client("wait");
    assert!(!client.wait_stopped(Duration::from_millis(5)));
    client.shutdown();
    let started = Instant::now();
    assert!(client.wait_stopped(Duration::from_secs(60)));
    assert!(started.elapsed() < Duration::from_secs(1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_entered_local_addresses_are_kept_and_shown_with_the_announced_and_whether_there_is_a_pin() {
    let (client, dir) = client("local");
    assert_eq!(
        client.set_local_addresses("acct", &["10.1.0.1".to_string()]),
        Err("The account is not on this device".to_string())
    );
    assert!(client.local_addresses("acct").is_none());
    moqui_lib::sync::lock(client.accounts()).put(Account {
        id: "acct".to_string(),
        server: "https://moqui.example.com".to_string(),
        username: "john.doe".to_string(),
        server_local: vec!["192.168.1.5:8443".to_string()],
        ..Default::default()
    });
    client
        .set_local_addresses(
            "acct",
            &[" 10.1.0.1 ".to_string(), String::new(), "10.1.0.1".to_string()],
        )
        .unwrap();
    let shown = client.local_addresses("acct").unwrap();
    assert_eq!(shown["entered"], serde_json::json!(["10.1.0.1"]));
    assert_eq!(shown["announced"], serde_json::json!(["192.168.1.5:8443"]));
    assert_eq!(shown["remembered"], serde_json::json!([]));
    // no pin learned over the public name yet: the addresses are kept but not used
    assert_eq!(shown["pinned"], serde_json::json!(false));
    // signed in again, the pin learned: what was entered is kept
    moqui_lib::sync::lock(client.accounts()).put(Account {
        id: "acct".to_string(),
        server: "https://moqui.example.com".to_string(),
        username: "john.doe".to_string(),
        pins: vec![moqui_lib::tls_pin::hex(&[3; 32])],
        pin_dates: [(moqui_lib::tls_pin::hex(&[3; 32]), crate::lan::now_secs())].into(),
        ..Default::default()
    });
    assert_eq!(
        client.local_addresses("acct").unwrap()["entered"],
        serde_json::json!(["10.1.0.1"])
    );
    assert_eq!(
        client.local_addresses("acct").unwrap()["pinned"],
        serde_json::json!(true)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The account's own comms app is the first, where its screens and what is kept of them are; a link under any it may open is one to a
/// comms screen. A server from before several, or with no calls, has one.
#[test]
fn the_comms_apps_of_an_account_are_those_its_client_config_says() {
    let (client, dir) = client("comms-roots");
    let several = br#"{"calls": {"appRoot": "/qapps/HomeComms", "appRoots": [
        {"path": "/qapps/Comms", "suite": "business"}, {"path": "/qapps/HomeComms", "suite": "home"}]}}"#;
    client.config_seen("a1", several, false);
    assert_eq!(client.comms_roots_of("a1"), ["/qapps/HomeComms", "/qapps/Comms"]);
    assert_eq!(client.comms_root_of("a1"), "/qapps/HomeComms");
    assert_eq!(client.noted_comms_root("a1").as_deref(), Some("/qapps/HomeComms"));
    client.config_seen("a2", br#"{"calls": {"appRoot": "/qapps/Comms"}}"#, false);
    assert_eq!(client.comms_roots_of("a2"), ["/qapps/Comms"]);
    client.config_seen("a3", br#"{"calls": null}"#, false);
    assert_eq!(client.comms_roots_of("a3"), [offline::DEFAULT_COMMS_ROOT]);
    let _ = std::fs::remove_dir_all(&dir);
}
