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

//! A radio running Meshtastic, through a fake helper of mr-moqui's own (moqui-mesh's `fake::helper`), on the framework's
//! services (plans/archive/Chat-Mesh.md §4.9, CM11b): linking by a code sent by PKC; a PKC message posting as its user
//! and the same node number without PKC posting as no one; a channel's message as an unverified node; each delivery
//! outcome; a helper not installed, one that ends, and one of another version; the airtime by the radio's own share.
//! Not a radio: the real helper against a real radio stays open (docs/interfaces/Chat-Mesh.md).

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::{register_adapter, ChatBridgeAdapter};
use moqui_core::service::mesh_admin::{command_mac, NO_MARK, UNLOCK_NEEDS_CODE};
use moqui_lib::object::{to_plain_string, Value};
use moqui_mesh::fake::helper::{FakeDelivery, FakeHelper, FakeHelperConfig};
use moqui_mesh::helper::network::{CommandSpawn, Spawn};
use moqui_mesh::helper::proto::{self, Command, FromHelper};

use super::super::drivers::meshtastic::MeshtasticDriver;
use super::super::radio::{RadioRow, Session, RADIO_STATE};
use super::super::{Inner, MeshAdapter};
use super::{grant, link_code, login, now, ok, options, out_text, row, text};

const BRIDGE: &str = "MTB1";
const RADIO_ID: &str = "MTR1";
const RADIO: &str = "moqui.chat.MeshRadio";
const CHAT: &str = "org.moqui.chat.ChatServices";
const WAIT: Duration = Duration::from_secs(5);
/// Ann's radio's node number.
const ANN: &str = "!a1b2c3d4";

/// A public key for the spec, never a radio's: 32 bytes of hex.
fn key(fill: &str) -> String {
    fill.repeat(64 / fill.len())
}

/// The server's radio Base, with Ann's radio in its node list and the channels LongFast (primary) and ops.
fn config() -> FakeHelperConfig {
    let mut config = FakeHelperConfig::meshtastic("Base", &key("0b"));
    config.contacts = vec![proto::Contact {
        address: ANN.to_string(),
        name: "Ann".to_string(),
        public_key: Some(key("a1")),
        role: Some("client".to_string()),
        ..proto::Contact::default()
    }];
    config.channels.push(proto::Channel {
        index: 1,
        name: "ops".to_string(),
        role: Some("secondary".to_string()),
    });
    config.metrics = Some(proto::Metrics {
        channel_utilization: Some(12.5),
        air_util_tx: Some(0.5),
        ..proto::Metrics::default()
    });
    config
}

/// A driver whose radios start `spawn` in place of the installed helper.
fn driver(spawn: Arc<dyn Spawn>) -> &'static MeshtasticDriver {
    Box::leak(Box::new(MeshtasticDriver::with_spawn(spawn)))
}

struct Bed {
    ctx: ExecutionContext,
    facade: EntityFacade,
    fake: FakeHelper,
    adapter: MeshAdapter,
    /// Each open session with its adapter's state.
    sessions: RefCell<Vec<(Session, Arc<Inner>)>>,
    /// alice's room Ops, with bob.
    room: String,
    started: i64,
    /// The sends to Ann's radio read so far.
    read: RefCell<usize>,
    /// The id of the last packet of Ann's radio.
    packet: Cell<u32>,
}

/// A radio row of bridge `bridge` on serial `path`.
fn radio_rows(facade: &EntityFacade, bridge: &str, radio: &str, path: &str) {
    row(
        facade,
        "moqui.chat.ChatBridge",
        &[
            ("chatBridgeId", text(bridge)),
            ("typeEnumId", text("CbtMeshtastic")),
            ("adapterName", text("meshtastic")),
            ("name", text("Site radio")),
            ("statusId", text("CbsNotConnected")),
            ("configJson", text("{}")),
            ("createdDate", Value::I64(now())),
        ],
    );
    row(
        facade,
        RADIO,
        &[
            ("meshRadioId", text(radio)),
            ("chatBridgeId", text(bridge)),
            ("networkEnumId", text("MnMeshtastic")),
            ("connectionKind", text("serial")),
            ("serialPath", text(path)),
            ("strangersEnabled", text("N")),
        ],
    );
}

