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

//! The mesh adapter (plans/archive/Chat-Mesh.md §4.3, CM3) against fake radios on loopback (moqui-mesh's `fake`), on an
//! in-memory facade: the server's radio "HQ" and a person's radio "Ann" on one fake mesh. The radio's session is
//! stepped by the test; deliveries go through the bridge layer's round (`run#BridgeDeliveries`). Not a radio: the
//! plan's CM3 exit check (the stock MeshCore app, the server's internet off) stays open.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::{
    register_adapter, BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryOutcome, DeliveryRequest, Encryption,
};
use moqui_core::service::mesh_admin;
use moqui_lib::object::{to_plain_string, Value};
use moqui_mesh::fake::{FakeMesh, FakeRadio, FakeRadioConfig};
use moqui_mesh::link::TcpConnector;
use moqui_mesh::meshcore::{hashtag_secret, ConnectOptions, Connection, Contact, MeshCore, PublicKey};
use moqui_mesh::{MeshEvent, MeshNetwork, NodeKey};

use super::fit::{body_of, fit, size_text, stub, DIRECT_MAX, MORE_NOTE};
use super::inbound::{REFUSED, STRANGER_HELP};
use super::line::{parse, Line};
use super::radio::{RadioRow, Session, RADIO_STATE};
use super::{MeshAdapter, RETRY};

const BRIDGE: &str = "MB1";
const RADIO_ID: &str = "MR1";
const CHAT: &str = "org.moqui.chat.ChatServices";
const MESH: &str = "org.moqui.chat.MeshServices";
const WAIT: Duration = Duration::from_secs(3);

/// The outbound policy and the airtime budget (CM4), on this bed.
mod airtime;
/// A radio's custody, health and positions (CM8), on this bed.
mod care;
/// A room's bridges marking a mesh channel (CM16), on this bed.
mod labels;
/// A radio running Meshtastic through a fake helper (CM11b), on a bed of its own.
mod meshtastic;
/// The server's addresses unasked and its clock (CM15), on this bed.
mod whereabouts;

fn text(value: &str) -> Value {
    Value::string(value)
}

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, Value)]) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = facade.make_value(entity).unwrap();
    for (field, value) in fields {
        row.set(*field, value.clone());
    }
    row.create(facade).unwrap();
}

fn call(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    moqui_core::service::call::sync(name, &parameters).unwrap_or_else(|err| panic!("{name}: {err}"))
}

fn errors() -> String {
    ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default()
}

fn ok(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let out = call(name, parameters);
    let errors = errors();
    assert!(errors.is_empty(), "{name}: {errors}");
    out
}

fn out_text(out: &BTreeMap<String, Value>, key: &str) -> String {
    out.get(key).map(to_plain_string).unwrap_or_default()
}

fn login(user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    moqui_core::user::internal_login_user(user_id).unwrap();
}

/// A new code to link a radio, for the signed-in user, who signed in now.
fn link_code() -> String {
    let user = moqui_core::user::current_user_id().unwrap().expect("a user");
    moqui_core::user::session::set_session_attribute("moquiLastAuth", Some(&format!("{} {user}", now())));
    out_text(&ok(&format!("{MESH}.create#LinkCode"), &[]), "linkCode")
}

fn options() -> ConnectOptions {
    ConnectOptions {
        command_timeout: Duration::from_secs(1),
        backoff_min: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        keepalive: None,
        ..ConnectOptions::default()
    }
}

/// An app on a person's radio: what it receives.
fn app(radio: &FakeRadio) -> MeshCore {
    let core = MeshCore::new(Connection::start(
        TcpConnector::new("127.0.0.1", radio.port()),
        options(),
    ));
    let until = Instant::now() + WAIT;
    while !core.is_connected() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(core.is_connected(), "the app connected");
    core
}

fn key_of(radio: &FakeRadio) -> NodeKey {
    NodeKey(radio.public_key().0.to_vec())
}

struct Bed {
    ctx: ExecutionContext,
    facade: EntityFacade,
    mesh: FakeMesh,
    hq: FakeRadio,
    ann: FakeRadio,
    ann_app: MeshCore,
    adapter: MeshAdapter,
    session: RefCell<Option<Session>>,
    /// alice's room Ops, with bob.
    room: String,
    started: i64,
}

/// alice and bob, alice's room Ops; the server's radio HQ as bridge MB1 (radio MR1, on loopback TCP) and Ann's radio,
/// each a contact of the other; the radio's session opened and connected.
fn bed() -> Bed {
    bed_with("")
}

/// alice given `permission`, by a group of its own.
fn grant(facade: &EntityFacade, permission: &str) {
    let group = format!("G_{permission}");
    for (entity, fields) in [
        ("moqui.security.UserGroup", vec![("userGroupId", text(&group))]),
        (
            "moqui.security.UserPermission",
            vec![("userPermissionId", text(permission))],
        ),
        (
            "moqui.security.UserGroupPermission",
            vec![
                ("userGroupId", text(&group)),
                ("userPermissionId", text(permission)),
                ("fromDate", Value::I64(0)),
            ],
        ),
        (
            "moqui.security.UserGroupMember",
            vec![
                ("userGroupId", text(&group)),
                ("userId", text("alice")),
                ("fromDate", Value::I64(0)),
            ],
        ),
    ] {
        row(facade, entity, &fields);
    }
}

/// [`bed`] with `chat/mesh@admin-commands` at `level` (off, registered, admin).
fn bed_at(level: &str) -> Bed {
    bed_with(&format!(
        r#"<moqui-conf><chat><mesh admin-commands="{level}" admin-session-minutes="10" confirm-seconds="60"/></chat></moqui-conf>"#
    ))
}

