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

//! Rooms across several networks (plans/archive/Chat-Mesh.md §4.13, CM7) on the bed's in-memory adapters and simulated
//! clock: what one bridge brings in goes to each of the room's other outbound mappings once, named with its sender and
//! network, never back; the origin mark kept out of the text, carried on, and its echoes, copies and hop limit; and two
//! servers relaying the same networks, in one process, with the networks between them simulated, crossing once each
//! without a loop.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::relay::set_test_server;
use super::super::{room_tag, server_mark, strip_mark, RelayMark};

/// The bridge types whose test adapter carries relay marks: all but SMS, which never does.
fn marks(type_enum_id: &str) -> bool {
    type_enum_id != "CbtSms"
}
use super::*;

/// One mapping of a relay bed: the bridge, its type, the external room and the direction.
struct Link {
    bridge: &'static str,
    type_enum_id: &'static str,
    external: &'static str,
    direction: &'static str,
}

const fn link(
    bridge: &'static str,
    type_enum_id: &'static str,
    external: &'static str,
    direction: &'static str,
) -> Link {
    Link {
        bridge,
        type_enum_id,
        external,
        direction,
    }
}

/// A server: a room of alice's mapped to `links`, each bridge with its own in-memory network (adapter `<name>-<bridge>`),
/// mapping `M<bridge>`, inbound token `token-<bridge>`.
struct Server {
    ctx: ExecutionContext,
    facade: EntityFacade,
    room: String,
    adapters: HashMap<&'static str, Arc<TestAdapter>>,
    mark: String,
    now: i64,
}

fn server(name: &str, links: &[Link]) -> Server {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    set_test_server(ctx.factory(), name);
    let mut adapters = HashMap::new();
    for link in links {
        let adapter = if marks(link.type_enum_id) {
            TestAdapter::marking(&format!("{name}-{}", link.bridge))
        } else {
            TestAdapter::new(&format!("{name}-{}", link.bridge), true, true)
        };
        register_adapter(ctx.factory(), adapter.clone());
        adapters.insert(link.bridge, adapter);
    }
    let (room, mark) = {
        let _entered = ctx.enter();
        for id in ["alice", "bob"] {
            row(
                &facade,
                "moqui.security.UserAccount",
                &[
                    ("userId", text(id)),
                    ("username", text(id)),
                    ("userFullName", text(&id.to_ascii_uppercase())),
                ],
            );
        }
        // the types' labels: a description, and an optionValue where the description is long
        for (id, description, label) in [
            ("CbtXmpp", "XMPP", None),
            ("CbtSms", "SMS", None),
            ("CbtTelegram", "Telegram", None),
            ("CbtSlack", "Slack", None),
            ("CbtMeshTest", "MeshCore radio", Some("Mesh")),
        ] {
            let mut fields = vec![
                ("enumId", text(id)),
                ("enumTypeId", text("ChatBridgeType")),
                ("description", text(description)),
            ];
            if let Some(label) = label {
                fields.push(("optionValue", text(label)));
            }
            row(&facade, "moqui.basic.Enumeration", &fields);
        }
        for link in links {
            row(
                &facade,
                "moqui.chat.ChatBridge",
                &[
                    ("chatBridgeId", text(link.bridge)),
                    ("typeEnumId", text(link.type_enum_id)),
                    ("adapterName", text(&format!("{name}-{}", link.bridge))),
                    ("name", text(&format!("Network {}", link.bridge))),
                    ("statusId", text("CbsConnected")),
                    (
                        "inboundTokenHash",
                        text(&super::super::sha256_hex(&format!("token-{}", link.bridge))),
                    ),
                ],
            );
        }
        login("alice");
        let room = out_text(
            &ok(
                &format!("{CHAT}.create#Room"),
                &[
                    ("roomTypeEnumId", text("private")),
                    ("roomName", text("Relayed")),
                    ("memberUserIdList", Value::List(vec![text("bob")])),
                ],
            ),
            "chatRoomId",
        );
        for link in links {
            row(
                &facade,
                "moqui.chat.ChatRoomBridge",
                &[
                    ("chatRoomBridgeId", text(&format!("M{}", link.bridge))),
                    ("chatRoomId", text(&room)),
                    ("chatBridgeId", text(link.bridge)),
                    ("externalRoomId", text(link.external)),
                    ("directionEnumId", text(link.direction)),
                    ("fromDate", Value::I64(now())),
                ],
            );
        }
        (room, server_mark(ctx.factory(), &facade).unwrap())
    };
    Server {
        ctx,
        facade,
        room,
        adapters,
        mark,
        now: now(),
    }
}