/// alice and bob, alice's room Ops; the server's radio Base as bridge MTB1 (radio MTR1, on serial) through the fake
/// helper `config` describes; its session opened, and stepped until connected when `connect`.
fn bed_of(config: FakeHelperConfig, connect: bool) -> Bed {
    bed_with("", config, connect)
}

/// [`bed_of`] on the conf `conf`.
fn bed_with(conf: &str, config: FakeHelperConfig, connect: bool) -> Bed {
    let ctx = ExecutionContextFactory::test_context_in(
        conf,
        moqui_core::service::ServicePools::inline(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let fake = FakeHelper::new(config);
    let adapter = MeshAdapter::manual_of(driver(Arc::new(fake.clone())));
    register_adapter(ctx.factory(), Arc::new(adapter.clone()));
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
        radio_rows(&facade, BRIDGE, RADIO_ID, "/dev/fake-meshtastic");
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
    let bed = Bed {
        ctx,
        facade,
        fake,
        adapter,
        sessions: RefCell::new(Vec::new()),
        room,
        started: now(),
        read: RefCell::new(0),
        packet: Cell::new(0x1000),
    };
    {
        let _entered = bed.ctx.enter();
        bed.open(&bed.adapter, BRIDGE);
        if connect {
            bed.until(RADIO_ID, "statusId", |status| status == "MrsConnected");
        }
    }
    bed
}

impl Bed {
    /// The radio of `bridge`'s session, opened as the coordinator's worker opens it.
    fn open(&self, adapter: &MeshAdapter, bridge: &str) {
        let _authz = self.ctx.disable_authz();
        let radio = RadioRow::of_bridge(&self.facade, bridge).unwrap().unwrap();
        let info = crate::groupme::push::slot_of(&self.facade, bridge)
            .unwrap()
            .unwrap()
            .info;
        let session = Session::open(adapter.inner(), radio, info, options()).unwrap();
        self.sessions.borrow_mut().push((session, Arc::clone(adapter.inner())));
    }

    /// Each open session stepped once.
    fn step(&self) {
        let _authz = self.ctx.disable_authz();
        for (session, inner) in self.sessions.borrow_mut().iter_mut() {
            session.step(inner, &self.facade, Duration::from_millis(50));
        }
    }

    fn refresh(&self) {
        let _authz = self.ctx.disable_authz();
        for (session, _) in self.sessions.borrow_mut().iter_mut() {
            session.refresh(&self.facade);
        }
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

    /// Steps until radio `radio`'s `field` passes `test`; its value.
    fn until(&self, radio: &str, field: &str, test: impl Fn(&str) -> bool) -> String {
        let until = Instant::now() + WAIT;
        loop {
            let value = self.field(RADIO_STATE, "meshRadioId", radio, field);
            if test(&value) {
                return value;
            }
            assert!(Instant::now() < until, "{radio}'s {field} came; it is {value:?}");
            self.step();
        }
    }

    fn directs(&self) -> u64 {
        self.sessions.borrow().first().map_or(0, |(session, _)| session.directs)
    }

    /// Ann's radio sends `line` to Base in a packet of its own, by PKC (its key with it) or not; the session works it.
    fn ann_says(&self, line: &str, pkc: bool) {
        self.packet.set(self.packet.get() + 1);
        self.ann_heard(Some(self.packet.get()), line, pkc);
    }

    /// The packet `packet_id` of Ann's radio, with `line`, heard by Base; the session works it. Such a radio's messages
    /// carry no time of the sender's, only when they were heard.
    fn ann_heard(&self, packet_id: Option<u32>, line: &str, pkc: bool) {
        let before = self.directs();
        assert!(self.fake.emit(&FromHelper::Message(proto::Message {
            from: ANN.to_string(),
            text: line.to_string(),
            pkc,
            public_key: pkc.then(|| key("a1")),
            received_at: Some(u64::try_from(now() / 1000).unwrap()),
            packet_id,
            ..proto::Message::default()
        })));
        let until = Instant::now() + WAIT;
        while self.directs() == before {
            assert!(Instant::now() < until, "Base heard {line:?}");
            self.step();
        }
    }

    /// What Base sent Ann's radio since last asked.
    fn heard(&self) -> Vec<String> {
        let sent: Vec<String> = self
            .fake
            .commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::SendDirect(send) if send.to == ANN => Some(send.text),
                _ => None,
            })
            .collect();
        let mut read = self.read.borrow_mut();
        let new = sent[*read..].to_vec();
        *read = sent.len();
        new
    }

    /// The messages of the room, oldest first: (sender user, text).
    fn messages(&self) -> Vec<(String, String)> {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", text(&self.room))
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

    /// alice's code, sent from Ann's radio by PKC: Ann's key is alice's address.
    fn link(&self) {
        login("alice");
        let code = link_code();
        self.ann_says(&code, true);
        let heard = self.heard();
        assert!(
            heard.iter().any(|line| line.starts_with("Linked to Alice Adams")),
            "{heard:?}"
        );
    }

    /// One delivery round, `offset` milliseconds after the bed was made.
    fn round(&self, offset: i64) {
        let _authz = self.ctx.disable_authz();
        ok(
            "org.moqui.chat.ChatBridgeServices.run#BridgeDeliveries",
            &[("nowMillis", Value::I64(self.started + offset))],
        );
    }

    /// The delivery of the room's message `seq` to the radio: (state, attempts, last error).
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

    fn verified(&self) -> bool {
        let _authz = self.ctx.disable_authz();
        let info = crate::groupme::push::slot_of(&self.facade, BRIDGE)
            .unwrap()
            .unwrap()
            .info;
        self.adapter.capabilities(&info).sender_verified
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        for (session, inner) in self.sessions.borrow_mut().drain(..) {
            session.close(&inner);
        }
    }
}

#[test]
fn a_meshtastic_radio_links_by_a_pkc_code_and_only_pkc_lines_post_as_its_user() {
    let bed = bed_of(config(), true);
    let _entered = bed.ctx.enter();
    // the row says what the helper read of the radio
    let field = |name: &str| bed.field(RADIO_STATE, "meshRadioId", RADIO_ID, name);
    assert_eq!(field("radioName"), "Base");
    assert_eq!(field("publicKey"), key("0b"));
    assert_eq!(field("helperFound"), "Y");
    assert_eq!(field("helperVersion"), "fake-helper 0.0.1");
    assert_eq!(
        (field("regionName").as_str(), field("presetName").as_str()),
        ("US", "LONG_FAST")
    );
    assert_eq!(field("directTextMax"), "200");
    assert_eq!(field("spreadingFactor"), "11");
    assert_eq!(
        bed.field("moqui.chat.ChatBridge", "chatBridgeId", BRIDGE, "statusId"),
        "CbsConnected"
    );
    // a serial radio is a trusted link
    assert!(bed.verified());

    // a code without PKC links nothing: a node number is no one
    login("alice");
    let code = link_code();
    bed.ann_says(&code, false);
    assert!(bed.heard().is_empty());
    assert_eq!(field("statusId"), "MrsConnected");
    // by PKC it links Ann's key, of the radio's network
    bed.ann_says(&code, true);
    assert_eq!(
        bed.heard(),
        vec!["Linked to Alice Adams. Send help for what you can do here"]
    );
    let address = |name: &str| bed.field("moqui.chat.ChatAddress", "externalKey", &key("a1"), name);
    assert_eq!(address("userId"), "alice");
    assert_eq!(address("networkEnumId"), "MnMeshtastic");
    assert_eq!(address("addressName"), "Ann");

    bed.ann_says("follow ops", true);
    assert_eq!(bed.heard(), vec!["1 Ops"]);
    bed.ann_says("1 running late", true);
    // the same node number without PKC: not posted as alice, not answered
    bed.ann_says("1 spoofed", false);
    bed.ann_says("rooms", false);
    assert!(bed.heard().is_empty());
    assert_eq!(
        bed.messages(),
        vec![("alice".to_string(), "running late".to_string())],
        "only the PKC line posted as alice"
    );

    // a room's message reaches the follower, acknowledged
    let seq = bed.bob_says("the gate is open");
    bed.round(0);
    assert_eq!(bed.heard(), vec!["1 Bob Brown: the gate is open"]);
    assert_eq!(bed.delivery(seq).0, "CdsAccepted");
    // relayed: taken, as sending it again would double it
    bed.fake.configure(|config| config.delivery = FakeDelivery::Relayed);
    let seq = bed.bob_says("relayed one");
    bed.round(1_000);
    assert_eq!(bed.delivery(seq).0, "CdsAccepted");
    // not delivered: tried again, with the radio's reason
    bed.fake
        .configure(|config| config.delivery = FakeDelivery::Failed("MAX_RETRANSMIT".to_string()));
    let seq = bed.bob_says("lost one");
    bed.round(2_000);
    let (state, attempts, error) = bed.delivery(seq);
    assert_eq!(
        (state.as_str(), attempts, error.as_str()),
        ("CdsPending", 1, "Not delivered: MAX_RETRANSMIT")
    );
    // the schedule's minute on, it goes (the room's messages go in order)
    bed.fake.configure(|config| config.delivery = FakeDelivery::Delivered);
    bed.round(70_000);
    assert_eq!(bed.delivery(seq).0, "CdsAccepted");
    // a reason sending again will not change: failed
    bed.fake
        .configure(|config| config.delivery = FakeDelivery::Failed("TOO_LARGE".to_string()));
    let seq = bed.bob_says("too big");
    bed.round(71_000);
    assert_eq!(bed.delivery(seq).0, "CdsFailed");
    // the radio's queue full: a wait, not an attempt
    bed.fake.configure(|config| {
        config.delivery = FakeDelivery::Delivered;
        config.busy = true;
    });
    let seq = bed.bob_says("busy now");
    bed.round(72_000);
    let (state, attempts, _) = bed.delivery(seq);
    assert_eq!((state.as_str(), attempts), ("CdsPending", 0));

    // on a TCP radio elsewhere its link is not trusted
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find(RADIO)
            .unwrap()
            .eq("meshRadioId", text(RADIO_ID))
            .update_all(vec![
                ("connectionKind".to_string(), text("tcp")),
                ("tcpHost".to_string(), text("192.168.1.20")),
            ])
            .unwrap();
    }
    assert!(!bed.verified());
}

#[test]
fn a_channel_message_posts_as_its_node_unverified_and_a_channel_not_on_the_radio_is_left_out() {
    let bed = bed_of(config(), true);
    let _entered = bed.ctx.enter();
    for (id, external) in [("MTRB_OPS", "ch:ops"), ("MTRB_NONE", "ch:nowhere")] {
        row(
            &bed.facade,
            "moqui.chat.ChatRoomBridge",
            &[
                ("chatRoomBridgeId", text(id)),
                ("chatRoomId", text(&bed.room)),
                ("chatBridgeId", text(BRIDGE)),
                ("externalRoomId", text(external)),
                ("directionEnumId", text("CrbBoth")),
                ("fromDate", Value::I64(now())),
            ],
        );
    }
    bed.refresh();
    let radio = bed.adapter.inner().radio(BRIDGE).unwrap();
    assert_eq!(radio.slot_of("ch:ops"), Some(moqui_mesh::ChannelRef::Slot(1)));
    assert_eq!(
        radio.slot_of("ch:nowhere"),
        None,
        "mr-moqui never sets up a channel on the radio"
    );
    // a node calling itself alice on the channel: an external person named as the radio heard it
    assert!(bed.fake.emit(&FromHelper::Message(proto::Message {
        from: ANN.to_string(),
        channel: Some(proto::ChannelRef::Index(1)),
        text: "!status".to_string(),
        ..proto::Message::default()
    })));
    let until = Instant::now() + WAIT;
    while bed.messages().is_empty() {
        assert!(Instant::now() < until, "the channel's line came");
        bed.step();
    }
    assert_eq!(bed.messages(), vec![(String::new(), "!status".to_string())]);
    let _authz = bed.ctx.disable_authz();
    let names: Vec<String> = bed
        .facade
        .find("moqui.chat.ChatExternalUser")
        .unwrap()
        .eq("chatBridgeId", text(BRIDGE))
        .list()
        .unwrap()
        .values()
        .iter()
        .filter_map(|row| row.get("displayName").map(to_plain_string))
        .collect();
    assert_eq!(names, vec!["Ann (!a1b2c3d4)".to_string()]);
}

/// A message of the channel ops, the packet `packet_id` of Ann's node.
fn on_ops(packet_id: u32, line: &str) -> FromHelper {
    FromHelper::Message(proto::Message {
        from: ANN.to_string(),
        channel: Some(proto::ChannelRef::Index(1)),
        text: line.to_string(),
        packet_id: Some(packet_id),
        ..proto::Message::default()
    })
}

fn map_ops(bed: &Bed, id: &str, bridge: &str) {
    row(
        &bed.facade,
        "moqui.chat.ChatRoomBridge",
        &[
            ("chatRoomBridgeId", text(id)),
            ("chatRoomId", text(&bed.room)),
            ("chatBridgeId", text(bridge)),
            ("externalRoomId", text("ch:ops")),
            ("directionEnumId", text("CrbIn")),
            ("fromDate", Value::I64(now())),
        ],
    );
}

#[test]
fn a_packet_is_one_message_however_often_it_is_heard_and_equal_words_are_two() {
    let bed = bed_of(config(), true);
    let _entered = bed.ctx.enter();
    bed.link();
    bed.ann_says("follow ops", true);
    assert_eq!(bed.heard(), vec!["1 Ops"]);
    let said = || bed.messages().into_iter().map(|(_, said)| said).collect::<Vec<_>>();
    bed.ann_heard(Some(7), "1 on my way", true);
    bed.ann_heard(Some(7), "1 on my way", true);
    assert_eq!(said(), vec!["on my way"]);
    // the same words sent again are a message of their own
    bed.ann_heard(Some(8), "1 on my way", true);
    assert_eq!(said(), vec!["on my way", "on my way"]);
    // a radio that began its ids anew: other words under one it used before
    bed.ann_heard(Some(7), "1 at the gate", true);
    assert_eq!(said(), vec!["on my way", "on my way", "at the gate"]);
    // to the room used last, from a packet without an id
    bed.ann_heard(None, "here now", true);
    assert_eq!(said().last().map(String::as_str), Some("here now"));
    assert!(bed.heard().is_empty());
}

#[test]
fn a_channels_packet_two_radios_hear_is_posted_once() {
    let bed = bed_of(config(), true);
    let _entered = bed.ctx.enter();
    let second = FakeHelper::new(config());
    let adapter = MeshAdapter::manual_of(driver(Arc::new(second.clone())));
    {
        let _authz = bed.ctx.disable_authz();
        radio_rows(&bed.facade, "MTB2", "MTR2", "/dev/another");
    }
    bed.open(&adapter, "MTB2");
    bed.until("MTR2", "statusId", |status| status == "MrsConnected");
    map_ops(&bed, "MTRB_1", BRIDGE);
    map_ops(&bed, "MTRB_2", "MTB2");
    bed.refresh();
    let said = || bed.messages().into_iter().map(|(_, said)| said).collect::<Vec<_>>();
    let until_said = |count: usize| {
        let until = Instant::now() + WAIT;
        while said().len() < count {
            assert!(Instant::now() < until, "{count} came: {:?}", said());
            bed.step();
        }
    };
    assert!(bed.fake.emit(&on_ops(7, "gate open")));
    until_said(1);
    // the second radio's comes before its next packet, which only it heard
    assert!(second.emit(&on_ops(7, "gate open")));
    assert!(second.emit(&on_ops(8, "gate open")));
    until_said(2);
    assert!(second.emit(&on_ops(9, "gate shut")));
    until_said(3);
    assert_eq!(said(), vec!["gate open", "gate open", "gate shut"]);
}

#[test]
fn an_admin_unlocks_a_meshtastic_radio_with_a_code_or_a_command_key() {
    const CODE: &str = "24681357";
    const ADDRESS: &str = "moqui.chat.ChatAddress";
    let bed = bed_with(
        r#"<moqui-conf><chat><mesh admin-commands="admin" admin-session-minutes="10" confirm-seconds="60"/></chat></moqui-conf>"#,
        config(),
        true,
    );
    let _entered = bed.ctx.enter();
    for permission in ["CHAT_COMMAND", "MESH_ADMIN", "SSH_SHELL"] {
        grant(&bed.facade, permission);
    }
    row(
        &bed.facade,
        "moqui.security.UserAuthcFactor",
        &[
            ("factorId", text("F1")),
            ("userId", text("alice")),
            ("factorTypeEnumId", text("UafSingleUse")),
            ("factorOption", text(&moqui_core::user::single_use_hash(CODE).unwrap())),
            ("fromDate", Value::I64(0)),
        ],
    );
    // marked trusted by another administrator
    row(
        &bed.facade,
        "moqui.chat.MeshAdminTrust",
        &[
            ("meshAdminTrustId", text("T1")),
            ("userId", text("alice")),
            ("grantedByUserId", text("bob")),
            ("reason", text("the site's only admin")),
            ("fromDate", Value::I64(0)),
        ],
    );
    bed.link();
    let set = |field: &str, value: Value| {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find(ADDRESS)
            .unwrap()
            .eq("externalKey", text(&key("a1")))
            .update_all(vec![(field.to_string(), value)])
            .unwrap();
    };
    set("adminEnabled", text("Y"));
    // the radio's messages carry no time: alone it is told what to do, with a code it opens
    bed.ann_says("unlock", true);
    assert_eq!(bed.heard(), vec![UNLOCK_NEEDS_CODE.to_string()]);
    bed.ann_says(&format!("unlock {CODE}"), true);
    assert!(bed.heard()[0].starts_with("Unlocked for 10 min"));
    bed.ann_says("lock", true);
    assert_eq!(bed.heard(), vec!["Locked."]);
    // a command whose packet has no id is not taken
    bed.ann_heard(None, "!status", true);
    assert_eq!(bed.heard(), vec![NO_MARK.to_string()]);
    // with a command key, its counter gives the order: the trusted mark unlocks
    let command_key: Vec<u8> = (100_u8..132).collect();
    set(
        "commandKey",
        text(&base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&command_key)),
    );
    bed.ann_says(&format!("unlock ~1.{}", command_mac(&command_key, 1, "unlock")), true);
    assert!(bed.heard()[0].starts_with("Unlocked for 10 min"));
}