fn bed_with(conf: &str) -> Bed {
    let ctx = ExecutionContextFactory::test_context_in(
        conf,
        moqui_core::service::ServicePools::inline(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let adapter = MeshAdapter::manual();
    register_adapter(ctx.factory(), Arc::new(adapter.clone()));
    let mesh = FakeMesh::new();
    let hq = mesh.add(FakeRadioConfig::named("HQ")).unwrap();
    let ann = mesh.add(FakeRadioConfig::named("Ann")).unwrap();
    mesh.introduce(&hq, &ann);
    let room = {
        let _entered = ctx.enter();
        for (id, name) in [("alice", "Alice Adams"), ("bob", "Bob Brown"), ("_NODE_", "Node")] {
            row(
                &facade,
                "moqui.security.UserAccount",
                &[
                    ("userId", text(id)),
                    ("username", text(&id.to_ascii_lowercase())),
                    ("userFullName", text(name)),
                ],
            );
        }
        row(
            &facade,
            "moqui.chat.ChatBridge",
            &[
                ("chatBridgeId", text(BRIDGE)),
                ("typeEnumId", text("CbtMeshCore")),
                ("adapterName", text("meshcore")),
                ("name", text("Site radio")),
                ("statusId", text("CbsNotConnected")),
                ("configJson", text("{}")),
                ("createdDate", Value::I64(now())),
            ],
        );
        row(
            &facade,
            "moqui.chat.MeshRadio",
            &[
                ("meshRadioId", text(RADIO_ID)),
                ("chatBridgeId", text(BRIDGE)),
                ("networkEnumId", text("MnMeshCore")),
                ("connectionKind", text("tcp")),
                ("tcpHost", text("127.0.0.1")),
                ("tcpPort", Value::I64(i64::from(hq.port()))),
                ("strangersEnabled", text("N")),
            ],
        );
        login("alice");
        out_text(
            &ok(
                &format!("{CHAT}.create#Room"),
                &[
                    ("roomTypeEnumId", text("private")),
                    ("roomName", text("Ops")),
                    ("memberUserIdList", Value::List(vec![text("bob")])),
                ],
            ),
            "chatRoomId",
        )
    };
    let ann_app = app(&ann);
    let bed = Bed {
        ctx,
        facade,
        mesh,
        hq,
        ann,
        ann_app,
        adapter,
        session: RefCell::new(None),
        room,
        started: now(),
    };
    {
        let _entered = bed.ctx.enter();
        bed.open();
    }
    bed
}

impl Bed {
    /// Ann's radio, linked to no one, added to the room by alice.
    fn outside(&self) -> BTreeMap<String, Value> {
        self.grant("ChatBridgeAdmin");
        login("alice");
        ok(
            &format!("{MESH}.add#ExternalMember"),
            &[
                ("chatBridgeId", text(BRIDGE)),
                ("externalKey", text(&key_of(&self.ann).to_hex())),
                ("displayName", text("Ann outside")),
                ("chatRoomId", text(&self.room)),
            ],
        )
    }

    /// The radio's session, opened as the coordinator's worker opens it, stepped until it is connected.
    fn open(&self) {
        let _authz = self.ctx.disable_authz();
        let radio = RadioRow::of_bridge(&self.facade, BRIDGE).unwrap().unwrap();
        let bridge = crate::groupme::push::slot_of(&self.facade, BRIDGE)
            .unwrap()
            .unwrap()
            .info;
        let session = Session::open(self.adapter.inner(), radio, bridge, options()).unwrap();
        *self.session.borrow_mut() = Some(session);
        let until = Instant::now() + WAIT;
        while self.field(RADIO_STATE, "meshRadioId", RADIO_ID, "statusId") != "MrsConnected" {
            assert!(Instant::now() < until, "the radio's session connected");
            self.step();
        }
    }

    fn directs(&self) -> u64 {
        self.session.borrow().as_ref().map_or(0, |session| session.directs)
    }

    fn step(&self) -> usize {
        let _authz = self.ctx.disable_authz();
        self.session.borrow_mut().as_mut().expect("an open session").step(
            self.adapter.inner(),
            &self.facade,
            Duration::from_millis(100),
        )
    }

    /// Ann's radio sends `line` to HQ; the session works it.
    fn say(&self, line: &str) {
        let before = self.directs();
        self.ann.send_direct(&self.hq.public_key(), line);
        let until = Instant::now() + WAIT;
        while self.directs() == before {
            assert!(Instant::now() < until, "HQ heard {line:?}");
            self.step();
        }
    }

    /// `line` as HQ hears it from Ann's radio with the time `sent_at` on it, worked; the answers.
    fn hears_at(&self, sent_at: u32, line: &str) -> Vec<String> {
        let before = self.directs();
        self.hq.queue_direct_from(&self.ann.public_key(), sent_at, line);
        let until = Instant::now() + WAIT;
        while self.directs() == before {
            assert!(Instant::now() < until, "HQ heard {line:?}");
            self.step();
        }
        self.heard()
    }

    /// What Ann's radio received since last asked, in order.
    fn heard(&self) -> Vec<String> {
        let mut texts = Vec::new();
        while let Some(event) = self.ann_app.next_event(Duration::from_millis(300)) {
            if let MeshEvent::Direct { text, .. } = event {
                texts.push(text);
            }
        }
        texts
    }

    fn field(&self, entity: &str, key: &str, id: &str, field: &str) -> String {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find(entity)
            .unwrap()
            .eq(key, text(id))
            .one()
            .unwrap()
            .and_then(|row| row.get(field).map(to_plain_string))
            .unwrap_or_default()
    }

    fn count(&self, entity: &str, fields: &[(&str, Value)]) -> usize {
        let _authz = self.ctx.disable_authz();
        let mut find = self.facade.find(entity).unwrap();
        for (name, value) in fields {
            find = find.eq(name, value.clone());
        }
        find.list().unwrap().values().len()
    }

    /// The messages of the room, oldest first: (sender user, text).
    fn messages(&self, room: &str) -> Vec<(String, String)> {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", text(room))
            .eq("eventTypeEnumId", text("CetMessage"))
            .order_by("eventSeq", false)
            .list()
            .unwrap()
            .values()
            .iter()
            .map(|row| {
                let get = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
                (get("senderUserId"), get("bodyText"))
            })
            .collect()
    }

    /// One delivery round, `offset` milliseconds after the bed was made.
    fn round(&self, offset: i64) {
        let _authz = self.ctx.disable_authz();
        ok(
            "org.moqui.chat.ChatBridgeServices.run#BridgeDeliveries",
            &[("nowMillis", Value::I64(self.started + offset))],
        );
    }

    /// The delivery of the room's message `seq` on its follow mapping: (state, attempts, last error).
    fn delivery(&self, seq: i64) -> (String, i64, String) {
        let _authz = self.ctx.disable_authz();
        let rows = self
            .facade
            .find("moqui.chat.ChatBridgeDelivery")
            .unwrap()
            .eq("chatRoomId", text(&self.room))
            .eq("eventSeq", Value::I64(seq))
            .eq("chatBridgeId", text(BRIDGE))
            .list()
            .unwrap();
        let row = rows.values().first().expect("a delivery to the mesh").clone();
        let get = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
        (
            get("statusId"),
            get("attemptCount").parse().unwrap_or(0),
            get("lastError"),
        )
    }

    /// bob's message in the room.
    fn bob_says(&self, body: &str) -> i64 {
        login("bob");
        let out = ok(
            &format!("{CHAT}.send#Message"),
            &[
                ("chatRoomId", text(&self.room)),
                ("body", text(&format!("<p>{body}</p>"))),
            ],
        );
        out_text(&out, "eventSeq").parse().unwrap()
    }

    /// What `queue#NodeLine` has run once the line commits (the in-memory facade keeps no commit hooks):
    /// `handle#NodeLine` of the room's latest message, which reads its sender and origin from the database.
    fn handle_node_line(&self, room: &str) {
        let _authz = self.ctx.disable_authz();
        let seq = self
            .facade
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", text(room))
            .eq("eventTypeEnumId", text("CetMessage"))
            .order_by("eventSeq", true)
            .limit(1)
            .list()
            .unwrap()
            .values()
            .first()
            .and_then(|row| row.get("eventSeq").map(to_plain_string))
            .unwrap();
        let answered = self.messages(room).last().is_some_and(|(sender, _)| sender == "_NODE_");
        if !answered {
            ok(
                "org.moqui.chat.ChatCommandServices.handle#NodeLine",
                &[
                    ("chatRoomId", text(room)),
                    ("eventSeq", Value::I64(seq.parse().unwrap())),
                    ("commandLinePlace", Value::Bool(false)),
                ],
            );
        }
    }

    /// alice's code, sent from Ann's radio: Ann's radio is alice's address.
    fn link(&self) {
        login("alice");
        let code = link_code();
        self.say(&code);
        let heard = self.heard();
        assert!(
            heard.iter().any(|line| line.starts_with("Linked to Alice Adams")),
            "{heard:?}"
        );
    }

    /// Whether the bridge's adapter says its sender is verified, as the command dispatch asks.
    fn verified(&self) -> bool {
        let _authz = self.ctx.disable_authz();
        let info = crate::groupme::push::slot_of(&self.facade, BRIDGE)
            .unwrap()
            .unwrap()
            .info;
        self.adapter.capabilities(&info).sender_verified
    }

    /// Set fields of the radio, its running state to its state row as the session writes it.
    fn set_radio(&self, fields: &[(&str, Value)]) {
        let _authz = self.ctx.disable_authz();
        crate::mesh::radio::update_radio(
            &self.facade,
            RADIO_ID,
            fields
                .iter()
                .map(|(name, value)| ((*name).to_string(), value.clone()))
                .collect::<Vec<_>>(),
        );
    }

    /// Grants alice a permission (ChatBridgeAdmin, CHAT_COMMAND) through a group of her own.
    fn grant(&self, permission: &str) {
        grant(&self.facade, permission);
    }

    fn close(&self) {
        if let Some(session) = self.session.borrow_mut().take() {
            session.close(self.adapter.inner());
        }
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        self.close();
    }
}

/// D4: a connect that reports the radio's identity unchanged writes only the state row; the radio's own row (replicated
/// and guarded) keeps its stamp until what the radio says of itself changes.
#[test]
fn a_reconnect_with_the_same_identity_leaves_the_radio_row_alone() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let stamp = || bed.field("moqui.chat.MeshRadio", "meshRadioId", RADIO_ID, "lastUpdatedStamp");
    let before = stamp();
    let key = bed.field("moqui.chat.MeshRadio", "meshRadioId", RADIO_ID, "publicKey");
    std::thread::sleep(std::time::Duration::from_millis(5));
    bed.set_radio(&[
        ("publicKey", text(&key)),
        ("radioName", text("HQ")),
        ("statusId", text("MrsConnected")),
    ]);
    assert_eq!(stamp(), before, "an unchanged identity is not written");
    assert_eq!(
        bed.field("moqui.chat.MeshRadioState", "meshRadioId", RADIO_ID, "statusId"),
        "MrsConnected"
    );
    bed.set_radio(&[("publicKey", text(&key)), ("radioName", text("HQ renamed"))]);
    assert_ne!(stamp(), before, "a changed name is written");
    assert_eq!(
        bed.field("moqui.chat.MeshRadio", "meshRadioId", RADIO_ID, "radioName"),
        "HQ renamed"
    );
}

#[test]
fn a_radio_is_linked_with_a_one_time_code_and_unlinked_at_once() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    // the radio's row says what it read of the radio
    assert_eq!(
        bed.field("moqui.chat.MeshRadio", "meshRadioId", RADIO_ID, "radioName"),
        "HQ"
    );
    assert_eq!(
        bed.field("moqui.chat.MeshRadio", "meshRadioId", RADIO_ID, "publicKey"),
        key_of(&bed.hq).to_hex()
    );
    assert_eq!(
        bed.field("moqui.chat.ChatBridge", "chatBridgeId", BRIDGE, "statusId"),
        "CbsConnected"
    );

    login("alice");
    let code = link_code();
    assert_eq!(code.len(), 8);
    // a wrong code is answered; the right one links
    let wrong = if code == "00000000" { "11111111" } else { "00000000" };
    bed.say(&format!("link {wrong}"));
    assert_eq!(
        bed.heard(),
        vec!["That code is not good: get a new one in Settings > Chat > Mesh"]
    );
    bed.say(&code);
    assert_eq!(
        bed.heard(),
        vec!["Linked to Alice Adams. Send help for what you can do here"]
    );
    let ann_key = key_of(&bed.ann).to_hex();
    let address = {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.ChatAddress")
            .unwrap()
            .eq("externalKey", text(&ann_key))
            .one()
            .unwrap()
            .unwrap()
    };
    let get = |field: &str| address.get(field).map(to_plain_string).unwrap_or_default();
    assert_eq!(
        (
            get("userId").as_str(),
            get("networkEnumId").as_str(),
            get("addressName").as_str()
        ),
        ("alice", "MnMeshCore", "Ann")
    );
    assert_eq!(
        get("fingerprint"),
        format!(
            "{} {} {} {}",
            &ann_key[..4],
            &ann_key[4..8],
            &ann_key[8..12],
            &ann_key[12..16]
        )
    );
    // the server's radio keeps the address as a favourite contact
    let kept = bed
        .hq
        .contacts()
        .into_iter()
        .find(|contact| contact.key == bed.ann.public_key())
        .unwrap();
    assert_eq!(kept.flags & Contact::FAVOURITE, Contact::FAVOURITE);
    // a code is good once
    bed.say(&format!("link {code}"));
    assert_eq!(bed.heard(), vec!["This radio is linked to Alice Adams already"]);
    // Settings, Chat, Mesh: the address, no code in force
    let mine = ok(&format!("{MESH}.get#MyMesh"), &[]);
    assert_eq!(out_text(&mine, "linkCode"), "");
    let addresses = moqui_lib::json::to_json(mine.get("addressList").unwrap());
    assert_eq!(addresses[0]["addressName"], "Ann");

    // unlinked at once: the radio is a stranger again, and the radio stays silent to one
    ok(
        &format!("{MESH}.unlink#Address"),
        &[("chatAddressId", text(&get("chatAddressId")))],
    );
    bed.say("rooms");
    assert!(bed.heard().is_empty(), "a stranger gets silence by default");
}