/// One item as a network gives it.
#[derive(Clone, Debug)]
struct Wire {
    id: String,
    from: String,
    name: String,
    text: String,
    relay_mark: Option<String>,
    /// The network's own metadata of the item.
    metadata: Option<serde_json::Value>,
}

fn wire(id: &str, from: &str, name: &str, text: &str) -> Wire {
    Wire {
        id: id.to_string(),
        from: from.to_string(),
        name: name.to_string(),
        text: text.to_string(),
        relay_mark: None,
        metadata: None,
    }
}

impl Server {
    fn adapter(&self, bridge: &str) -> &TestAdapter {
        self.adapters
            .get(bridge)
            .unwrap_or_else(|| panic!("no bridge {bridge}"))
    }

    /// `item` from the network of `bridge`, in its room `external`: (outcome, reason, eventSeq).
    fn ingest(&self, bridge: &str, external: &str, item: &Wire) -> (String, String, i64) {
        let mut entry = json!({"itemId": "i1", "type": "message", "externalRoomId": external,
            "externalEventId": item.id, "externalUserId": item.from, "displayName": item.name, "text": item.text});
        if let Some(mark) = &item.relay_mark {
            entry["relayMark"] = json!(mark);
        }
        if let Some(metadata) = &item.metadata {
            entry["metadata"] = metadata.clone();
        }
        let out = call(
            &format!("{BRIDGES}.ingest#Event"),
            &[
                ("chatBridgeId", text(bridge)),
                ("token", text(&format!("token-{bridge}"))),
                ("transactionId", text(&format!("T-{}", item.id))),
                ("itemList", moqui_lib::json::from_json(&json!([entry]))),
            ],
        );
        assert_eq!(errors(), "");
        let first = maps(out.get("outcomeList")).remove(0);
        (
            field(&first, "outcome"),
            field(&first, "reasonCode"),
            field(&first, "eventSeq").parse().unwrap_or(-1),
        )
    }

    fn round(&self, offset: i64) {
        let _authz = self.ctx.disable_authz();
        ok(
            &format!("{BRIDGES}.run#BridgeDeliveries"),
            &[("nowMillis", Value::I64(self.now + offset))],
        );
    }

    /// The mappings event `seq` goes out on, sorted.
    fn deliveries(&self, seq: i64) -> Vec<String> {
        let _authz = self.ctx.disable_authz();
        let mut mappings: Vec<String> = self
            .facade
            .find("moqui.chat.ChatBridgeDelivery")
            .unwrap()
            .eq("chatRoomId", text(&self.room))
            .eq("eventSeq", Value::I64(seq))
            .list()
            .unwrap()
            .values()
            .iter()
            .map(|row| row.get("chatRoomBridgeId").map(to_plain_string).unwrap_or_default())
            .collect();
        mappings.sort();
        mappings
    }

    fn body(&self, seq: i64) -> String {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", text(&self.room))
            .eq("eventSeq", Value::I64(seq))
            .one()
            .unwrap()
            .and_then(|row| row.get("bodyText").map(to_plain_string))
            .unwrap_or_default()
    }

    fn messages(&self) -> i64 {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", text(&self.room))
            .eq("eventTypeEnumId", text("CetMessage"))
            .count()
            .unwrap()
    }

    /// The metadata kept with the external event `id` of `bridge`.
    fn metadata(&self, bridge: &str, id: &str) -> serde_json::Value {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatEventExternal")
            .unwrap()
            .eq("chatBridgeId", text(bridge))
            .eq("externalEventId", text(id))
            .one()
            .unwrap()
            .and_then(|row| row.get("metadataJson").map(to_plain_string))
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or(serde_json::Value::Null)
    }
}

fn sends(adapter: &TestAdapter) -> Vec<(Option<String>, Option<String>, Option<String>)> {
    adapter
        .sent()
        .into_iter()
        .map(|sent| (sent.text, sent.label, sent.mark))
        .collect()
}