#[test]
fn a_helper_not_installed_says_so_on_its_row_and_the_other_radios_go_on() {
    let bed = bed_of(config(), true);
    let _entered = bed.ctx.enter();
    {
        let _authz = bed.ctx.disable_authz();
        radio_rows(&bed.facade, "MTB2", "MTR2", "/dev/another");
    }
    let missing = MeshAdapter::manual_of(driver(Arc::new(CommandSpawn {
        program: "moqui-gpl-helper-not-installed-for-this-test".to_string(),
        env: Vec::new(),
    })));
    bed.open(&missing, "MTB2");
    let error = bed.until("MTR2", "lastError", |text| !text.is_empty());
    assert!(error.starts_with("needs moqui-gpl-helper installed"), "{error}");
    assert_eq!(bed.field(RADIO_STATE, "meshRadioId", "MTR2", "helperFound"), "N");
    assert_eq!(
        bed.field(RADIO_STATE, "meshRadioId", "MTR2", "statusId"),
        "MrsNotConnected"
    );
    // the first radio goes on
    assert_eq!(
        bed.field(RADIO_STATE, "meshRadioId", RADIO_ID, "statusId"),
        "MrsConnected"
    );
    bed.link();
}

#[test]
fn a_helper_that_ends_is_started_again_and_one_of_another_version_is_refused() {
    let bed = bed_of(config(), true);
    let _entered = bed.ctx.enter();
    bed.fake.end();
    let error = bed.until(RADIO_ID, "statusId", |status| status == "MrsNotConnected");
    assert_eq!(error, "MrsNotConnected");
    assert!(bed
        .field(RADIO_STATE, "meshRadioId", RADIO_ID, "lastError")
        .starts_with("the helper ended"));
    bed.until(RADIO_ID, "statusId", |status| status == "MrsConnected");
    assert_eq!(bed.fake.spawns(), 2);
    drop(_entered);
    drop(bed);

    let mut old = config();
    old.protocol = 99;
    let bed = bed_of(old, false);
    let _entered = bed.ctx.enter();
    let error = bed.until(RADIO_ID, "lastError", |text| !text.is_empty());
    assert!(error.contains("another protocol version"), "{error}");
    assert_eq!(
        bed.field(RADIO_STATE, "meshRadioId", RADIO_ID, "statusId"),
        "MrsNotConnected"
    );
}

