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

//! The mesh path on fake radios (moqui-mesh's fake mesh): an app's radio and the server's, whose part a thread here
//! plays as the server's adapter does (the app's line posted once by its ref and answered with its event; a link code;
//! a followed room's line sent), and an outbox flushed with IP down and then up.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_mesh::fake::{FakeMesh, FakeRadio, FakeRadioConfig};
use moqui_mesh::link::TcpConnector;
use moqui_mesh::meshcore::{ConnectOptions, Connection, MeshCore, PrefixMatch};
use moqui_mesh::{MeshEvent, MeshNetwork, NodeKey};
use serde_json::{json, Value};

use super::line::{command_mac, short_ref};
use super::*;
use crate::account::{Account, RadioSetting};
use crate::conf::ClientConf;
use crate::keys::{FileKeyStore, Keys};
use crate::login::ServerSync;
use crate::offline::DEFAULT_COMMS_ROOT;
use crate::store::{ChatEvent, EventPage, OutboxOp, OutboxState};
use crate::sync::flush::{flush, AccountStore, Job, Sent, Transport};
use crate::sync::outbox::CHAT_SEND;

const ACCOUNT: &str = "acct";

/// What the fake server holds: its events (room, text, clientRef), each once by its `clientRef` (or its `mesh.<ref>`
/// form), and the raw lines its radio got.
#[derive(Default)]
struct Events {
    list: Vec<(String, String, String)>,
    lines: Vec<String>,
    /// The sender timestamps of the lines.
    stamps: Vec<u32>,
    /// The references of the filed messages.
    references: Vec<String>,
    /// Filed direct messages by (room, sender key, stamp, text).
    filed: Vec<(String, String, i64, String)>,
}

impl Events {
    /// The event of a `clientRef` (whole or short), as `send#Message` finds a send tried again.
    fn find(&self, room: &str, client_ref: &str) -> Option<usize> {
        let short = format!("mesh.{}", short_ref(client_ref));
        self.list
            .iter()
            .position(|(at, _, kept)| at == room && (kept == client_ref || *kept == short))
    }

    fn post(&mut self, room: &str, text: &str, client_ref: &str) -> (i64, bool) {
        if let Some(at) = self
            .list
            .iter()
            .position(|(r, _, kept)| r == room && kept == client_ref)
        {
            return (i64::try_from(at).unwrap() + 1, true);
        }
        self.list
            .push((room.to_string(), text.to_string(), client_ref.to_string()));
        (i64::try_from(self.list.len()).unwrap(), false)
    }
}

/// The server's radio's part, played on its fake radio: the app's line posted (`mesh.<ref>`) and answered, a link code
/// answered and the key linked.
struct FakeServer {
    core: Arc<MeshCore>,
    events: Arc<Mutex<Events>>,
    linked: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn connect(radio: &FakeRadio) -> MeshCore {
    let core = MeshCore::new(Connection::start(
        TcpConnector::new("127.0.0.1", radio.port()),
        ConnectOptions {
            backoff_min: Duration::from_millis(50),
            ..ConnectOptions::default()
        },
    ));
    wait_for("the server's radio to connect", || {
        core.is_connected() && core.identity().is_some()
    });
    core
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "waited too long for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl FakeServer {
    /// `rooms` maps a tag of the app's follows to its room.
    fn start(radio: &FakeRadio, rooms: HashMap<i64, String>) -> FakeServer {
        let core = Arc::new(connect(radio));
        let events = Arc::new(Mutex::new(Events::default()));
        let linked = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (serving, kept, link, stopped) = (
            Arc::clone(&core),
            Arc::clone(&events),
            Arc::clone(&linked),
            Arc::clone(&stop),
        );
        std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                let Some(MeshEvent::Direct {
                    from, text, sent_at, ..
                }) = serving.next_event(Duration::from_millis(50))
                else {
                    continue;
                };
                let prefix: [u8; 6] = from.0.as_slice().try_into().unwrap();
                let Ok(PrefixMatch::One(contact)) = serving.resolve_prefix(&prefix) else {
                    continue;
                };
                let key = NodeKey(contact.key.0.to_vec());
                kept.lock().unwrap().lines.push(text.clone());
                kept.lock().unwrap().stamps.push(sent_at);
                let answer = if let Some(code) = text.strip_prefix("link ") {
                    link.store(true, Ordering::Relaxed);
                    format!("Linked to John Doe. Send help for what you can do here ({code})")
                } else {
                    let (first, said) = text.split_once(' ').unwrap();
                    let (room, reference) = first.split_once('~').unwrap();
                    let (tag, room) = match room.strip_prefix('#') {
                        Some(id) => (7, id.to_string()),
                        None => {
                            let tag: i64 = room.parse().unwrap();
                            (tag, rooms[&tag].clone())
                        }
                    };
                    let said = said.split(" ~").next().unwrap();
                    let (seq, _) = kept.lock().unwrap().post(&room, said, &format!("mesh.{reference}"));
                    format!("~{reference} {seq} {tag}")
                };
                let _ = serving.send_direct(&key, &answer, 0, 0);
            }
        });
        FakeServer {
            core,
            events,
            linked,
            stop,
        }
    }

    /// The lines its radio got, once there are `count`.
    fn lines(&self, count: usize) -> Vec<String> {
        wait_for("the server's radio to get the lines", || {
            self.events.lock().unwrap().lines.len() >= count
        });
        self.events.lock().unwrap().lines.clone()
    }

    /// A followed room's line to the app's radio.
    fn say(&self, to: &FakeRadio, line: &str) {
        let key = NodeKey(to.public_key().0.to_vec());
        self.core.send_direct(&key, line, 0, 0).unwrap();
    }
}