fn some(value: &str) -> Option<String> {
    Some(value.to_string())
}

#[test]
fn the_text_form_of_a_mark() {
    let (text, mark) = strip_mark("Ana (XMPP): hi there §abcdef.efghij ");
    assert_eq!(text, "Ana (XMPP): hi there");
    assert_eq!(mark.unwrap().to_string(), "abcdef.efghij");
    for whole in [
        "costs §5",
        "§abcdef.efghij",
        "glued§abcdef.efghij",
        "upper §ABCDEF.efghij",
        "no hop §abcdef",
        "short §abcd.efghij",
        "not at the end §abcdef.efghij and more",
    ] {
        assert_eq!(strip_mark(whole), (whole.to_string(), None), "{whole}");
    }
    let mark = RelayMark::parse("abcdef.aaaaaa.bbbbbb.cccccc").unwrap();
    assert!(mark.holds("bbbbbb") && !mark.holds("abcdef"), "a hop, not the origin");
    let full = mark.passed_on("dddddd").unwrap();
    assert_eq!(full.to_string(), "abcdef.aaaaaa.bbbbbb.cccccc.dddddd");
    assert_eq!(full.passed_on("eeeeee"), None, "past the most servers");
    let far = RelayMark::parse("abcdef.aaaaaa.bbbbbb.cccccc.dddddd.eeeeee").unwrap();
    assert_eq!(far.hops.len(), 5, "read with any number of hops, to be relayed nowhere");
    let tag = room_tag("CbtXmpp", "ops@conference.example");
    assert_eq!(tag, room_tag("CbtXmpp", "ops@conference.example"), "stable");
    assert_ne!(tag, room_tag("CbtSms", "ops@conference.example"));
    assert!(
        RelayMark::parse(&format!("{tag}.{tag}")).is_some(),
        "{tag} is six base32 characters"
    );
}

/// What came in from one bridge goes to each of the room's other outbound mappings once, named with its sender and
/// network, and not back; an inbound-only mapping gets nothing and an outbound-only one takes nothing in; a local
/// user's message goes out under their name alone, with no mark.
#[test]
fn a_message_from_one_bridge_goes_to_each_other_once_named() {
    let a = server(
        "fan",
        &[
            link("X", "CbtXmpp", "ops@conference.example", "CrbBoth"),
            link("S", "CbtSms", "+15550001111/+15550002222", "CrbBoth"),
            link("M", "CbtMeshTest", "ops-channel", "CrbBoth"),
            link("I", "CbtTelegram", "tg-ops", "CrbIn"),
            link("O", "CbtSlack", "C0OPS", "CrbOut"),
        ],
    );
    let _entered = a.ctx.enter();
    let (outcome, _, seq) = a.ingest(
        "X",
        "ops@conference.example",
        &wire("x-1", "ana@example", "Ana", "hello all"),
    );
    assert_eq!(outcome, "accepted");
    assert_eq!(
        a.deliveries(seq),
        vec!["MM", "MO", "MS"],
        "once to each other outbound mapping"
    );
    a.round(0);
    a.round(MINUTE);
    let mark = format!("{}.{}", room_tag("CbtXmpp", "ops@conference.example"), a.mark);
    for bridge in ["S", "M", "O"] {
        let carried = if bridge == "S" { None } else { Some(mark.clone()) };
        assert_eq!(
            sends(a.adapter(bridge)),
            vec![(some("hello all"), some("Ana (XMPP)"), carried)],
            "{bridge}: the mark only to an adapter that carries marks"
        );
    }
    assert!(a.adapter("X").sent().is_empty(), "not back to where it came from");
    assert!(
        a.adapter("I").sent().is_empty(),
        "nothing out on an inbound-only mapping"
    );

    let (outcome, reason, _) = a.ingest("O", "C0OPS", &wire("o-1", "U1", "Ola", "from slack"));
    assert_eq!((outcome.as_str(), reason.as_str()), ("rejected", "notInbound"));

    let (outcome, _, seq) = a.ingest("I", "tg-ops", &wire("t-1", "tg-7", "Bo", "from telegram"));
    assert_eq!(outcome, "accepted");
    assert_eq!(a.deliveries(seq), vec!["MM", "MO", "MS", "MX"]);
    a.round(2 * MINUTE);
    assert_eq!(a.adapter("M").sent()[1].label.as_deref(), Some("Bo (Telegram)"));

    login("alice");
    let local = out_number(
        &ok(
            &format!("{CHAT}.send#Message"),
            &[("chatRoomId", text(&a.room)), ("body", text("<p>from alice</p>"))],
        ),
        "eventSeq",
    );
    assert_eq!(a.deliveries(local), vec!["MM", "MO", "MS", "MX"]);
    a.round(3 * MINUTE);
    let last = a.adapter("M").sent().pop().unwrap();
    assert_eq!(
        (last.label.as_deref(), last.mark),
        (Some("ALICE"), None),
        "a local user's message names them alone, with no mark"
    );
}