#[test]
fn a_line_posts_to_a_followed_room_as_its_user_with_the_bridge_as_its_origin() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    bed.say("rooms");
    assert_eq!(
        bed.heard(),
        vec!["No rooms followed yet: follow ROOM, a room you are in"]
    );
    bed.say("follow ops");
    assert_eq!(bed.heard(), vec!["1 Ops"]);
    bed.say("1 running late");
    bed.say("on my way");
    bed.say("9 anyone?");
    assert_eq!(bed.heard(), vec!["No room 9: send rooms"]);
    bed.say("rooms");
    assert_eq!(bed.heard(), vec!["1 Ops"]);
    assert_eq!(
        bed.messages(&bed.room),
        vec![
            ("alice".to_string(), "running late".to_string()),
            ("alice".to_string(), "on my way".to_string()),
        ],
        "posted as alice, the bare line to the room used last"
    );
    // each with its CeoInbound mapping on the bridge: the message came from the mesh
    assert_eq!(
        bed.count(
            "moqui.chat.ChatEventExternal",
            &[
                ("chatRoomId", text(&bed.room)),
                ("chatBridgeId", text(BRIDGE)),
                ("originEnumId", text("CeoInbound"))
            ]
        ),
        2
    );
    // a command posts nothing
    let before = bed.messages(&bed.room).len();
    bed.say("help");
    let help = bed.heard().join("");
    assert!(help.contains("to NAME text") && help.contains("!CMD"), "{help}");
    assert_eq!(bed.messages(&bed.room).len(), before);
}