/// The server over IP: down, or up with the chat send taken once by its `clientRef` and the filing deduped.
struct Ip {
    up: AtomicBool,
    events: Arc<Mutex<Events>>,
    config: Mutex<Value>,
    /// The config once the flag is set (the server's radio linked the key).
    linked: Mutex<Option<(Arc<AtomicBool>, Value)>>,
    command_key: Mutex<Option<Value>>,
}

impl Ip {
    fn new(events: &Arc<Mutex<Events>>) -> Ip {
        Ip {
            up: AtomicBool::new(false),
            events: Arc::clone(events),
            config: Mutex::new(Value::Null),
            linked: Mutex::new(None),
            command_key: Mutex::new(None),
        }
    }
}

fn form(body: &[u8]) -> HashMap<String, String> {
    url::form_urlencoded::parse(body).into_owned().collect()
}

impl Transport for Ip {
    fn post(&self, path: &str, _content_type: &str, body: Vec<u8>) -> Sent {
        if !self.up.load(Ordering::Relaxed) {
            return Sent::Offline;
        }
        let params = form(&body);
        let answer = if path.ends_with("/Chat/send") {
            let mut events = self.events.lock().unwrap();
            let room = &params["chatRoomId"];
            let client_ref = &params["clientRef"];
            match events.find(room, client_ref) {
                Some(at) => {
                    let seq = i64::try_from(at).unwrap() + 1;
                    json!({ "eventSeq": seq, "event": { "eventSeq": seq, "clientRef": client_ref }, "duplicate": true })
                }
                None => {
                    let (seq, _) = events.post(room, &params["body"], client_ref);
                    json!({ "eventSeq": seq, "event": { "eventSeq": seq, "clientRef": client_ref } })
                }
            }
        } else if path == crate::sync::flush::MESH_FILE_PATH {
            let items: Vec<Value> = serde_json::from_str(&params["messagesJson"]).unwrap();
            let mut events = self.events.lock().unwrap();
            let results: Vec<Value> = items
                .iter()
                .map(|item| {
                    let filed = (
                        item["chatRoomId"].as_str().unwrap().to_string(),
                        item["senderKey"].as_str().unwrap().to_string(),
                        item["senderStamp"].as_i64().unwrap(),
                        item["text"].as_str().unwrap().to_string(),
                    );
                    // once by the message, or by its reference (a peer's message tried again)
                    let reference = item["reference"].as_str().map(str::to_string);
                    if events.filed.contains(&filed)
                        || reference
                            .as_ref()
                            .is_some_and(|reference| events.references.contains(reference))
                    {
                        return json!({ "outcome": "duplicate", "eventSeq": 1 });
                    }
                    events.references.extend(reference);
                    events.filed.push(filed.clone());
                    let reference = format!("filed.{}", events.filed.len());
                    let (seq, _) = events.post(&filed.0, &filed.3, &reference);
                    json!({ "outcome": "filed", "eventSeq": seq })
                })
                .collect();
            json!({ "resultList": results })
        } else if path == "/qapps/meshLinkCode" {
            json!({ "linkCode": "12345678" })
        } else if path == "/qapps/meshCommandKey" {
            self.command_key
                .lock()
                .unwrap()
                .clone()
                .unwrap_or(json!({ "reasonCode": "reauthRequired" }))
        } else {
            return Sent::Answer(404, Vec::new());
        };
        Sent::Answer(200, answer.to_string().into_bytes())
    }

    fn get(&self, path: &str) -> Sent {
        if !self.up.load(Ordering::Relaxed) {
            return Sent::Offline;
        }
        if path == "/qapps/clientConfig" {
            let mesh = match &*self.linked.lock().unwrap() {
                Some((flag, linked)) if flag.load(Ordering::Relaxed) => linked.clone(),
                _ => self.config.lock().unwrap().clone(),
            };
            return Sent::Answer(
                200,
                json!({ "server": { "features": { "mesh": mesh } } })
                    .to_string()
                    .into_bytes(),
            );
        }
        Sent::Answer(404, Vec::new())
    }
}

/// A host that counts what its pages were told.
#[derive(Default)]
struct Pages {
    told: Mutex<Vec<Value>>,
}

impl ClientHost for Pages {
    fn page_account(&self, _page: &str) -> Option<String> {
        Some(ACCOUNT.to_string())
    }

    fn is_shell(&self, _page: &str) -> bool {
        true
    }

    fn notify_pages(&self, _account: &str, event: &Value) {
        self.told.lock().unwrap().push(event.clone());
    }

    fn socket_event(&self, _page: &str, _id: u64, _event: &Value) {}

    fn check_key(&self, _account: &Account) {}
}

/// An app: a client whose account has `radio` as its radio, with `mesh` as its server's mesh config.
struct App {
    client: Arc<Client>,
    dir: std::path::PathBuf,
}