/// A relayed message's mark is kept out of its text and in its metadata, and carried on with this server's after it; a
/// copy with this server's mark is an echo, one from a room this room takes in a duplicate (and so are their edits),
/// none goes back into the room it began in, and one past the most servers is posted and goes nowhere. A bridge whose
/// adapter carries no marks (SMS) has none read: a person there cannot append one to keep a message from this server.
/// A copy from a room whose bridge is not connected is posted, as its direct copy may never come.
#[test]
fn the_origin_mark_is_kept_out_of_the_text_and_carried_on() {
    let a = server(
        "mark",
        &[
            link("X", "CbtXmpp", "ops@conference.example", "CrbBoth"),
            link("M", "CbtMeshTest", "ops-channel", "CrbBoth"),
            link("O", "CbtSlack", "C0OPS", "CrbOut"),
            link("P", "CbtSms", "+15550001111/+15550002222", "CrbBoth"),
        ],
    );
    let _entered = a.ctx.enter();
    let ours = a.mark.clone();
    let (outcome, _, seq) = a.ingest(
        "M",
        "ops-channel",
        &wire("m-1", "node-b", "Node B", "Ana (XMPP): hi there §abcdef.efghij"),
    );
    assert_eq!(outcome, "accepted");
    assert_eq!(a.body(seq), "Ana (XMPP): hi there", "the mark is not shown in the room");
    assert_eq!(a.metadata("M", "m-1")["relayMark"], "abcdef.efghij");
    assert_eq!(a.deliveries(seq), vec!["MO", "MP", "MX"]);
    a.round(0);
    assert_eq!(
        sends(a.adapter("X")),
        vec![(
            some("Ana (XMPP): hi there"),
            some("Node B (Mesh)"),
            Some(format!("abcdef.efghij.{ours}"))
        )]
    );

    // this server's own relay, come back through another: an echo, kept; its edit changes nothing
    let (outcome, _, _) = a.ingest(
        "M",
        "ops-channel",
        &wire("m-2", "node-b", "Node B", &format!("again §abcdef.{ours}")),
    );
    assert_eq!(outcome, "echo");
    assert_eq!(a.metadata("M", "m-2")["relayDrop"], "own");
    let edit = call(
        &format!("{BRIDGES}.ingest#Event"),
        &[
            ("chatBridgeId", text("M")),
            ("token", text("token-M")),
            ("transactionId", text("T-m-2-edit")),
            (
                "itemList",
                moqui_lib::json::from_json(
                    &json!([{"itemId": "e1", "type": "edit", "externalRoomId": "ops-channel",
                    "externalEventId": "m-2-edit", "externalUserId": "node-b", "relatesToExternalEventId": "m-2",
                    "text": "again, edited"}]),
                ),
            ),
        ],
    );
    assert_eq!(outcomes(&edit)[0].1, "echo");

    // a copy of what came in from the XMPP room this room takes in directly: a duplicate
    let from_x = room_tag("CbtXmpp", "ops@conference.example");
    let (outcome, _, _) = a.ingest(
        "M",
        "ops-channel",
        &wire("m-3", "node-b", "Node B", &format!("copy §{from_x}.wxyzab")),
    );
    assert_eq!(outcome, "duplicate");
    assert_eq!(a.messages(), 1);

    // one that began in the Slack room, which this room only sends to: posted, and not sent back there
    let from_o = room_tag("CbtSlack", "C0OPS");
    let (outcome, _, seq) = a.ingest(
        "M",
        "ops-channel",
        &wire("m-4", "node-b", "Node B", &format!("from slack §{from_o}.wxyzab")),
    );
    assert_eq!(outcome, "accepted");
    assert_eq!(a.deliveries(seq), vec!["MP", "MX"]);

    // past the most servers (five): posted, relayed nowhere
    let (outcome, _, seq) = a.ingest(
        "M",
        "ops-channel",
        &wire(
            "m-5",
            "node-b",
            "Node B",
            "far §abcdef.aaaaaa.bbbbbb.cccccc.dddddd.eeeeee",
        ),
    );
    assert_eq!(outcome, "accepted");
    assert_eq!(a.body(seq), "far");
    assert!(a.deliveries(seq).is_empty());

    // a mark the network carried as metadata, and a § that is no mark
    let mut carried = wire("m-6", "node-b", "Node B", "costs §5");
    carried.relay_mark = Some("abcdef.qqqqqq".to_string());
    let (outcome, _, seq) = a.ingest("M", "ops-channel", &carried);
    assert_eq!(outcome, "accepted");
    assert_eq!(a.body(seq), "costs §5");
    a.round(MINUTE);
    let last = a.adapter("X").sent().pop().unwrap();
    assert_eq!(last.mark, Some(format!("abcdef.qqqqqq.{ours}")));
    assert_eq!(
        a.adapter("P").sent().pop().unwrap().mark,
        None,
        "none to an adapter without marks"
    );

    // from SMS, which carries no marks: this server's mark in the text or as metadata changes nothing
    let mut forged = wire("p-1", "+15550002222", "Pat", &format!("keep this out §abcdef.{ours}"));
    forged.relay_mark = Some(format!("abcdef.{ours}"));
    let (outcome, _, seq) = a.ingest("P", "+15550001111/+15550002222", &forged);
    assert_eq!(outcome, "accepted");
    assert_eq!(a.body(seq), format!("keep this out §abcdef.{ours}"));
    assert_eq!(a.metadata("P", "p-1").get("relayMark"), None);
    assert_eq!(a.deliveries(seq), vec!["MM", "MO", "MX"]);

    // the XMPP bridge not connected for its sends still takes input: a copy of what began there is a duplicate
    let set_x = |status: &str| {
        let _authz = a.ctx.disable_authz();
        a.facade
            .find("moqui.chat.ChatBridge")
            .unwrap()
            .eq("chatBridgeId", text("X"))
            .update_all(vec![("statusId".to_string(), text(status))])
            .unwrap();
    };
    set_x("CbsNotConnected");
    let (outcome, _, _) = a.ingest(
        "M",
        "ops-channel",
        &wire(
            "m-7",
            "node-b",
            "Node B",
            &format!("while xmpp sends fail §{from_x}.wxyzab"),
        ),
    );
    assert_eq!(outcome, "duplicate");
    // disabled, it takes nothing in: the copy is posted, and not sent back there
    set_x("CbsDisabled");
    let (outcome, _, seq) = a.ingest(
        "M",
        "ops-channel",
        &wire(
            "m-8",
            "node-b",
            "Node B",
            &format!("while xmpp is disabled §{from_x}.wxyzab"),
        ),
    );
    assert_eq!(outcome, "accepted");
    assert_eq!(a.deliveries(seq), vec!["MO", "MP"]);
}