#[test]
fn a_rooms_message_reaches_its_follower_as_tag_sender_text_and_none_in_a_quiet_period() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    bed.say("follow ops");
    bed.heard();
    let seq = bed.bob_says("the gate is open");
    bed.round(0);
    assert_eq!(bed.heard(), vec!["1 Bob Brown: the gate is open"]);
    assert_eq!(bed.delivery(seq).0, "CdsAccepted");
    // alice's own message, from the web, does not go back to her radio
    login("alice");
    ok(
        &format!("{CHAT}.send#Message"),
        &[("chatRoomId", text(&bed.room)), ("body", text("<p>from the web</p>"))],
    );
    bed.round(1_000);
    assert!(bed.heard().is_empty());
    // a quiet period: what comes in it is taken and never sent to the radio
    bed.say("quiet 2h");
    assert_eq!(bed.heard(), vec!["Quiet for 2 h"]);
    let quiet = bed.bob_says("lunch is here");
    bed.round(2_000);
    assert!(bed.heard().is_empty());
    assert_eq!(bed.delivery(quiet).0, "CdsAccepted");
    bed.say("quiet off");
    assert_eq!(bed.heard(), vec!["Quiet off"]);
    // a long message goes in numbered parts
    let long = "word ".repeat(70);
    bed.bob_says(long.trim());
    bed.round(3_000);
    let parts = bed.heard();
    assert_eq!(parts.len(), 3, "{parts:?}");
    assert!(parts[0].starts_with("1/3 1 Bob Brown: word"));
    assert!(parts.iter().all(|part| part.len() <= DIRECT_MAX));
}

#[test]
fn a_direct_send_is_accepted_on_its_acknowledgement_and_tried_again_without_one() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    assert_eq!(bed.adapter.retry_schedule(), RETRY, "the mesh's own, longer schedule");
    bed.link();
    bed.say("follow ops");
    bed.heard();
    // no acknowledgement: tried again on the mesh's schedule, a minute later, then by flood
    bed.hq.lose_next_acks(1);
    let seq = bed.bob_says("are you there");
    bed.round(0);
    let (state, attempts, error) = bed.delivery(seq);
    assert_eq!((state.as_str(), attempts), ("CdsPending", 1));
    assert_eq!(error, "No acknowledgement from the radio");
    assert_eq!(
        bed.field("moqui.chat.ChatBridge", "chatBridgeId", BRIDGE, "statusId"),
        "CbsConnected",
        "a lost acknowledgement is not a lost radio"
    );
    bed.round(30_000);
    assert_eq!(bed.delivery(seq).1, 1, "not before the schedule's minute");
    bed.round(61_000);
    assert_eq!(bed.delivery(seq).0, "CdsAccepted");
    let heard = bed.heard();
    assert_eq!(heard.last().map(String::as_str), Some("1 Bob Brown: are you there"));
    // no radio on any node: not connected, kept
    bed.close();
    let seq = bed.bob_says("anyone");
    bed.round(200_000);
    let (state, _, error) = bed.delivery(seq);
    assert_eq!(
        (state.as_str(), error.as_str()),
        ("CdsPending", "The radio is not connected")
    );
    assert_eq!(
        bed.field("moqui.chat.ChatBridge", "chatBridgeId", BRIDGE, "statusId"),
        "CbsNotConnected"
    );
}

#[test]
fn a_prefix_two_contacts_share_is_refused() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    bed.say("follow ops");
    bed.heard();
    // another radio whose key starts as Ann's: HQ cannot tell which of them sent a message
    let mut twin = bed.ann.contact();
    twin.key = PublicKey({
        let mut key = bed.ann.public_key().0;
        key[31] ^= 0xff;
        key
    });
    twin.name = "Twin".to_string();
    bed.hq.hear_advert(twin);
    bed.say("1 posted by whom?");
    assert!(bed.heard().is_empty(), "no answer");
    assert!(bed.messages(&bed.room).is_empty(), "and nothing posted");
}

#[test]
fn a_line_that_changes_what_a_radio_follows_is_taken_once_and_in_order() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    let sent = u32::try_from(now() / 1000).unwrap();
    let hears = |sent_at: u32, line: &str| bed.hears_at(sent_at, line);
    assert_eq!(hears(sent, "follow ops"), vec!["1 Ops"]);
    assert_eq!(hears(sent + 1, "unfollow 1"), vec!["Unfollowed 1 Ops"]);
    let none: Vec<String> = Vec::new();
    assert_eq!(hears(sent, "follow ops"), none, "heard again");
    assert_eq!(hears(sent - 60, "follow ops"), none, "older than the last");
    assert_eq!(
        bed.count("moqui.chat.MeshFollow", &[("thruDate", Value::Null)]),
        0,
        "still not followed"
    );
    assert_eq!(hears(sent + 2, "follow ops"), vec!["1 Ops"]);
    // a clock far behind is told once a day, one ahead each time, and neither line is taken
    assert_eq!(hears(sent - 7200, "unfollow 1"), vec![mesh_admin::CLOCK_BEHIND]);
    assert_eq!(hears(sent - 7190, "unfollow 1"), none, "told already");
    assert_eq!(hears(sent + 3600, "unfollow 1"), vec![mesh_admin::CLOCK_AHEAD]);
    assert_eq!(bed.count("moqui.chat.MeshFollow", &[("thruDate", Value::Null)]), 1);
}

/// A timestamp ahead of the server's clock, kept with a line of the address, is no last one for the lines after it; and
/// the radio of someone with no account, in a room, has the same checks.
#[test]
fn the_order_of_a_radio_s_lines_goes_by_times_that_can_be() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    let sent = u32::try_from(now() / 1000).unwrap();
    let address = bed.field(
        "moqui.chat.ChatAddress",
        "externalKey",
        &key_of(&bed.ann).to_hex(),
        "chatAddressId",
    );
    row(
        &bed.facade,
        "moqui.chat.MeshAdminLine",
        &[
            ("lineHash", text("ahead")),
            ("chatAddressId", text(&address)),
            ("senderStamp", Value::I64(i64::from(sent) + 86_400)),
            ("acceptedDate", Value::I64(now())),
            ("expireDate", Value::I64(now() + 86_400_000)),
        ],
    );
    assert_eq!(bed.hears_at(sent, "follow ops"), vec!["1 Ops"]);
}

#[test]
fn a_radio_linked_to_no_one_changes_what_it_follows_once_and_in_order() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.outside();
    let sent = u32::try_from(now() / 1000).unwrap();
    let none: Vec<String> = Vec::new();
    assert_eq!(bed.hears_at(sent, "quiet 1h"), vec!["Quiet for 1 h"]);
    assert_eq!(bed.hears_at(sent + 1, "quiet off"), vec!["Quiet off"]);
    assert_eq!(bed.hears_at(sent, "quiet 1h"), none, "heard again");
    assert_eq!(bed.hears_at(sent + 3600, "quiet 1h"), vec![mesh_admin::CLOCK_AHEAD]);
    assert_eq!(bed.hears_at(sent + 2, "quiet 2h"), vec!["Quiet for 2 h"]);
}

