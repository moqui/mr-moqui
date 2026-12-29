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

//! An app's outbox over its own mesh radio (plans/archive/Chat-Mesh.md §4.7, CM9's exit check, on fake radios): a real
//! server in the test's own process holds the fake radio "HQ" through its mesh adapter (the bridge layer's worker and
//! the mesh coordinator, as in production); an app (moqui-client with its `mesh` feature) signs in by a device key,
//! opens its radio "Mine", and links it by a code sent from the radio. With the server's address out of reach a chat
//! message goes by mesh, is posted once as the user, and is answered with its event; when the address answers again
//! the same operation goes over IP and the server answers it as that message: one message in the room, with the
//! operation's own `clientRef`.

#![cfg(all(unix, feature = "embedded-postgres", feature = "channels"))]

use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_client::account::{Account, RadioSetting};
use moqui_client::app::{Client, ClientHost};
use moqui_client::conf::ClientConf;
use moqui_client::keys::{FileKeyStore, Keys};
use moqui_lib::object::{to_plain_string, Value};
use moqui_mesh::fake::{FakeMesh, FakeRadioConfig};
use serde_json::{json, Value as Json};

const ACCOUNT: &str = "acct";

/// A host with no pages.
struct NoPages;

impl ClientHost for NoPages {
    fn page_account(&self, _page: &str) -> Option<String> {
        Some(ACCOUNT.to_string())
    }

    fn is_shell(&self, _page: &str) -> bool {
        true
    }

    fn notify_pages(&self, _account: &str, _event: &Json) {}

    fn socket_event(&self, _page: &str, _id: u64, _event: &Json) {}

    fn check_key(&self, _account: &Account) {}
}