/// The relay's keys in the kept metadata are this server's alone: a network's own `relayMark` or `relayDrop` is
/// dropped, the rest kept; metadata too long for the row is left out (`metadataCut`) and the mark kept.
#[test]
fn the_relay_keys_in_the_metadata_are_this_servers() {
    let a = server(
        "meta",
        &[
            link("M", "CbtMeshTest", "ops-channel", "CrbBoth"),
            link("P", "CbtSms", "+15550001111/+15550002222", "CrbBoth"),
        ],
    );
    let _entered = a.ctx.enter();
    let mut item = wire("m-1", "node-b", "Node B", "hi §abcdef.efghij");
    item.metadata = Some(json!({"relayMark": "zzzzzz.zzzzzz", "relayDrop": "own", "postback": "yes"}));
    assert_eq!(a.ingest("M", "ops-channel", &item).0, "accepted");
    let kept = a.metadata("M", "m-1");
    assert_eq!(kept["relayMark"], "abcdef.efghij");
    assert_eq!(kept.get("relayDrop"), None);
    assert_eq!(kept["postback"], "yes");

    let mut item = wire("p-1", "+15550002222", "Pat", "from sms");
    item.metadata = Some(json!({"relayMark": "abcdef.efghij"}));
    assert_eq!(a.ingest("P", "+15550001111/+15550002222", &item).0, "accepted");
    assert_eq!(
        a.metadata("P", "p-1"),
        serde_json::Value::Null,
        "nothing of a mark from SMS"
    );

    let mut item = wire("m-2", "node-b", "Node B", "long §abcdef.efghij");
    item.metadata = Some(json!({"note": "x".repeat(5000)}));
    assert_eq!(a.ingest("M", "ops-channel", &item).0, "accepted");
    assert_eq!(
        a.metadata("M", "m-2"),
        json!({"metadataCut": true, "relayMark": "abcdef.efghij"})
    );
}