#[test]
fn the_names_of_a_channel_past_a_day_s_new_ones_are_one_person_and_the_text_says_which() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    channel_mapping(&bed, "MRB_OPS", "ch:#ops", None);
    for number in 0..crate::mesh::inbound::NEW_NAMES_A_DAY {
        row(
            &bed.facade,
            "moqui.chat.ChatExternalUser",
            &[
                ("chatExternalUserId", text(&format!("XU{number}"))),
                ("chatBridgeId", text(BRIDGE)),
                ("externalUserId", text(&format!("name:n{number}"))),
                ("displayName", text(&format!("n{number}"))),
                ("createdDate", Value::I64(now())),
            ],
        );
    }
    {
        let _authz = bed.ctx.disable_authz();
        bed.session.borrow_mut().as_mut().unwrap().refresh(&bed.facade);
    }
    let secret = hashtag_secret("#ops");
    let sent = u32::try_from(now() / 1000).unwrap();
    for (at, line) in ["n3: known", "Zoe: new here", "Yan: and me"].iter().enumerate() {
        assert!(bed.hq.queue_channel_message(&secret, sent, line));
        let until = Instant::now() + WAIT;
        while bed.messages(&bed.room).len() <= at {
            assert!(Instant::now() < until, "{line} came");
            bed.step();
        }
    }
    let texts: Vec<String> = bed.messages(&bed.room).into_iter().map(|(_, text)| text).collect();
    assert_eq!(texts, vec!["known", "Zoe: new here", "Yan: and me"]);
    let people = usize::try_from(crate::mesh::inbound::NEW_NAMES_A_DAY).unwrap() + 1;
    assert_eq!(
        bed.count("moqui.chat.ChatExternalUser", &[]),
        people,
        "one more for both"
    );
}

/// The bed's room mapped to a channel of its radio, until `thru`.
fn channel_mapping(bed: &Bed, id: &str, channel: &str, thru: Option<i64>) {
    let mut fields = vec![
        ("chatRoomBridgeId", text(id)),
        ("chatRoomId", text(&bed.room)),
        ("chatBridgeId", text(BRIDGE)),
        ("externalRoomId", text(channel)),
        ("directionEnumId", text("CrbBoth")),
        ("fromDate", Value::I64(now() - 60_000)),
    ];
    if let Some(thru) = thru {
        fields.push(("thruDate", Value::I64(thru)));
    }
    row(&bed.facade, "moqui.chat.ChatRoomBridge", &fields);
}

#[test]
fn a_channel_ended_while_the_server_was_down_is_cleared_and_another_s_left_alone() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    *bed.session.borrow_mut() = None;
    bed.hq.set_channel(1, "#old", hashtag_secret("#old"));
    bed.hq.set_channel(2, "#mine", hashtag_secret("#mine"));
    // one of the name of a channel the bridge had, with a secret of its person's; one that ended long before the radio's
    // last session
    bed.hq.set_channel(3, "#old", [7; 16]);
    bed.hq.set_channel(4, "#long", hashtag_secret("#long"));
    channel_mapping(&bed, "MRB_LONG", "ch:#long", Some(now() - 2 * 86_400_000));
    channel_mapping(&bed, "MRB_OLD", "ch:#old", Some(now() - 1_000));
    channel_mapping(&bed, "MRB_OPS", "ch:#ops", None);
    bed.open();
    let names = || {
        let mut names: Vec<String> = (1..8).map(|slot| bed.hq.channel_name(slot)).collect();
        names.sort();
        names.retain(|name| !name.is_empty());
        names
    };
    let until = Instant::now() + WAIT;
    while names() != ["#long", "#mine", "#old", "#ops"] || bed.hq.channel_name(1) == "#old" {
        assert!(Instant::now() < until, "{:?}", names());
        bed.step();
    }
}

#[test]
fn a_channel_the_radio_has_no_slot_for_is_said_on_the_bridges_row_until_one_is_free() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    *bed.session.borrow_mut() = None;
    for slot in 1..8 {
        bed.hq.set_channel(slot, &format!("own {slot}"), [slot; 16]);
    }
    channel_mapping(&bed, "MRB_OPS", "ch:#ops", None);
    bed.open();
    let said = |bed: &Bed| bed.field("moqui.chat.ChatBridge", "chatBridgeId", BRIDGE, "lastError");
    let until = Instant::now() + WAIT;
    while !said(&bed).starts_with("No slot is left on the radio for channel #ops: remove a channel") {
        assert!(Instant::now() < until, "{:?}", said(&bed));
        bed.step();
    }
    assert_eq!(
        bed.field("moqui.chat.ChatBridge", "chatBridgeId", BRIDGE, "statusId"),
        "CbsConnected"
    );
    let names = || (1..8).map(|slot| bed.hq.channel_name(slot)).collect::<Vec<String>>();
    assert_eq!(names(), (1..8).map(|slot| format!("own {slot}")).collect::<Vec<_>>());
    // its person removed one with the radio's own app
    *bed.session.borrow_mut() = None;
    bed.hq.set_channel(3, "", [0; 16]);
    bed.open();
    let until = Instant::now() + WAIT;
    while bed.hq.channel_name(3) != "#ops" || !said(&bed).is_empty() {
        assert!(Instant::now() < until, "{:?} {:?}", names(), said(&bed));
        bed.step();
    }
}

#[test]
fn a_stranger_is_answered_once_a_day_when_the_radio_says_so_and_silence_otherwise() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.say("hello?");
    assert!(bed.heard().is_empty(), "silent by default");
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.MeshRadio")
            .unwrap()
            .eq("meshRadioId", text(RADIO_ID))
            .update_all(vec![("strangersEnabled".to_string(), text("Y"))])
            .unwrap();
        bed.session.borrow_mut().as_mut().unwrap().refresh(&bed.facade);
    }
    bed.say("hello?");
    assert_eq!(bed.heard(), vec![STRANGER_HELP]);
    bed.say("hello again");
    assert!(bed.heard().is_empty(), "once a day for a key");
}

