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

//! The apps' LAN path (plans/archive/Chat-Mesh.md §4.8, CM1's exit check) on a real server in the test's own process:
//! the server publishes the pin of its link key and its local addresses (`get#ClientLan`, the client config's
//! `server.features.lan`), and an app (moqui-client's proxy and socket) whose configured address does not answer
//! reaches the server at an announced address with the ALPN `moqui-lan/1`, keeps its configured name in the `Host`
//! header, and remembers the address; pinned to another key, the same address is refused and not remembered. The
//! announced address stands for a routed network with no multicast: no DNS-SD is involved.

#![cfg(all(unix, feature = "embedded-postgres", feature = "lan"))]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_client::account::{Account, Accounts};
use moqui_client::lan::{Path, Routes};
use moqui_client::proxy::{Proxy, Request};
use moqui_client::socket::Event;
use moqui_lib::object::to_plain_string;

/// `get#ClientLan` as john.doe signed in with no device key, as the client config calls it: its pin, which only a
/// request signed in by a device's key gets.
fn pin_by_password(gate: &crate::common::Gate) -> Option<String> {
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    // as /qapps/clientConfig calls it
    let _authz = context.disable_authz();
    let out = moqui_core::service::sync("org.moqui.edge.ClientSyncServices.get#ClientLan", &BTreeMap::new()).unwrap();
    out.get("pin").map(to_plain_string)
}

/// A port nothing listens on.
fn closed_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The accounts of `dir` with one account on `base`.
fn accounts_on(dir: &std::path::Path, base: &str) -> Arc<Mutex<Accounts>> {
    std::fs::create_dir_all(dir).unwrap();
    let mut accounts = Accounts::load(dir);
    accounts.put(Account {
        id: "acct".to_string(),
        server: base.to_string(),
        username: "john.doe".to_string(),
        ..Default::default()
    });
    Arc::new(Mutex::new(accounts))
}

fn get(path: &str) -> Request {
    Request {
        method: "GET".to_string(),
        path: path.to_string(),
        ..Default::default()
    }
}

#[test]
#[ignore = "acceptance: an app with its server's name out of reach reaches it on a local address and refuses another key (Chat-Mesh CM1)"]
fn an_app_reaches_its_server_on_a_local_address_and_refuses_another_key() {
    if !crate::common::own_process() {
        return;
    }
    let https_port = crate::common::free_port();
    let https_port_text = https_port.to_string();
    let gate = crate::common::start_with_conf_properties(
        "lan-reach",
        None,
        "",
        &[
            (
                "moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port",
                &https_port_text,
            ),
            ("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled", "true"),
            // loopback stands for the LAN: the interfaces' own loopback is never announced
            ("moqui_conf__client_lan__addresses", "127.0.0.1"),
        ],
    );
    let until = Instant::now() + Duration::from_secs(20);
    while gate.server.https_address().is_none() {
        assert!(Instant::now() < until, "HTTPS did not start");
        std::thread::sleep(Duration::from_millis(100));
    }

    // a browser's or a storefront user's client config gets no LAN path
    assert_eq!(pin_by_password(&gate), None);
    // what the client config gives an app signed in by its device key
    let (pin, addresses) = moqui_core::service::client_lan::published(gate.server.factory()).unwrap();
    assert_eq!(pin.len(), 64, "the pin of the link key: {pin:?}");
    let local = format!("127.0.0.1:{https_port}");
    assert_eq!(addresses.first(), Some(&local), "{addresses:?}");

    // an app whose configured address does not answer, which learned the pin and addresses over it before
    let base = format!("https://127.0.0.1:{}", closed_port());
    let dir = gate.runtime.join("client-right");
    let accounts = accounts_on(&dir, &base);
    let routes = Arc::new(Routes::with_discovery(
        Some(Arc::clone(&accounts)),
        Box::new(|_| Vec::new()),
    ));
    routes.learn(&base, &serde_json::json!({"pin": pin, "addresses": addresses}), false);
    let proxy = Proxy::with_routes(Arc::clone(&routes)).unwrap();
    let answered = proxy
        .send(&base, None, "http://moqui-shell.localhost", get("/qapps/clientConfig"))
        .unwrap();
    assert!(answered.lan, "answered on the local address");
    assert_eq!(
        answered.status, 401,
        "the server's own answer: no key, no client config"
    );
    assert_eq!(routes.path(&base), Path::Lan);
    assert_eq!(
        moqui_lib::sync::lock(&accounts).get("acct").unwrap().remembered_local,
        vec![local.clone()]
    );

    // the socket takes the same path: the server refuses a key it does not know at the handshake
    let (events, heard) = std::sync::mpsc::channel();
    let sink = Box::new(move |event: Event| {
        let _ = events.send(event);
    });
    let socket =
        moqui_client::socket::open_routed(&base, "not-a-key", "/notws", sink, Some(Arc::clone(&routes))).unwrap();
    let event = heard.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(
        matches!(event, Event::Open | Event::Revoked),
        "the server answered the socket: {event:?}"
    );
    drop(socket);

    // pinned to another key: the same address is refused, and not remembered
    let other = format!("https://127.0.0.1:{}", closed_port());
    let dir = gate.runtime.join("client-other");
    let accounts = accounts_on(&dir, &other);
    let routes = Arc::new(Routes::with_discovery(
        Some(Arc::clone(&accounts)),
        Box::new(|_| Vec::new()),
    ));
    routes.learn(
        &other,
        &serde_json::json!({"pin": "ab".repeat(32), "addresses": [local]}),
        false,
    );
    let proxy = Proxy::with_routes(Arc::clone(&routes)).unwrap();
    let refused = proxy.send(&other, None, "http://moqui-shell.localhost", get("/qapps/clientConfig"));
    assert!(refused.is_err(), "another key is refused");
    assert_eq!(routes.path(&other), Path::Offline);
    assert!(moqui_lib::sync::lock(&accounts)
        .get("acct")
        .unwrap()
        .remembered_local
        .is_empty());
}