/// One relay mark for a whole cluster: made once in the database, so two nodes on one database have the same, and
/// another database (another deployment) its own.
#[test]
fn the_server_mark_is_kept_once_in_the_database() {
    let facade = crate::testing::open();
    let node = |facade: &EntityFacade| {
        let ctx = ExecutionContextFactory::test_context_in(
            "",
            crate::service::ServicePools::idle(),
            crate::context::framework_dir(),
        );
        ctx.factory().set_entity(facade.clone());
        let _entered = ctx.enter();
        server_mark(ctx.factory(), facade).unwrap()
    };
    let first = node(&facade);
    assert_eq!(node(&facade), first, "another node of the cluster");
    let rows = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade.find("moqui.chat.ChatRelayIdentity").unwrap().count().unwrap()
    };
    assert_eq!(rows, 1);
    assert_ne!(node(&crate::testing::open()), first, "another deployment");
    assert!(RelayMark::parse(&format!("{first}.{first}")).is_some());
}

/// Two networks as the servers see them, each server's sends put on them by its adapters, and every new item given to
/// every server on that network (its own as the network's echo), until nothing new comes; at most `rounds` passes.
struct Networks<'a> {
    servers: Vec<(&'a Server, Vec<OnNetwork>)>,
    items: HashMap<&'static str, Vec<Wire>>,
}

/// A server's bridge on a network, and how many of the network's items it was given.
struct OnNetwork {
    network: &'static str,
    bridge: &'static str,
    taken: usize,
}