#[test]
fn a_registered_keys_command_reaches_the_command_dispatch_as_its_user() {
    let bed = bed_at("registered");
    let _entered = bed.ctx.enter();
    for (entity, fields) in [
        ("moqui.security.UserGroup", vec![("userGroupId", text("COMMANDERS"))]),
        (
            "moqui.security.UserPermission",
            vec![("userPermissionId", text("CHAT_COMMAND"))],
        ),
        (
            "moqui.security.UserGroupPermission",
            vec![
                ("userGroupId", text("COMMANDERS")),
                ("userPermissionId", text("CHAT_COMMAND")),
                ("fromDate", Value::I64(0)),
            ],
        ),
        (
            "moqui.security.UserGroupMember",
            vec![
                ("userGroupId", text("COMMANDERS")),
                ("userId", text("alice")),
                ("fromDate", Value::I64(0)),
            ],
        ),
        (
            "moqui.chat.ChatCommand",
            vec![
                ("verb", text("status")),
                ("serviceName", text("org.moqui.chat.ChatCommandServices.run#Status")),
                ("requiredPermission", text("CHAT_COMMAND")),
                ("description", text("the server")),
                ("sequenceNum", Value::I64(1)),
            ],
        ),
    ] {
        row(&bed.facade, entity, &fields);
    }
    bed.link();
    bed.say("!status");
    // the line is alice's, in her room with the node, from the bridge: a verified bridged sender
    let node_room = {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.MeshFollow")
            .unwrap()
            .eq("tagNum", Value::I64(0))
            .one()
            .unwrap()
            .and_then(|row| row.get("chatRoomId").map(to_plain_string))
            .expect("the room with the node, followed as 0")
    };
    bed.handle_node_line(&node_room);
    let lines = bed.messages(&node_room);
    assert_eq!(lines.first(), Some(&("alice".to_string(), "status".to_string())));
    // verified: the radio is on a loopback address; one on another host only when its network is trusted
    assert!(bed.verified());
    bed.set_radio(&[("tcpHost", text("192.168.7.40"))]);
    assert!(!bed.verified(), "a radio on TCP is only as safe as its network");
    bed.set_radio(&[("trustNetwork", text("Y"))]);
    assert!(bed.verified());
    bed.set_radio(&[("tcpHost", text("127.0.0.1")), ("trustNetwork", text("N"))]);
    // the node answered (a registered command, which a verified sender may run), and the answer went to the radio
    let answer = lines
        .iter()
        .find(|(sender, _)| sender == "_NODE_")
        .map(|(_, said)| said.clone())
        .unwrap_or_else(|| panic!("the node's answer: {lines:?}"));
    assert_ne!(answer, REFUSED);
    bed.round(0);
    let heard = bed.heard();
    assert!(
        heard
            .iter()
            .any(|line| line.starts_with("0 ") && !line.contains(REFUSED)),
        "{heard:?}"
    );
    // the command line's commands wait for CM6's admin session: refused from the bridge
    bed.say("!service org.moqui.chat.ChatServices.get#Room");
    bed.handle_node_line(&node_room);
    bed.round(1_000);
    let heard = bed.heard();
    assert_eq!(heard, vec![format!("0 {REFUSED}")]);
}

#[test]
fn to_reaches_only_a_person_the_sender_could_find() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    // an agent's account (a username starting with _) is never a person to write to, whatever its name
    row(
        &bed.facade,
        "moqui.security.UserAccount",
        &[
            ("userId", text("HELPER")),
            ("username", text("_helper")),
            ("userFullName", text("Bob Helper")),
        ],
    );
    // bob blocked alice: no one of that name, for her
    row(
        &bed.facade,
        "moqui.chat.ChatUserBlock",
        &[
            ("userId", text("bob")),
            ("blockedUserId", text("alice")),
            ("blockedDate", Value::I64(now())),
        ],
    );
    bed.say("to bob are you there");
    assert_eq!(bed.heard(), vec!["No one called bob"]);
    // a system account (the node) is never a person to write to
    bed.say("to node hello");
    assert_eq!(bed.heard(), vec!["No one called node"]);
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.ChatUserBlock")
            .unwrap()
            .eq("userId", text("bob"))
            .delete_all()
            .unwrap();
    }
    bed.say("to bob are you there");
    assert_eq!(bed.heard(), vec!["1 Bob Brown: answers come here"]);
    let direct = {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.MeshFollow")
            .unwrap()
            .eq("tagNum", Value::I64(1))
            .one()
            .unwrap()
            .and_then(|row| row.get("chatRoomId").map(to_plain_string))
            .unwrap()
    };
    assert_eq!(
        bed.messages(&direct),
        vec![("alice".to_string(), "are you there".to_string())]
    );
    // the same line heard again once the room is followed no more: nothing is followed or said again
    let sent = u32::try_from(now() / 1000).unwrap() + 5;
    assert_eq!(bed.hears_at(sent, "to bob on my way"), Vec::<String>::new());
    assert_eq!(bed.hears_at(sent + 1, "unfollow 1"), vec!["Unfollowed 1 Bob Brown"]);
    assert_eq!(bed.hears_at(sent, "to bob on my way"), Vec::<String>::new());
    assert_eq!(bed.messages(&direct).len(), 2);
    assert_eq!(bed.count("moqui.chat.MeshFollow", &[("thruDate", Value::Null)]), 0);
}

#[test]
fn a_radio_linked_to_no_one_in_a_room_has_neither_commands_nor_to() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    assert_eq!(out_text(&bed.outside(), "tagNum"), "1");
    bed.say("rooms");
    assert_eq!(bed.heard(), vec!["1 Ops"]);
    bed.say("!status");
    assert_eq!(bed.heard(), vec![REFUSED]);
    bed.say("to bob hello");
    assert_eq!(bed.heard(), vec![REFUSED]);
    assert_eq!(
        bed.count("moqui.chat.MeshFollow", &[("tagNum", Value::I64(0))]),
        0,
        "no room with the node"
    );
    // its line posts as the external person, never a local user
    bed.say("1 hello from outside");
    let posted = bed.messages(&bed.room);
    assert_eq!(posted, vec![(String::new(), "hello from outside".to_string())]);
}

#[test]
fn a_channel_line_never_posts_as_the_local_user_it_names() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        "moqui.chat.ChatRoomBridge",
        &[
            ("chatRoomBridgeId", text("MRB_OPS")),
            ("chatRoomId", text(&bed.room)),
            ("chatBridgeId", text(BRIDGE)),
            ("externalRoomId", text("ch:#ops")),
            ("directionEnumId", text("CrbBoth")),
            ("fromDate", Value::I64(now())),
        ],
    );
    {
        let _authz = bed.ctx.disable_authz();
        bed.session.borrow_mut().as_mut().unwrap().refresh(&bed.facade);
    }
    // a radio named as the local user alice, on the channel
    let alice = bed.mesh.add(FakeRadioConfig::named("alice")).unwrap();
    alice.set_channel(1, "#ops", hashtag_secret("#ops"));
    alice.send_channel(1, "!status");
    let until = Instant::now() + WAIT;
    while bed.messages(&bed.room).is_empty() {
        assert!(Instant::now() < until, "the channel's line came");
        bed.step();
    }
    assert_eq!(
        bed.messages(&bed.room),
        vec![(String::new(), "!status".to_string())],
        "posted as the name alice, an external person, not the user alice"
    );
    assert_eq!(bed.count("moqui.chat.MeshFollow", &[]), 0, "and no room with the node");
}

/// Another network for the relay test: it keeps each send, and declares origin marks as a mesh does.
#[derive(Default)]
struct RelayNet {
    sent: std::sync::Mutex<Vec<DeliveryRequest>>,
}

impl ChatBridgeAdapter for RelayNet {
    fn name(&self) -> &str {
        "relay-net"
    }

    fn capabilities(&self, _bridge: &BridgeInfo) -> Capabilities {
        Capabilities {
            relay_marks: true,
            ..Capabilities::default()
        }
    }

    fn deliver(&self, _bridge: &BridgeInfo, request: &DeliveryRequest) -> DeliveryOutcome {
        let mut sent = self.sent.lock().unwrap();
        sent.push(request.clone());
        DeliveryOutcome::Accepted {
            remote_event_id: format!("net-{}", sent.len()),
        }
    }
}