#[test]
fn a_radios_airtime_is_its_own_share_of_the_last_hour() {
    let bed = bed_of(config(), true);
    let _entered = bed.ctx.enter();
    bed.refresh();
    let field = |name: &str| bed.field(RADIO_STATE, "meshRadioId", RADIO_ID, name);
    assert_eq!(field("airUtilTxPct"), "0.5");
    assert_eq!(field("channelUtilPct"), "12.5");
    assert_eq!(field("airtimeMeasured"), "Y");
    // 0.5% of the hour's window, compared with the budget's share (1%: the US has no duty cycle known)
    let radio = bed.adapter.inner().radio(BRIDGE).unwrap();
    assert_eq!(radio.meter.used(radio.meter.now()), 18_000);
    assert_eq!(radio.meter.budget().share_pct, 1.0);
    assert_eq!(field("airtimeUsedMs"), "18000");
}

#[test]
fn a_meshtastic_radios_clock_is_never_set_from_here_and_it_has_its_gauges() {
    let bed = bed_of(config(), true);
    let _entered = bed.ctx.enter();
    // the server's clock sure: a MeshCore radio's would be set; this network keeps its own (CM15)
    moqui_core::service::clock_sync::set_for_factory(
        bed.ctx.factory(),
        Some(moqui_core::service::clock_sync::ClockSync::Synced),
    );
    bed.refresh();
    let sessions = bed.sessions.borrow();
    let (session, _) = sessions.first().expect("the radio's session");
    assert!(!session.radio.driver.takes_clock());
    assert!(!session.clock_set, "no clock set on a radio that keeps its own");
    // its per-radio gauges, as a MeshCore radio's (CM16)
    assert_eq!(crate::mesh::health::gauged(), 1);
}