impl<'a> Networks<'a> {
    /// Each server with its (network, bridge) pairs; each network's external room is the network's name.
    fn new(servers: Vec<(&'a Server, Vec<(&'static str, &'static str)>)>) -> Self {
        Self {
            servers: servers
                .into_iter()
                .map(|(server, links)| {
                    (
                        server,
                        links
                            .into_iter()
                            .map(|(network, bridge)| OnNetwork {
                                network,
                                bridge,
                                taken: 0,
                            })
                            .collect(),
                    )
                })
                .collect(),
            items: HashMap::new(),
        }
    }

    fn post(&mut self, network: &'static str, item: Wire) {
        self.items.entry(network).or_default().push(item);
    }

    /// Pass items until nothing new comes; the outcomes each server had.
    fn settle(&mut self, rounds: usize) -> Vec<String> {
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut outcomes = Vec::new();
        for pass in 0..rounds {
            let mut moved = false;
            for (index, (server, links)) in self.servers.iter_mut().enumerate() {
                let _entered = server.ctx.enter();
                for link in links.iter_mut() {
                    let (network, bridge) = (link.network, link.bridge);
                    let items = self.items.get(network).cloned().unwrap_or_default();
                    for item in &items[link.taken..] {
                        let (outcome, _, _) = server.ingest(bridge, network, item);
                        outcomes.push(format!("{index} {network} {} {outcome}", item.id));
                        moved = true;
                    }
                    link.taken = items.len();
                }
                server.round(i64::try_from(pass).unwrap() * MINUTE);
                for &OnNetwork { network, bridge, .. } in links.iter() {
                    let sent = server.adapter(bridge).sent();
                    let key = format!("{index}-{bridge}");
                    let from = *seen.get(&key).unwrap_or(&0);
                    for message in &sent[from..] {
                        let request_text = message.text.clone().unwrap_or_default();
                        let body = match &message.mark {
                            Some(mark) => format!("{request_text} §{mark}"),
                            None => request_text,
                        };
                        let label = message.label.clone().unwrap_or_default();
                        self.items.entry(network).or_default().push(Wire {
                            id: message.remote_id.clone(),
                            from: format!("bot-{index}"),
                            name: format!("Server {index}"),
                            text: format!("{label}: {body}"),
                            relay_mark: None,
                            metadata: None,
                        });
                        moved = true;
                    }
                    seen.insert(key, sent.len());
                }
            }
            if !moved {
                return outcomes;
            }
        }
        panic!("still moving after {rounds} passes: {outcomes:?}");
    }

    fn count(&self, network: &str) -> usize {
        self.items.get(network).map_or(0, Vec::len)
    }
}

/// Two servers that both relay the same XMPP room and mesh channel: a message crosses from one network to the other
/// once from each server, each room has it once, and nothing comes back or loops. Then a chain, one server on XMPP
/// and the mesh and the other on the mesh and SMS: a message from each end reaches the other end once.
#[test]
fn two_servers_relaying_the_same_networks_do_not_loop() {
    let both = [
        link("X", "CbtXmpp", "xmpp", "CrbBoth"),
        link("M", "CbtMeshTest", "mesh", "CrbBoth"),
    ];
    let a = server("pair-a", &both);
    let b = server("pair-b", &both);
    assert_ne!(a.mark, b.mark);
    let mut networks = Networks::new(vec![
        (&a, vec![("xmpp", "X"), ("mesh", "M")]),
        (&b, vec![("xmpp", "X"), ("mesh", "M")]),
    ]);
    networks.post("xmpp", wire("xmpp-ana-1", "ana@example", "Ana", "hello"));
    let outcomes = networks.settle(6);
    assert_eq!(networks.count("xmpp"), 1, "nothing comes back: {outcomes:?}");
    assert_eq!(networks.count("mesh"), 2, "once from each server: {outcomes:?}");
    for server in [&a, &b] {
        let _entered = server.ctx.enter();
        assert_eq!(server.messages(), 1, "{outcomes:?}");
    }
    assert!(
        outcomes.iter().filter(|line| line.ends_with(" echo")).count() == 2
            && outcomes.iter().filter(|line| line.ends_with(" duplicate")).count() == 2,
        "each server's own relay an echo, the other's a copy: {outcomes:?}"
    );

    let a = server(
        "chain-a",
        &[
            link("X", "CbtXmpp", "xmpp", "CrbBoth"),
            link("M", "CbtMeshTest", "mesh", "CrbBoth"),
        ],
    );
    let b = server(
        "chain-b",
        &[
            link("M", "CbtMeshTest", "mesh", "CrbBoth"),
            link("S", "CbtSms", "sms", "CrbBoth"),
        ],
    );
    let mut networks = Networks::new(vec![
        (&a, vec![("xmpp", "X"), ("mesh", "M")]),
        (&b, vec![("mesh", "M"), ("sms", "S")]),
    ]);
    networks.post("xmpp", wire("xmpp-ana-1", "ana@example", "Ana", "from xmpp"));
    networks.post("sms", wire("sms-bo-1", "+15550003333", "Bo", "from sms"));
    let outcomes = networks.settle(6);
    assert_eq!(
        (networks.count("xmpp"), networks.count("mesh"), networks.count("sms")),
        (2, 2, 2),
        "{outcomes:?}"
    );
    assert_eq!(
        networks.items["sms"][1].text, "Server 0 (Mesh): Ana (XMPP): from xmpp",
        "named at each network; SMS carries no mark"
    );
    let tag = room_tag("CbtSms", "sms");
    assert_eq!(
        networks.items["xmpp"][1].text,
        format!("Server 1 (Mesh): Bo (SMS): from sms §{tag}.{}.{}", b.mark, a.mark),
        "the mark carried through both servers"
    );
    for server in [&a, &b] {
        let _entered = server.ctx.enter();
        assert_eq!(server.messages(), 2, "{outcomes:?}");
    }
}