/// A room mapped to a mesh channel and to another bridge (plans/archive/Chat-Mesh.md §4.13,
/// docs/interfaces/Chat-Bridges.md #relays): a channel's line goes to the other bridge once, named `Ann (Mesh)`, with
/// its origin mark; the other bridge's message goes to the channel once, `Tina (XMPP): ...` with the mark after it,
/// uncut; nothing goes back.
#[test]
fn a_room_on_a_mesh_channel_and_another_bridge_relays_both_ways_once_with_its_mark() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let net = Arc::new(RelayNet::default());
    register_adapter(bed.ctx.factory(), net.clone());
    for (id, code, description, label) in [
        ("CbtMeshCore", "meshcore", "MeshCore", Some("Mesh")),
        ("CbtXmpp", "xmpp", "XMPP", None),
    ] {
        let mut fields = vec![
            ("enumId", text(id)),
            ("enumTypeId", text("ChatBridgeType")),
            ("enumCode", text(code)),
            ("description", text(description)),
        ];
        if let Some(label) = label {
            fields.push(("optionValue", text(label)));
        }
        row(&bed.facade, "moqui.basic.Enumeration", &fields);
    }
    row(
        &bed.facade,
        "moqui.chat.ChatBridge",
        &[
            ("chatBridgeId", text("NET1")),
            ("typeEnumId", text("CbtXmpp")),
            ("adapterName", text("relay-net")),
            ("name", text("Relay network")),
            ("statusId", text("CbsConnected")),
            ("createdDate", Value::I64(now())),
        ],
    );
    for (id, bridge, external) in [("MRB_OPS", BRIDGE, "ch:#ops"), ("MRB_NET", "NET1", "net-room")] {
        row(
            &bed.facade,
            "moqui.chat.ChatRoomBridge",
            &[
                ("chatRoomBridgeId", text(id)),
                ("chatRoomId", text(&bed.room)),
                ("chatBridgeId", text(bridge)),
                ("externalRoomId", text(external)),
                ("directionEnumId", text("CrbBoth")),
                ("fromDate", Value::I64(now())),
            ],
        );
    }
    {
        let _authz = bed.ctx.disable_authz();
        bed.session.borrow_mut().as_mut().unwrap().refresh(&bed.facade);
    }
    bed.ann.set_channel(1, "#ops", hashtag_secret("#ops"));
    // from the mesh to the other network
    bed.ann.send_channel(1, "from the mesh");
    let until = Instant::now() + WAIT;
    while bed.messages(&bed.room).is_empty() {
        assert!(Instant::now() < until, "the channel's line came");
        bed.step();
    }
    bed.round(0);
    {
        let sent = net.sent.lock().unwrap();
        assert_eq!(sent.len(), 1, "once");
        assert_eq!(sent[0].text.as_deref(), Some("from the mesh"));
        assert_eq!(sent[0].sender_label(20).as_deref(), Some("Ann (Mesh)"));
        assert!(sent[0].relay_mark.is_some(), "with its origin mark");
    }
    // from the other network to the mesh
    let ingested = crate::sms::with_mark("NET1", || {
        call(
            "org.moqui.chat.ChatBridgeServices.ingest#Event",
            &[
                ("chatBridgeId", text("NET1")),
                ("transactionId", text("net-1")),
                ("transportVerified", Value::Bool(true)),
                (
                    "itemList",
                    moqui_lib::json::from_json(&serde_json::json!([{"itemId": "1", "type": "message",
                        "externalRoomId": "net-room", "externalEventId": "x1", "externalUserId": "tina",
                        "displayName": "Tina", "text": "from xmpp"}])),
                ),
            ],
        )
    });
    assert_eq!(errors(), "", "{ingested:?}");
    bed.round(1_000);
    let mut heard = Vec::new();
    while let Some(event) = bed.ann_app.next_event(Duration::from_millis(300)) {
        if let MeshEvent::Channel { text, .. } = event {
            heard.push(text);
        }
    }
    assert_eq!(heard.len(), 1, "once: {heard:?}");
    let (said, mark) = heard[0].rsplit_once(" \u{a7}").expect("the mark, after the text");
    assert_eq!(said, "HQ: Tina (XMPP): from xmpp");
    assert!(
        mark.split('.').all(|part| part.len() == 6) && mark.split('.').count() == 2,
        "a room tag and this server's mark: {mark}"
    );
    assert_eq!(
        net.sent.lock().unwrap().len(),
        1,
        "nothing back to the network it came from"
    );
}

#[test]
fn link_codes_and_more_are_limited() {
    let inner = super::Inner::default();
    // a key's own wrong codes: silence after 5
    for _ in 0..5 {
        assert_eq!(inner.link_try("k1", "B"), super::LinkTry::Read);
        inner.link_failed("k1", "B");
    }
    assert_eq!(inner.link_try("k1", "B"), super::LinkTry::KeyLimited);
    // a radio's wrong codes from many keys: past 30 a key is told once to try later
    for n in 0..25 {
        inner.link_failed(&format!("other{n}"), "B");
    }
    assert_eq!(inner.link_try("k2", "B"), super::LinkTry::RadioLimited { tell: true });
    assert_eq!(inner.link_try("k2", "B"), super::LinkTry::RadioLimited { tell: false });
    assert_eq!(
        inner.link_try("k2", "C"),
        super::LinkTry::Read,
        "another radio reads its codes"
    );
    // more: the rest of a room's message only while the room is followed
    inner.keep_more("b1", "k3", Some("the rest".to_string()), Some("R1"));
    assert_eq!(inner.take_more("b1", "k3", &["R2".to_string()]), None);
    inner.keep_more("b1", "k3", Some("the rest".to_string()), Some("R1"));
    // the same key through another bridge has its own
    inner.keep_more("b2", "k3", Some("the other rest".to_string()), None);
    inner.drop_more("b2", "k4");
    assert_eq!(
        inner.take_more("b1", "k3", &["R1".to_string()]).as_deref(),
        Some("the rest")
    );
    assert_eq!(inner.take_more("b2", "k3", &[]).as_deref(), Some("the other rest"));
    inner.keep_more("b1", "k3", None, None);
    assert_eq!(
        inner.take_more("b1", "k3", &[]),
        None,
        "a message not cut keeps nothing"
    );
}

#[test]
fn a_line_is_read_as_the_plan_says() {
    assert_eq!(parse("rooms"), Line::Rooms);
    assert_eq!(parse("HELP"), Line::Help);
    assert_eq!(parse("more"), Line::More);
    assert_eq!(
        parse("1 running late"),
        Line::Post {
            tag: 1,
            text: "running late".to_string()
        }
    );
    assert_eq!(parse("running late"), Line::Bare("running late".to_string()));
    assert_eq!(
        parse("to maria the gate is open"),
        Line::To {
            name: "maria".to_string(),
            text: "the gate is open".to_string()
        }
    );
    assert_eq!(parse("follow ops"), Line::Follow("ops".to_string()));
    assert_eq!(parse("unfollow 2"), Line::Unfollow(2));
    assert_eq!(
        parse("quiet 2h"),
        Line::Quiet {
            tag: None,
            minutes: Some(120)
        }
    );
    assert_eq!(
        parse("quiet 3 30m"),
        Line::Quiet {
            tag: Some(3),
            minutes: Some(30)
        }
    );
    assert_eq!(
        parse("quiet off"),
        Line::Quiet {
            tag: None,
            minutes: None
        }
    );
    assert_eq!(parse("!status"), Line::Command("status".to_string()));
    assert_eq!(parse("link 12345678"), Line::Link("12345678".to_string()));
    assert_eq!(
        parse("12345678"),
        Line::Bare("12345678".to_string()),
        "a code alone, read as one only from a stranger"
    );
    assert!(matches!(parse("unfollow ops"), Line::Invalid(_)));
    assert!(matches!(parse("to maria"), Line::Invalid(_)));
}