impl Drop for App {
    fn drop(&mut self) {
        self.client.shutdown();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn hex_of(radio: &FakeRadio) -> String {
    NodeKey(radio.public_key().0.to_vec()).to_hex()
}

fn app(name: &str, radio: &FakeRadio, mesh: &Value, poll: bool) -> App {
    let dir = std::env::temp_dir().join(format!("moqui-client-mesh-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let keys = Keys::new(Box::new(FileKeyStore::new(&dir.join("keys"))), "file");
    let client = Arc::new(Client::new(&dir, keys, Box::new(ClientConf::default)).unwrap());
    {
        let mut accounts = client.accounts().lock().unwrap();
        accounts.put(Account {
            id: ACCOUNT.to_string(),
            server: "https://server.invalid".to_string(),
            username: "john.doe".to_string(),
            radio: Some(RadioSetting {
                kind: "tcp".to_string(),
                path: String::new(),
                host: "127.0.0.1".to_string(),
                port: radio.port(),
                poll,
                poll_seconds: 1,
                ..RadioSetting::default()
            }),
            ..Default::default()
        });
        accounts.save().unwrap();
    }
    config_seen(&client, ACCOUNT, mesh);
    // signed in: a radio is opened only for an account with its device key here
    client.keys().set(ACCOUNT, "test-device-key").unwrap();
    let host: Arc<dyn ClientHost> = Arc::new(Pages::default());
    start(&client, &host);
    let link = client.mesh.link_of(ACCOUNT).expect("the radio is open");
    wait_for("the app's radio to connect", || {
        link.core.is_connected() && link.own_key().is_some()
    });
    App { client, dir }
}

/// A server's mesh config: its radio, the app's radio linked, and the app's follows `(tag, room)`.
fn mesh_config(server: &str, app: &str, follows: &[(i64, &str)], peers: Value) -> Value {
    json!({
        "radios": [{ "key": server, "name": "HQ" }],
        "addresses": [{ "chatAddressId": "A1", "key": app, "name": "Mine", "hasCommandKey": false }],
        "follows": follows.iter().map(|(tag, room)| json!({ "key": app, "tag": tag, "chatRoomId": room,
            "roomName": format!("Room {room}") })).collect::<Vec<_>>(),
        "peers": peers,
        "directMax": 160,
    })
}

fn queue(app: &App, id: &str, room: &str, text: &str) {
    let payload = json!({ "clientRef": id, "chatRoomId": room, "url": format!("{DEFAULT_COMMS_ROOT}/Chat/send"),
        "params": { "body": format!("<p>{text}</p>") }, "text": text });
    app.client
        .with_store(ACCOUNT, |store| {
            store.outbox_add(&OutboxOp::new(id, CHAT_SEND, room, &payload.to_string()))
        })
        .unwrap()
        .unwrap();
}

fn op(app: &App, id: &str) -> Option<OutboxOp> {
    app.client.with_store(ACCOUNT, |store| store.outbox_get(id)).unwrap()
}

fn mesh_of(app: &App, id: &str) -> Value {
    op(app, id).map_or(Value::Null, |op| {
        serde_json::from_str::<Value>(&op.payload).unwrap()["mesh"].clone()
    })
}

/// One pass of the outbox at `now`, with the server reached by `ip` and the app's radio as its mesh path.
fn pass(app: &App, ip: &Ip, now: i64) {
    pass_until(app, ip, now, None);
}

/// [`pass`], bounded by `until` as a background run is.
fn pass_until(app: &App, ip: &Ip, now: i64, until: Option<i64>) {
    let store = AccountStore {
        client: &app.client,
        id: ACCOUNT,
    };
    let mesh = sender(&app.client, ACCOUNT);
    let clock = move || now;
    flush(&Job {
        transport: ip,
        store: &store,
        comms_root: DEFAULT_COMMS_ROOT.to_string(),
        now: &clock,
        claimed: &|| {},
        server: ServerSync::default(),
        until,
        mesh: mesh.as_deref(),
    });
}

fn later() -> i64 {
    crate::store::now_ms() + 10 * 60 * 1000
}

#[test]
fn a_send_with_no_ip_goes_by_mesh_and_is_one_event_once_ip_returns() {
    let mesh = FakeMesh::new();
    let (hq, mine) = (
        mesh.add(FakeRadioConfig::named("HQ")).unwrap(),
        mesh.add(FakeRadioConfig::named("Mine")).unwrap(),
    );
    mesh.introduce(&hq, &mine);
    let server = FakeServer::start(&hq, HashMap::from([(1, "R1".to_string())]));
    let app = app(
        "send",
        &mine,
        &mesh_config(&hex_of(&hq), &hex_of(&mine), &[(1, "R1")], json!([])),
        true,
    );
    let ip = Ip::new(&server.events);

    queue(&app, "c1", "R1", "running late");
    queue(&app, "c2", "R9", "at the gate");
    pass(&app, &ip, crate::store::now_ms());
    // both went by mesh: R1 by its tag, R9 (not followed) by its id; neither held up by the other's room
    let lines = server.lines(2);
    assert_eq!(
        lines,
        vec![
            format!("1~{} running late", short_ref("c1")),
            format!("#R9~{} at the gate", short_ref("c2"))
        ]
    );
    for id in ["c1", "c2"] {
        assert_eq!(
            op(&app, id).unwrap().state,
            OutboxState::Retry,
            "{id} waits for IP all the same"
        );
    }
    // the server's answers come back as the events' numbers, and R9's tag is learned
    wait_for("the server's answers", || {
        mesh_of(&app, "c1")["state"] == "acked" && mesh_of(&app, "c2")["state"] == "acked"
    });
    assert_eq!(mesh_of(&app, "c1")["eventSeq"], 1);
    assert_eq!(mesh_of(&app, "c2")["eventSeq"], 2);
    assert_eq!(
        app.client
            .mesh
            .link_of(ACCOUNT)
            .unwrap()
            .config()
            .tag_of(&hex_of(&mine), "R9"),
        Some(7)
    );
    // a pass while still offline sends nothing again by mesh
    pass(&app, &ip, later());
    assert_eq!(server.events.lock().unwrap().lines.len(), 2);

    // IP returns: the same operations go with their clientRefs, answered as the messages the lines posted
    ip.up.store(true, Ordering::Relaxed);
    pass(&app, &ip, later() + 60_000);
    for id in ["c1", "c2"] {
        // acknowledged, and past its keep at this pass's clock
        let state = op(&app, id).map(|op| op.state);
        assert!(
            state.is_none_or(|state| state == OutboxState::Acked),
            "{id} answered over IP: {state:?}"
        );
    }
    assert_eq!(
        server.events.lock().unwrap().list.len(),
        2,
        "one event each, not doubled"
    );
}

#[test]
fn what_is_not_carried_says_so_and_the_limit_is_the_line_s() {
    let mesh = FakeMesh::new();
    let (hq, mine) = (
        mesh.add(FakeRadioConfig::named("HQ")).unwrap(),
        mesh.add(FakeRadioConfig::named("Mine")).unwrap(),
    );
    mesh.introduce(&hq, &mine);
    let server = FakeServer::start(&hq, HashMap::from([(1, "R1".to_string())]));
    let app = app(
        "limit",
        &mine,
        &mesh_config(&hex_of(&hq), &hex_of(&mine), &[(1, "R1")], json!([])),
        true,
    );
    let ip = Ip::new(&server.events);
    let send = sender(&app.client, ACCOUNT).unwrap();
    let try_send = |payload: Value| {
        let op = OutboxOp::new("x1", CHAT_SEND, "R1", &payload.to_string());
        send.send(&op, &payload)
    };
    // 147 bytes is the most a message to room 1 carries: `1~<ref> ` takes 13 of 160
    let most = "a".repeat(147);
    assert!(try_send(json!({ "chatRoomId": "R1", "text": most })).is_ok());
    assert_eq!(
        try_send(json!({ "chatRoomId": "R1", "text": format!("{most}b") })),
        Err("Too long for the mesh: 148 of 147 bytes".to_string())
    );
    assert_eq!(
        try_send(json!({ "chatRoomId": "R1", "text": "secret", "sealed": true })),
        Err("This room is end-to-end encrypted: it is not carried on the mesh".to_string())
    );
    assert_eq!(
        try_send(json!({ "chatRoomId": "R1", "text": "see this", "hasFiles": true })),
        Err("A message with files waits for the connection".to_string())
    );
    // the outbox says why an operation did not go by mesh
    queue(&app, "long", "R1", &"b".repeat(200));
    pass(&app, &ip, crate::store::now_ms());
    let long = op(&app, "long").unwrap();
    assert_eq!(long.state, OutboxState::Retry);
    assert_eq!(
        long.error.as_deref(),
        Some("Not by mesh: Too long for the mesh: 200 of 147 bytes")
    );
    assert!(mesh_of(&app, "long").is_null());
}

#[test]
fn a_followed_room_s_lines_are_kept_by_mesh_and_replaced_at_the_next_sync() {
    let mesh = FakeMesh::new();
    let (hq, mine) = (
        mesh.add(FakeRadioConfig::named("HQ")).unwrap(),
        mesh.add(FakeRadioConfig::named("Mine")).unwrap(),
    );
    mesh.introduce(&hq, &mine);
    let server = FakeServer::start(&hq, HashMap::new());
    let app = app(
        "receive",
        &mine,
        &mesh_config(&hex_of(&hq), &hex_of(&mine), &[(1, "R1"), (0, "N1")], json!([])),
        true,
    );
    server.say(&mine, "1 Bob Brown: the gate is open");
    server.say(&mine, "1 2/2 and closes at six");
    server.say(&mine, "0 jobs: 3 waiting");
    server.say(&mine, "4 Ann: a room it does not know");
    let messages = |room: &str| {
        app.client
            .with_store(ACCOUNT, |store| store.mesh_messages(Some(room)))
            .unwrap()
    };
    wait_for("the lines", || messages("R1").len() == 2 && messages("N1").len() == 1);
    let first = &messages("R1")[0];
    assert_eq!(
        (first.sender_name.as_str(), first.text.as_str()),
        ("Bob Brown", "the gate is open")
    );
    assert_eq!(first.source, crate::store::MESH_SERVER);
    // the node's answer has no sender: the room's name stands for it
    assert_eq!(messages("N1")[0].sender_name, "Room N1");
    assert!(status(&app.client, ACCOUNT)["serverHeardMs"].as_i64().is_some());

    // its event read at the sync replaces the line
    let event = |seq: i64, text: &str| ChatEvent {
        chat_room_id: "R1".to_string(),
        event_seq: seq,
        event: json!({ "eventSeq": seq, "type": "message", "bodyText": text }).to_string(),
        thread_seq: None,
    };
    app.client
        .with_store(ACCOUNT, |store| store.put_chat_events(&[event(5, "the gate is open")]))
        .unwrap()
        .unwrap();
    assert_eq!(messages("R1").len(), 1, "the line its event stands for went");
    // the room's latest page read from the server: what its radio sent before is among it
    let page = EventPage {
        limit: 50,
        ..EventPage::default()
    };
    app.client
        .with_store(ACCOUNT, |store| {
            store.put_chat_page("R1", &page, &[event(6, "and closes at six, and more")], false, false)
        })
        .unwrap()
        .unwrap();
    assert!(messages("R1").is_empty());
}

#[test]
fn a_line_whose_sender_two_contacts_could_be_is_left_out() {
    let mesh = FakeMesh::new();
    let (hq, mine) = (
        mesh.add(FakeRadioConfig::named("HQ")).unwrap(),
        mesh.add(FakeRadioConfig::named("Mine")).unwrap(),
    );
    mesh.introduce(&hq, &mine);
    // a contact whose key starts as the server's radio's
    let mut twin = hq.contact();
    twin.key.0[31] ^= 0xff;
    twin.name = "Twin".to_string();
    let twin_key = twin.key;
    mine.add_contact(twin);
    let server = FakeServer::start(&hq, HashMap::new());
    let app = app(
        "twin",
        &mine,
        &mesh_config(&hex_of(&hq), &hex_of(&mine), &[(1, "R1")], json!([])),
        true,
    );
    let texts = || {
        app.client
            .with_store(ACCOUNT, |store| store.mesh_messages(Some("R1")))
            .unwrap()
            .into_iter()
            .map(|message| message.text)
            .collect::<Vec<_>>()
    };
    let link = app.client.mesh.link_of(ACCOUNT).unwrap();
    let prefix = NodeKey(hq.public_key().0[..6].to_vec());
    assert_eq!(
        link.core.resolve_sender(&prefix),
        Ok(moqui_mesh::SenderMatch::Ambiguous)
    );
    server.say(&mine, "1 Bob Brown: from whom?");
    wait_for("the line to be read", || mine.waiting() == 0);
    // the radio's status says that one was left out
    wait_for("the mark", || {
        link.status(&link.config())["sharedPrefixMs"].as_i64().is_some()
    });
    // the other gone, the server's radio is known by its prefix again
    mine.delete_contact(&twin_key);
    wait_for("the contact to go", || {
        matches!(
            link.core.resolve_sender(&prefix),
            Ok(moqui_mesh::SenderMatch::One { .. })
        )
    });
    server.say(&mine, "1 Bob Brown: from the server");
    wait_for("the server's line", || !texts().is_empty());
    assert!(texts().contains(&"from the server".to_string()));
    assert!(!texts().contains(&"from whom?".to_string()), "{:?}", texts());
}

#[test]
fn two_apps_with_no_server_send_by_mesh_and_file_it_once() {
    let mesh = FakeMesh::new();
    let quick = |name: &str| FakeRadioConfig {
        ack_timeout_ms: 200,
        ..FakeRadioConfig::named(name)
    };
    let (ann, bob) = (mesh.add(quick("Ann")).unwrap(), mesh.add(quick("Bob")).unwrap());
    mesh.introduce(&ann, &bob);
    // the server's radio is out of range: no radio on the mesh has its key
    let away = "ab".repeat(32);
    let ann_config = mesh_config(
        &away,
        &hex_of(&ann),
        &[],
        json!([{ "chatRoomId": "D1", "userId": "BOB", "name": "Bob",
        "keys": [hex_of(&bob)] }]),
    );
    let bob_config = mesh_config(
        &away,
        &hex_of(&bob),
        &[],
        json!([{ "chatRoomId": "D1", "userId": "ANN", "name": "Ann",
        "keys": [hex_of(&ann)] }]),
    );
    let (ann_app, bob_app) = (app("ann", &ann, &ann_config, true), app("bob", &bob, &bob_config, true));
    let events = Arc::new(Mutex::new(Events::default()));
    let (ann_ip, bob_ip) = (Ip::new(&events), Ip::new(&events));

    queue(&ann_app, "d1", "D1", "hello Bob");
    pass(&ann_app, &ann_ip, crate::store::now_ms());
    let went = mesh_of(&ann_app, "d1");
    assert_eq!(
        went["state"], "peer",
        "no acknowledgement from the server's radio: to Bob's"
    );
    assert_eq!(went["peerKey"], hex_of(&bob));
    assert_eq!(
        op(&ann_app, "d1").unwrap().error.as_deref(),
        Some("Sent by mesh to Bob: filed when the server can be reached")
    );
    let heard = || {
        bob_app
            .client
            .with_store(ACCOUNT, |store| store.mesh_messages(Some("D1")))
            .unwrap()
    };
    wait_for("Bob's app to hear it", || heard().len() == 1);
    let message = &heard()[0];
    assert_eq!(
        (message.sender_name.as_str(), message.text.as_str()),
        ("Ann", "hello Bob")
    );
    assert_eq!(message.source, crate::store::MESH_PEER);
    assert_eq!(message.sent_at, went["sentAt"].as_i64().unwrap());
    // its reference came first in the text (`~<ref> hello Bob`), for the filings
    assert_eq!(message.reference.as_deref(), Some(short_ref("d1").as_str()));

    // IP returns: Bob's app files what it heard, Ann's what it sent; one message in the room
    bob_ip.up.store(true, Ordering::Relaxed);
    pass(&bob_app, &bob_ip, later());
    assert!(heard().is_empty(), "filed, so no longer kept here");
    ann_ip.up.store(true, Ordering::Relaxed);
    pass(&ann_app, &ann_ip, later());
    assert!(op(&ann_app, "d1").is_none(), "filed: done");
    let events = events.lock().unwrap();
    assert_eq!(events.filed.len(), 1);
    assert_eq!(events.list.len(), 1, "filed once though both sides filed it");
    assert_eq!(events.filed[0].1, hex_of(&ann), "filed by its sender's key");
    assert_eq!(
        events.references,
        vec![short_ref("d1")],
        "both filings named one message"
    );
}

#[test]
fn a_polling_radio_reads_what_waits_without_being_told() {
    let mesh = FakeMesh::new();
    let (hq, mine, other) = (
        mesh.add(FakeRadioConfig::named("HQ")).unwrap(),
        mesh.add(FakeRadioConfig::named("Mine")).unwrap(),
        mesh.add(FakeRadioConfig::named("Other")).unwrap(),
    );
    mesh.introduce_all();
    let config = mesh_config(&hex_of(&hq), &hex_of(&mine), &[(1, "R1")], json!([]));
    let config_other = mesh_config(&hex_of(&hq), &hex_of(&other), &[(1, "R1")], json!([]));
    let polling = app("polling", &mine, &config, true);
    let not_polling = app("still", &other, &config_other, false);
    // past their reads at connect
    std::thread::sleep(Duration::from_millis(500));
    let messages = |app: &App| {
        app.client
            .with_store(ACCOUNT, |store| store.mesh_messages(Some("R1")))
            .unwrap()
    };
    // the radios' "messages waiting" pushes lost
    mine.queue_direct_quietly(&hq.public_key(), 100, "1 Bob: quietly");
    other.queue_direct_quietly(&hq.public_key(), 100, "1 Bob: quietly");
    wait_for("the polling radio to read it", || messages(&polling).len() == 1);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        messages(&not_polling).is_empty(),
        "a radio that does not poll waits to be told"
    );
    assert_eq!(other.waiting(), 1);
}

#[test]
fn a_command_to_the_node_carries_the_mac_and_its_counter_is_kept() {
    let mesh = FakeMesh::new();
    let (hq, mine) = (
        mesh.add(FakeRadioConfig::named("HQ")).unwrap(),
        mesh.add(FakeRadioConfig::named("Mine")).unwrap(),
    );
    mesh.introduce(&hq, &mine);
    let server = FakeServer::start(&hq, HashMap::from([(0, "N1".to_string())]));
    let app = app(
        "mac",
        &mine,
        &mesh_config(&hex_of(&hq), &hex_of(&mine), &[(0, "N1")], json!([])),
        true,
    );
    let ip = Ip::new(&server.events);
    let key: Vec<u8> = (0_u8..32).collect();
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &key);
    app.client.keys().set(&command_key_entry(ACCOUNT), &encoded).unwrap();

    queue(&app, "n1", "N1", "status");
    queue(&app, "n2", "N1", "jobs");
    pass(&app, &ip, crate::store::now_ms());
    let lines = server.lines(2);
    let line = |id: &str, text: &str| format!("0~{} {text}", short_ref(id));
    assert_eq!(
        lines,
        vec![
            format!(
                "{} ~1.{}",
                line("n1", "status"),
                command_mac(&key, 1, &line("n1", "status"))
            ),
            format!(
                "{} ~2.{}",
                line("n2", "jobs"),
                command_mac(&key, 2, &line("n2", "jobs"))
            ),
        ]
    );
    let counter = app
        .client
        .with_store(ACCOUNT, |store| store.mesh_state(COUNTER_STATE))
        .unwrap();
    assert_eq!(counter.as_deref(), Some("2"), "kept in the store, rising");
}

#[test]
fn linking_sends_the_code_from_the_radio_and_keeps_the_command_key() {
    let mesh = FakeMesh::new();
    let (hq, mine) = (
        mesh.add(FakeRadioConfig::named("HQ")).unwrap(),
        mesh.add(FakeRadioConfig::named("Mine")).unwrap(),
    );
    // the server's radio has the app's only from its advert
    hq.add_contact(mine.contact());
    let server = FakeServer::start(&hq, HashMap::new());
    let unlinked =
        json!({ "radios": [{ "key": hex_of(&hq), "name": "HQ" }], "addresses": [], "follows": [], "peers": [] });
    let app = app("link", &mine, &unlinked, true);
    let ip = Ip::new(&server.events);
    ip.up.store(true, Ordering::Relaxed);
    *ip.config.lock().unwrap() = unlinked.clone();
    *ip.command_key.lock().unwrap() = Some(json!({ "commandKey": "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8" }));
    // the server lists the address once its radio heard the code
    let linked = mesh_config(&hex_of(&hq), &hex_of(&mine), &[], json!([]));
    *ip.linked.lock().unwrap() = Some((Arc::clone(&server.linked), linked));
    let answer = link::link_by(&app.client, ACCOUNT, &ip).unwrap();
    assert_eq!(answer["chatAddressId"], "A1");
    assert_eq!(answer["commandKey"], "kept");
    assert_eq!(server.lines(1), vec!["link 12345678".to_string()]);
    assert!(app.client.keys().get(&command_key_entry(ACCOUNT)).is_some());
    assert_eq!(status(&app.client, ACCOUNT)["linked"], true);

    // a new device key: the command key made with the one before goes, the radio stays linked
    key_replaced(&app.client, ACCOUNT);
    assert!(app.client.keys().get(&command_key_entry(ACCOUNT)).is_none());
    assert_eq!(status(&app.client, ACCOUNT)["linked"], true);

    // with no strong sign-in it links all the same, with no command key
    *ip.command_key.lock().unwrap() = Some(json!({ "reasonCode": "reauthRequired" }));
    let again = link::link_by(&app.client, ACCOUNT, &ip).unwrap();
    assert_eq!(again["commandKey"], "reauthRequired");
}

#[test]
fn the_radio_s_key_is_kept_here_and_given_back() {
    let radio = FakeRadio::standalone(FakeRadioConfig::named("Mine")).unwrap();
    let app = app("custody", &radio, &json!({}), false);
    keep_key(&app.client, ACCOUNT).unwrap();
    let kept = app.client.keys().get(&radio_key_entry(ACCOUNT)).unwrap();
    assert_eq!(kept, moqui_mesh::meshcore::hex(&radio.private_key()));
    // given only to the radio the user confirmed by its name
    assert!(restore_key(&app.client, ACCOUNT, "Other").is_err());
    restore_key(&app.client, ACCOUNT, "Mine").unwrap();
    forget(&app.client, ACCOUNT);
    assert!(app.client.keys().get(&radio_key_entry(ACCOUNT)).is_none());
}

#[test]
fn a_wi_fi_radio_is_local_and_its_key_crosses_only_a_local_link() {
    for host in [
        "127.0.0.1",
        "192.168.1.40",
        "10.0.0.7",
        "::1",
        "fd00::5",
        "radio.local",
        "radio.lan",
        "radio",
    ] {
        assert!(local_host(host), "{host}");
    }
    for host in ["8.8.8.8", "radio.example.com", "2001:db8::1", ""] {
        assert!(!local_host(host), "{host}");
    }
    let tcp = |host: &str| RadioSetting {
        kind: "tcp".to_string(),
        path: String::new(),
        host: host.to_string(),
        port: 5000,
        poll: true,
        poll_seconds: 30,
        ..RadioSetting::default()
    };
    assert!(key_link(&tcp("127.0.0.1")) && key_link(&tcp("::1")));
    assert!(!key_link(&tcp("192.168.1.40")) && !key_link(&tcp("radio.local")));
    assert!(key_link(&RadioSetting {
        kind: "serial".to_string(),
        path: "/dev/ttyACM0".to_string(),
        ..tcp("")
    }));
}

#[test]
fn only_plain_text_goes_by_mesh() {
    let mesh = FakeMesh::new();
    let (hq, mine) = (
        mesh.add(FakeRadioConfig::named("HQ")).unwrap(),
        mesh.add(FakeRadioConfig::named("Mine")).unwrap(),
    );
    mesh.introduce(&hq, &mine);
    let _server = FakeServer::start(&hq, HashMap::from([(1, "R1".to_string())]));
    let app = app(
        "plain",
        &mine,
        &mesh_config(&hex_of(&hq), &hex_of(&mine), &[(1, "R1")], json!([])),
        true,
    );
    let send = sender(&app.client, ACCOUNT).unwrap();
    let try_send = |params: Value| {
        let payload = json!({ "chatRoomId": "R1", "text": "hi", "params": params });
        send.send(&OutboxOp::new("p1", CHAT_SEND, "R1", &payload.to_string()), &payload)
    };
    assert_eq!(
        try_send(json!({ "body": "<p>hi</p>", "replyToEventSeq": "4" })),
        Err("A reply to a message waits for the connection".to_string())
    );
    assert_eq!(
        try_send(json!({ "body": "<p>hi <span data-mention-id=\"U2\">@Bo</span></p>" })),
        Err("A message with mentions waits for the connection".to_string())
    );
    assert_eq!(
        try_send(json!({ "body": "<p><strong>hi</strong></p>" })),
        Err("A formatted message waits for the connection".to_string())
    );
    assert!(try_send(json!({ "body": "<p>hi<br>there</p>" })).is_ok());
}

#[test]
fn a_try_again_by_mesh_keeps_its_first_timestamp() {
    let mesh = FakeMesh::new();
    let quick = |name: &str| FakeRadioConfig {
        ack_timeout_ms: 200,
        ..FakeRadioConfig::named(name)
    };
    let (hq, mine) = (mesh.add(quick("HQ")).unwrap(), mesh.add(quick("Mine")).unwrap());
    // the app's radio knows the server's; the server's radio has not heard the app's yet, so cannot read it
    mine.add_contact(hq.contact());
    let server = FakeServer::start(&hq, HashMap::from([(1, "R1".to_string())]));
    let app = app(
        "again",
        &mine,
        &mesh_config(&hex_of(&hq), &hex_of(&mine), &[(1, "R1")], json!([])),
        true,
    );
    let ip = Ip::new(&server.events);
    queue(&app, "c1", "R1", "running late");
    let now = crate::store::now_ms();
    pass(&app, &ip, now);
    assert!(mesh_of(&app, "c1").is_null(), "not acknowledged: not sent");
    // tried again once its wait is over, with the first try's timestamp
    hq.add_contact(mine.contact());
    pass(&app, &ip, now + 60_000);
    let stamps = {
        server.lines(1);
        server.events.lock().unwrap().stamps.clone()
    };
    assert_eq!(
        stamps.iter().map(|at| u64::from(*at)).collect::<Vec<_>>(),
        vec![u64::try_from(now / 1000).unwrap()]
    );
    wait_for("the answer", || mesh_of(&app, "c1")["state"] == "acked");
    assert_eq!(server.events.lock().unwrap().list.len(), 1);
}

#[test]
fn a_try_by_mesh_that_did_not_go_waits_and_a_bounded_run_leaves_it() {
    let quick = FakeRadioConfig {
        ack_timeout_ms: 100,
        ..FakeRadioConfig::named("Mine")
    };
    let mine = FakeRadio::standalone(quick).unwrap();
    // the server's radio is out of range and the room has no peer
    let away = "ab".repeat(32);
    let app = app(
        "backoff",
        &mine,
        &mesh_config(&away, &hex_of(&mine), &[(1, "R1")], json!([])),
        true,
    );
    let ip = Ip::new(&Arc::new(Mutex::new(Events::default())));
    queue(&app, "c1", "R1", "running late");
    let tries = || {
        op(&app, "c1").map_or(Value::Null, |op| {
            serde_json::from_str::<Value>(&op.payload).unwrap()["meshTry"].clone()
        })
    };
    let now = crate::store::now_ms();
    pass(&app, &ip, now);
    assert_eq!(tries()["attempts"], 1);
    assert_eq!(tries()["nextMs"], now + 30_000);
    assert_eq!(
        op(&app, "c1").unwrap().error.as_deref(),
        Some("Not by mesh: No answer by mesh")
    );
    // within its wait: the radio is not tried again
    let started = Instant::now();
    pass(&app, &ip, now + 5_000);
    assert!(started.elapsed() < Duration::from_millis(500), "no wait on the radio");
    assert_eq!(tries()["attempts"], 1);
    // past it, but a background run with too little time left: not tried
    pass_until(&app, &ip, now + 31_000, Some(now + 36_000));
    assert_eq!(tries()["attempts"], 1);
    // past it (and the outbox's own wait): tried again, the next wait longer
    pass(&app, &ip, now + 60_000);
    assert_eq!(tries()["attempts"], 2);
    assert_eq!(tries()["nextMs"], now + 60_000 + 120_000);
}

#[test]
fn only_the_position_this_app_set_is_cleared_and_advertised_when_off_after_a_restart_too() {
    let mesh = FakeMesh::new();
    // another app set a position on the radio
    let mine = mesh
        .add(FakeRadioConfig {
            position: Some((45.5, -111.5)),
            ..FakeRadioConfig::named("Mine")
        })
        .unwrap();
    let other = mesh.add(FakeRadioConfig::named("Other")).unwrap();
    // the other radio has Mine's last advert from long ago; an advert since moves it on
    let heard_long_ago = || {
        let mut known = mine.contact();
        known.last_advert = 1;
        other.add_contact(known);
    };
    heard_long_ago();
    let heard = || {
        other
            .contacts()
            .into_iter()
            .find(|contact| contact.name == "Mine")
            .map(|contact| (contact.lat_e6, contact.lon_e6, contact.last_advert > 1))
            .unwrap_or_default()
    };
    let own = || (mine.contact().lat_e6, mine.contact().lon_e6);
    let config = mesh_config(&hex_of(&other), &hex_of(&mine), &[], json!([]));
    // off (the default): another app's position stays, and nothing is advertised
    let app = app("position", &mine, &config, false);
    // connected (the app waited for it), and a step of the radio's thread taken: it read the mark it keeps
    let link = app.client.mesh.link_of(ACCOUNT).expect("the radio is open");
    wait_for("a step of the radio's thread", || {
        moqui_lib::sync::lock(&link.position).mark.is_some()
    });
    assert_eq!(own(), (45_500_000, -111_500_000));
    assert!(!heard().2, "no advert");
    // turned on, with a position entered: set and advertised
    let setting = |on: bool| RadioSetting {
        kind: "tcp".to_string(),
        host: "127.0.0.1".to_string(),
        port: mine.port(),
        poll: false,
        position_out: on,
        latitude_e6: Some(46_000_000),
        longitude_e6: Some(-112_000_000),
        ..RadioSetting::default()
    };
    set_radio(&app.client, ACCOUNT, Some(setting(true))).unwrap();
    wait_for("the position set and advertised", || {
        heard() == (46_000_000, -112_000_000, true)
    });
    // turned off: the position this app set is cleared, and advertised
    heard_long_ago();
    set_radio(&app.client, ACCOUNT, Some(setting(false))).unwrap();
    wait_for("the position cleared", || own() == (0, 0) && heard().2);

    // on again, then off while the app is not running: the next start clears it
    set_radio(&app.client, ACCOUNT, Some(setting(true))).unwrap();
    wait_for("the position set again", || own() == (46_000_000, -112_000_000));
    app.client.shutdown();
    {
        let mut accounts = app.client.accounts().lock().unwrap();
        accounts.set_radio(ACCOUNT, Some(setting(false)));
        accounts.save().unwrap();
    }
    heard_long_ago();
    let keys = Keys::new(Box::new(FileKeyStore::new(&app.dir.join("keys"))), "file");
    let restarted = Arc::new(Client::new(&app.dir, keys, Box::new(ClientConf::default)).unwrap());
    let host: Arc<dyn ClientHost> = Arc::new(Pages::default());
    start(&restarted, &host);
    wait_for("the position cleared after the restart", || {
        own() == (0, 0) && heard().2
    });
    restarted.shutdown();
}

#[test]
fn the_server_is_down_when_its_radio_is_not_heard_and_the_network_when_it_is() {
    let now = 1_800_000_000_000_i64;
    // IP reaches the server (by its name or on the LAN): nothing is down
    assert_eq!(path_down(true, true, Some(now), now), None);
    // no linked radio connected: nothing to tell by
    assert_eq!(path_down(false, false, Some(now), now), None);
    // the server's radio heard within ten minutes: the server is up, the network to it down
    assert_eq!(path_down(false, true, Some(now - 60_000), now), Some(Down::Network));
    assert_eq!(
        path_down(false, true, Some(now - SERVER_HEARD_RECENTLY_MS), now),
        Some(Down::Network)
    );
    // not heard lately, or never: the server
    assert_eq!(
        path_down(false, true, Some(now - SERVER_HEARD_RECENTLY_MS - 1), now),
        Some(Down::Server)
    );
    assert_eq!(path_down(false, true, None, now), Some(Down::Server));
}