fn wait_for(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + limit;
    while !done() {
        assert!(Instant::now() < until, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A port nothing listens on.
fn closed_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The account on `server`, its radio kept.
fn point_at(client: &Client, server: &str) {
    let mut accounts = client.accounts().lock().unwrap();
    let mut account = accounts.get(ACCOUNT).cloned().unwrap();
    account.server = server.to_string();
    accounts.put(account);
}

/// The room's messages from john.doe: their `clientRef`s.
fn messages(gate: &crate::common::Gate, room: &str) -> Vec<String> {
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let facade = factory.entity().unwrap();
    let rows = facade
        .find("moqui.chat.ChatEvent")
        .unwrap()
        .eq("chatRoomId", Value::string(room))
        .eq("eventTypeEnumId", Value::string("CetMessage"))
        .list()
        .unwrap();
    rows.values()
        .iter()
        .map(|row| row.get("clientRef").map(to_plain_string).unwrap_or_default())
        .collect()
}

fn op_mesh(client: &Client, id: &str) -> Option<Json> {
    client
        .with_store(ACCOUNT, |store| store.outbox_get(id))
        .flatten()
        .map(|op| serde_json::from_str::<Json>(&op.payload).unwrap()["mesh"].clone())
}

#[test]
#[ignore = "acceptance: an app's outbox by its mesh radio, posted once and deduped when IP returns (Chat-Mesh CM9)"]
fn an_apps_message_goes_by_its_mesh_radio_and_is_one_message_once_ip_returns() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start("mesh-outbox");
    let base = format!("http://{}", gate.server.address());
    let mesh = FakeMesh::new();
    let hq = mesh.add(FakeRadioConfig::named("HQ")).unwrap();
    let mine = mesh.add(FakeRadioConfig::named("Mine")).unwrap();
    mesh.introduce(&hq, &mine);

    // the server's radio, on loopback TCP
    {
        let factory = gate.server.factory();
        let context = factory.new_context();
        let _entered = context.enter();
        let facade = factory.entity().unwrap();
        {
            let _authz = context.disable_authz();
            let now = Value::I64(jiff::Timestamp::now().as_millisecond());
            for (entity, fields) in [
                (
                    "moqui.chat.ChatBridge",
                    vec![
                        ("chatBridgeId", Value::string("MESHT1")),
                        ("typeEnumId", Value::string("CbtMeshCore")),
                        ("adapterName", Value::string("meshcore")),
                        ("name", Value::string("Site radio")),
                        ("statusId", Value::string("CbsNotConnected")),
                        ("configJson", Value::string("{}")),
                        ("createdDate", now),
                    ],
                ),
                (
                    "moqui.chat.MeshRadio",
                    vec![
                        ("meshRadioId", Value::string("MESHR1")),
                        ("chatBridgeId", Value::string("MESHT1")),
                        ("networkEnumId", Value::string("MnMeshCore")),
                        ("connectionKind", Value::string("tcp")),
                        ("tcpHost", Value::string("127.0.0.1")),
                        ("tcpPort", Value::I64(i64::from(hq.port()))),
                        ("strangersEnabled", Value::string("N")),
                    ],
                ),
            ] {
                let mut row = facade.make_value(entity).unwrap();
                for (field, value) in fields {
                    row.set(field, value);
                }
                row.create(&facade).unwrap();
            }
        }
    }
    // the bridge layer's worker starts the new bridge at its next round, as storing a radio wakes it
    moqui_core::service::chat_bridge::wake(gate.server.factory());
    // the bridge layer starts the bridge and the coordinator takes its radio (15-second passes)
    wait_for("the server's radio to be held", Duration::from_secs(120), || {
        hq.has_client()
    });

    // the app, signed in by a device key, with its radio
    let dir = gate.runtime.join("mesh-client");
    let keys = Keys::new(Box::new(FileKeyStore::new(&dir.join("keys"))), "file");
    let client = Arc::new(Client::new(&dir, keys, Box::new(ClientConf::default)).unwrap());
    let key = match moqui_client::login::sign_in(&base, "john.doe", "moqui", "", "Mesh test app").unwrap() {
        moqui_lib::remote_login::SignIn::Key(key) => key,
        other => panic!("no device key: {other:?}"),
    };
    client.keys().set(ACCOUNT, &key).unwrap();
    {
        let mut accounts = client.accounts().lock().unwrap();
        accounts.put(Account {
            id: ACCOUNT.to_string(),
            server: base.clone(),
            username: "john.doe".to_string(),
            user_id: "EX_JOHN_DOE".to_string(),
            radio: Some(RadioSetting {
                kind: "tcp".to_string(),
                path: String::new(),
                host: "127.0.0.1".to_string(),
                port: mine.port(),
                poll: true,
                poll_seconds: 2,
                ..RadioSetting::default()
            }),
            ..Default::default()
        });
        accounts.set_current(ACCOUNT);
        accounts.save().unwrap();
    }
    let host: Arc<dyn ClientHost> = Arc::new(NoPages);
    moqui_client::mesh::start(&client, &host);
    wait_for("the app's radio", Duration::from_secs(20), || mine.has_client());

    // the client config, as the shell reads it: the comms app's root (calls.appRoot) the outbox sends to
    let config = client
        .proxy()
        .send(
            &base,
            Some(&key),
            moqui_client::SHELL_ORIGIN,
            moqui_client::proxy::Request {
                method: "GET".to_string(),
                path: "/qapps/clientConfig".to_string(),
                headers: vec![("Accept".to_string(), "application/json".to_string())],
                body: Vec::new(),
            },
        )
        .unwrap()
        .body()
        .unwrap();
    client.config_seen(ACCOUNT, &config, false);
    // the comms app's screens as the server mounts them (/apps here, where the client config names no calls.appRoot)
    let comms_root = client
        .noted_comms_root(ACCOUNT)
        .filter(|root| root.as_str() != moqui_client::offline::DEFAULT_COMMS_ROOT)
        .unwrap_or_else(|| "/apps/BasicComms".to_string());

    // a form of a page of the app, as the shell sends it
    let post = |path: &str, form: &str| {
        let body = client
            .proxy()
            .send(
                &base,
                Some(&key),
                moqui_client::SHELL_ORIGIN,
                moqui_client::proxy::Request {
                    method: "POST".to_string(),
                    path: path.to_string(),
                    headers: vec![(
                        "Content-Type".to_string(),
                        "application/x-www-form-urlencoded".to_string(),
                    )],
                    body: form.as_bytes().to_vec(),
                },
            )
            .unwrap()
            .body()
            .unwrap();
        String::from_utf8_lossy(&body).into_owned()
    };

    // a room of john.doe's, made in the app's Chat
    let made = post(
        &format!("{comms_root}/Chat/createRoom"),
        "roomTypeEnumId=private&roomName=Ops+by+mesh",
    );
    let room = serde_json::from_str::<Json>(&made)
        .ok()
        .and_then(|made| made["chatRoomId"].as_str().map(str::to_string))
        .unwrap_or_else(|| panic!("no room made: {made}"));

    // the user confirms who they are, as the shell asks before linking; then linked by the code sent from the radio
    let confirmed = post("/ReAuth/password", "password=moqui");
    let confirmed: Json = serde_json::from_str(&confirmed).unwrap();
    assert_eq!(confirmed["reauthenticated"], true, "{confirmed}");
    let linked = moqui_client::mesh::link(&client, host.as_ref(), ACCOUNT).unwrap();
    assert!(
        !linked["chatAddressId"].as_str().unwrap_or_default().is_empty(),
        "{linked}"
    );
    let status = moqui_client::mesh::status(&client, ACCOUNT);
    assert_eq!(status["linked"], true, "{status}");

    // the server's address out of reach: the message goes by mesh
    point_at(&client, &format!("http://127.0.0.1:{}", closed_port()));
    let client_ref = "hmeshoutbox0001";
    let payload = json!({ "clientRef": client_ref, "chatRoomId": room,
        "url": format!("{comms_root}/Chat/send"),
        "params": { "body": "<p>running late</p>" }, "text": "running late" });
    let op =
        moqui_client::sync::outbox::check("chat-send", &payload, &[], moqui_client::sync::outbox::now_ms()).unwrap();
    client
        .with_store(ACCOUNT, |store| moqui_client::sync::outbox::add_kept(store, op))
        .unwrap()
        .unwrap();
    moqui_client::sync::flush::flush_bounded(&client, host.as_ref(), Duration::from_secs(60));
    assert!(
        op_mesh(&client, client_ref).is_some_and(|mesh| mesh["state"] == "sent" || mesh["state"] == "acked"),
        "sent by mesh: {:?}",
        op_mesh(&client, client_ref)
    );
    wait_for("the server's answer", Duration::from_secs(30), || {
        op_mesh(&client, client_ref).is_some_and(|mesh| mesh["state"] == "acked")
    });
    let short = moqui_client::mesh::line::short_ref(client_ref);
    assert_eq!(
        messages(&gate, &room),
        vec![format!("mesh.{short}")],
        "posted once as john.doe"
    );

    // the address answers again: the same operation over IP is that message
    point_at(&client, &base);
    let until = Instant::now() + Duration::from_secs(60);
    while client
        .with_store(ACCOUNT, |store| store.outbox_get(client_ref))
        .flatten()
        .is_some_and(|op| op.state != moqui_client::store::OutboxState::Acked)
    {
        assert!(
            Instant::now() < until,
            "sent over IP: {:?}",
            client.with_store(ACCOUNT, |store| store.outbox_get(client_ref))
        );
        moqui_client::sync::flush::flush_bounded(&client, host.as_ref(), Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(500));
    }
    assert_eq!(
        messages(&gate, &room),
        vec![client_ref.to_string()],
        "one message, with the operation's own clientRef"
    );
    client.shutdown();
}