#[test]
fn a_message_is_fitted_in_parts_on_character_boundaries_with_stubs_for_files() {
    let short = fit("hello", DIRECT_MAX);
    assert_eq!(short.parts, vec!["hello"]);
    // a multi-byte character is never cut: each part is whole UTF-8 within the limit
    let accented = "é".repeat(100);
    let fitted = fit(&accented, DIRECT_MAX);
    assert_eq!(fitted.parts.len(), 2);
    assert!(fitted.parts.iter().all(|part| part.len() <= DIRECT_MAX));
    assert!(fitted.parts[0].starts_with("1/2 éé"));
    assert_eq!(
        fitted.parts.iter().map(|part| part[4..].chars().count()).sum::<usize>(),
        100
    );
    // past three parts the last says there is more, and the rest is kept
    let long = (0..200).map(|n| format!("w{n}")).collect::<Vec<_>>().join(" ");
    let fitted = fit(&long, DIRECT_MAX);
    assert_eq!(fitted.parts.len(), 3);
    assert!(fitted.parts[2].starts_with("3/3 ") && fitted.parts[2].ends_with(MORE_NOTE));
    assert!(fitted.parts.iter().all(|part| part.len() <= DIRECT_MAX));
    let rest = fitted.rest.expect("the rest");
    assert!(rest.ends_with("w199"));
    // files, pictures and places as stubs
    assert_eq!(
        stub(Some("image/jpeg"), Some("a.jpg"), Some(2_202_009)),
        "[photo, 2.1 MB]"
    );
    assert_eq!(
        stub(Some("application/pdf"), Some("report.pdf"), Some(235_520)),
        "[file report.pdf, 230 KB]"
    );
    assert_eq!(size_text(512), "512 B");
    let request = DeliveryRequest {
        chat_bridge_delivery_id: "D1".to_string(),
        idempotency_key: "k".to_string(),
        chat_room_id: "R".to_string(),
        event_seq: 1,
        external_room_id: "ch:Public".to_string(),
        external_thread_id: None,
        kind: moqui_core::service::chat_bridge::DeliveryKind::Message,
        text: Some("Location: Gate 3, Main St https://www.openstreetmap.org/?mlat=1".to_string()),
        html: None,
        sender_name: Some("Ann".to_string()),
        sender_user_id: None,
        origin_network: None,
        relay_mark: None,
        attachments: vec![moqui_core::service::chat_bridge::DeliveryAttachment {
            chat_attachment_id: "A1".to_string(),
            file_name: Some("gate.jpg".to_string()),
            content_type: Some("image/jpeg".to_string()),
            file_size: Some(1_536),
        }],
        target_remote_id: None,
        reply_to_remote_id: None,
        reaction_key: None,
        rich: None,
        location: Some(serde_json::json!({"latitude": 1.0, "longitude": 2.0, "label": "Gate 3"})),
        text_form: None,
        poll: None,
        rcs_only: None,
        attempt: 1,
    };
    assert_eq!(body_of(&request, false, DIRECT_MAX), "[location, Gate 3] [photo, 2 KB]");
    // a place's coordinates go only when its sender lets their position out on the mesh (CM8)
    assert_eq!(
        body_of(&request, true, DIRECT_MAX),
        "[location, Gate 3, 1.00000,2.00000] [photo, 2 KB]"
    );
    let unlabelled = DeliveryRequest {
        location: Some(serde_json::json!({"latitude": 1.0, "longitude": 2.0})),
        attachments: Vec::new(),
        ..request
    };
    assert_eq!(body_of(&unlabelled, false, DIRECT_MAX), "[location]");
    // a poll goes as its stub in place of its question (CM16), cut to the room one part leaves
    let poll = DeliveryRequest {
        location: None,
        text: Some("Where shall we meet for lunch on Friday?".to_string()),
        poll: Some(moqui_core::service::chat_bridge::PollSummary {
            question: "Where shall we meet for lunch on Friday?".to_string(),
            options: 3,
        }),
        ..unlabelled
    };
    assert_eq!(
        body_of(&poll, false, DIRECT_MAX),
        "[poll: Where shall we meet for lunch on Friday? (3 options)]"
    );
    assert_eq!(body_of(&poll, false, 36), "[poll: Where shall…? (3 options)]");
}

#[test]
fn a_poll_stub_is_cut_to_fit_its_room_down_to_the_count_alone() {
    use super::fit::poll_stub;
    assert_eq!(poll_stub("Lunch?", 2, 160), "[poll: Lunch? (2 options)]");
    assert_eq!(poll_stub("Lunch", 1, 160), "[poll: Lunch? (1 option)]");
    // its question on one line, cut on a character boundary with its end marked
    let cut = poll_stub("Café\nor\tthé, which one do you prefer this week?", 4, 40);
    assert!(cut.len() <= 40, "{cut}");
    assert_eq!(cut, "[poll: Café or thé, w…? (4 options)]");
    for max in 0..60 {
        let stub = poll_stub("Où déjeunons-nous vendredi à midi ?", 3, max);
        assert!(stub.len() <= max || stub == "[poll (3 options)]", "{max}: {stub}");
    }
    assert_eq!(poll_stub("Lunch?", 3, 10), "[poll (3 options)]");
}

#[test]
fn the_mesh_says_what_it_carries() {
    let adapter = MeshAdapter::manual();
    let bridge = moqui_core::service::chat_bridge::BridgeInfo {
        chat_bridge_id: BRIDGE.to_string(),
        type_enum_id: "CbtMeshCore".to_string(),
        adapter_name: "meshcore".to_string(),
        name: "Site radio".to_string(),
        config: serde_json::json!({}),
    };
    let caps = adapter.capabilities(&bridge);
    assert!(!caps.edit && !caps.delete && !caps.reaction);
    assert_eq!(caps.encryption, Encryption::Transport);
    assert!(!caps.sender_verified, "no radio row read: not verified");
    assert_eq!(caps.text_max, super::TEXT_MAX);
    // minutes, hours, then daily, about a week in all
    let total: i64 = (1..RETRY.max_attempts).map(|attempt| RETRY.wait_after(attempt)).sum();
    assert!(total > 7 * 24 * 3_600_000 && total < 8 * 24 * 3_600_000, "{total}");
    assert_eq!(RETRY.wait_after(1), 60_000);
}

#[path = "admin_tests.rs"]
mod admin;

#[path = "app_tests.rs"]
mod app;
