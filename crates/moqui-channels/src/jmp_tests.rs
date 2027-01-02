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

//! A JMP number (plans/archive/JMP-Chat.md J3) against a recording federation link: the gateway's stanzas as the host's router
//! hands them to `receive#JmpStanza` (hand-written to the documented forms until J0 captures real ones), and what the
//! adapter sends back. A text each way with its receipt, a file each way, a group text (the pair room's, until J0), the refusals of a stanza not
//! from the number's gateway, the bot's room both ways, and a text and a call sharing the pair room.
//!
//! The link is the process's one ([`moqui_core::comms::install_xmpp_link`]), shared by these tests: each bed has a number
//! of its own and reads only the stanzas from it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use moqui_core::comms::XmppLink;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::{to_plain_string, Value};

const THEIRS: &str = "+15557778888";
const OTHER: &str = "+15556667777";
const GATEWAY: &str = "cheogram.com";
const DOMAIN: &str = "moqui.test";

// ---- the recording link ----

#[derive(Default)]
struct Recorder {
    sent: Mutex<Vec<String>>,
}

impl XmppLink for Recorder {
    fn send(&self, stanza_xml: &str) -> Result<(), String> {
        self.sent.lock().unwrap().push(stanza_xml.to_string());
        Ok(())
    }

    fn request(&self, _iq_xml: &str, _timeout: Duration) -> Result<String, String> {
        Err("no requests here".to_string())
    }
}

fn recorder() -> Arc<Recorder> {
    static RECORDER: OnceLock<Arc<Recorder>> = OnceLock::new();
    RECORDER
        .get_or_init(|| {
            let recorder = Arc::new(Recorder::default());
            moqui_core::comms::install_xmpp_link(recorder.clone());
            recorder
        })
        .clone()
}

// ---- the bed ----

struct Bed {
    ctx: ExecutionContext,
    facade: EntityFacade,
    /// The number of this bed, its bridge's.
    ours: &'static str,
    bridge: String,
}

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn text(value: &str) -> Value {
    Value::string(value)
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

/// alice's JMP number `ours` (routed to her, granted to her and bob), its texts through an `sms-jmp` bridge, on a server
/// whose XMPP domain is moqui.test.
fn bed(ours: &'static str) -> Bed {
    recorder();
    moqui_lib::env::set_property("moqui_conf__channels__public_url", "https://moqui.example.test");
    moqui_lib::env::set_property("moqui_conf__channels__media_key", "a-test-media-key");
    // the files' links are the XMPP node's upload URLs, as the host resolves them when the node starts
    moqui_lib::env::set_property("xmpp_resolved_upload_url", "https://upload.moqui.test");
    moqui_lib::env::set_property("moqui_conf__xmpp_server__upload__secret", "a-test-upload-secret");
    let ctx = ExecutionContextFactory::test_context_in(
        &format!(r#"<moqui-conf><xmpp-server enabled="true" domain="{DOMAIN}"/></moqui-conf>"#),
        moqui_core::service::ServicePools::inline(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let bridge = format!("JMP{}", &ours[ours.len() - 4..]);
    {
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
        let config = serde_json::json!({"number": ours, "gateway": GATEWAY, "allowInternalAddresses": true});
        row(
            &facade,
            "moqui.chat.ChatBridge",
            &[
                ("chatBridgeId", text(&bridge)),
                ("typeEnumId", text("CbtSms")),
                ("adapterName", text(super::ADAPTER)),
                ("name", text("JMP")),
                ("ownerUserId", text("alice")),
                ("statusId", text("CbsNotConnected")),
                ("configJson", text(&config.to_string())),
            ],
        );
        row(
            &facade,
            "moqui.call.PhoneNumber",
            &[
                ("phoneNumber", text(ours)),
                ("messagingBridgeId", text(&bridge)),
                ("routeTypeEnumId", text("PnrUser")),
                ("routeId", text("alice")),
            ],
        );
        for user in ["alice", "bob"] {
            row(
                &facade,
                "moqui.call.PhoneNumberUser",
                &[
                    ("phoneNumber", text(ours)),
                    ("userId", text(user)),
                    ("fromDate", Value::I64(now() - 60_000)),
                ],
            );
        }
        row(
            &facade,
            "moqui.call.VoicePolicy",
            &[("voicePolicyId", text("DEFAULT")), ("homeCountryCode", text("1"))],
        );
    }
    Bed {
        ctx,
        facade,
        ours,
        bridge,
    }
}

impl Bed {
    /// A message stanza from `from` (a full JID) on a stream authenticated for `domain` to our number, as the host's
    /// router hands it over (a fresh request context, no user): its outcome and reason.
    fn stanza_in(&self, domain: &str, from: &str, extra: &[(&str, Value)]) -> (String, String) {
        let context = self.ctx.factory().new_context();
        let _entered = context.enter();
        let mut parameters = vec![
            ("domain", text(domain)),
            ("number", text(self.ours)),
            ("from", text(from)),
            ("stanza", text("message")),
            ("type", text("chat")),
        ];
        parameters.extend(extra.iter().cloned());
        let out = call("org.moqui.call.SmsServices.receive#JmpStanza", &parameters);
        errors();
        (out_text(&out, "outcome"), out_text(&out, "reasonCode"))
    }

    fn text_in(&self, from_number: &str, id: &str, body: &str) -> (String, String) {
        self.stanza_in(
            GATEWAY,
            &format!("{from_number}@{GATEWAY}/phone"),
            &[("id", text(id)), ("body", text(body))],
        )
    }

    /// The stanzas sent from our number's JID so far, taken.
    fn sent(&self) -> Vec<String> {
        let from = format!("from='{}@{DOMAIN}'", self.ours);
        let recorder = recorder();
        let mut all = recorder.sent.lock().unwrap();
        let (mine, others): (Vec<String>, Vec<String>) = all.drain(..).partition(|stanza| stanza.contains(&from));
        *all = others;
        mine
    }

    fn room_of(&self, external: &str) -> Option<String> {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatRoomBridge")
            .unwrap()
            .eq("chatBridgeId", text(&self.bridge))
            .eq("externalRoomId", text(external))
            .one()
            .unwrap()
            .and_then(|row| row.get("chatRoomId").map(to_plain_string))
    }

    fn pair_room(&self, theirs: &str) -> Option<String> {
        self.room_of(&format!("{}/{theirs}", self.ours))
    }

    fn count(&self, entity: &str, fields: &[(&str, Value)]) -> i64 {
        let _authz = self.ctx.disable_authz();
        let mut find = self.facade.find(entity).unwrap();
        for (name, value) in fields {
            find = find.eq(name, value.clone());
        }
        find.count().unwrap()
    }

    fn field(&self, entity: &str, fields: &[(&str, Value)], name: &str) -> String {
        let _authz = self.ctx.disable_authz();
        let mut find = self.facade.find(entity).unwrap();
        for (field, value) in fields {
            find = find.eq(field, value.clone());
        }
        let row = find.one().unwrap().unwrap_or_else(|| panic!("no {entity} {fields:?}"));
        row.get(name).map(to_plain_string).unwrap_or_default()
    }

    /// The message bodies of a room, oldest first.
    fn messages(&self, room: &str) -> Vec<String> {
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
            .map(|row| row.get("bodyText").map(to_plain_string).unwrap_or_default())
            .collect()
    }

    /// alice writes in the room, with files; its eventSeq.
    fn send(&self, room: &str, body: &str, files: &[String]) -> i64 {
        login("alice");
        let out = ok(
            "org.moqui.chat.ChatServices.send#Message",
            &[
                ("chatRoomId", text(room)),
                ("body", text(&format!("<p>{body}</p>"))),
                (
                    "chatAttachmentIdList",
                    Value::List(files.iter().map(|id| text(id)).collect()),
                ),
            ],
        );
        out_text(&out, "eventSeq").parse().unwrap()
    }

    fn round(&self) {
        let _authz = self.ctx.disable_authz();
        ok(
            "org.moqui.chat.ChatBridgeServices.run#BridgeDeliveries",
            &[("nowMillis", Value::I64(now()))],
        );
    }

    /// The delivery of event `seq` of `room`: (state, reason, remote id, receipt).
    fn delivery(&self, room: &str, seq: i64) -> (String, String, String, String) {
        let key = [("chatRoomId", text(room)), ("eventSeq", Value::I64(seq))];
        let get = |name: &str| self.field("moqui.chat.ChatBridgeDelivery", &key, name);
        (
            get("statusId"),
            get("reasonCode"),
            get("remoteEventId"),
            get("receiptStatus"),
        )
    }

    /// A file alice uploaded to a room.
    fn upload(&self, room: &str, name: &str) -> String {
        let _authz = self.ctx.disable_authz();
        let mut file = self.facade.make_value("moqui.chat.ChatAttachment").unwrap();
        file.set_sequenced_id_primary(&self.facade).unwrap();
        let id = file.get("chatAttachmentId").map(to_plain_string).unwrap();
        let location = format!("dbresource://chat/{room}/{id}/{name}");
        self.ctx
            .factory()
            .resource()
            .write_bytes(&location, b"png bytes")
            .unwrap();
        for (field, value) in [
            ("chatRoomId", text(room)),
            ("location", text(&location)),
            ("fileName", text(name)),
            ("contentType", text("image/png")),
            ("fileSize", Value::I64(9)),
            ("uploadedByUserId", text("alice")),
        ] {
            file.set(field, value);
        }
        file.create(&self.facade).unwrap();
        id
    }
}

/// The value of attribute `name` of the stanza's root element.
fn attr(stanza: &str, name: &str) -> String {
    let marker = format!(" {name}='");
    stanza
        .find(&marker)
        .map(|at| {
            let rest = &stanza[at + marker.len()..];
            rest[..rest.find('\'').unwrap_or(rest.len())].to_string()
        })
        .unwrap_or_default()
}

// ---- the tests ----

#[test]
fn a_text_comes_in_its_reply_leaves_as_a_stanza_and_the_receipt_marks_it() {
    let bed = bed("+15550001001");
    let _entered = bed.ctx.enter();
    assert_eq!(bed.text_in(THEIRS, "in-1", "Are you open?").0, "accepted");
    let room = bed.pair_room(THEIRS).expect("the pair room");
    assert_eq!(bed.messages(&room), ["Are you open?"]);
    // the same stanza again (a resend after a stream drop) is one message
    bed.text_in(THEIRS, "in-1", "Are you open?");
    assert_eq!(bed.messages(&room).len(), 1);

    let seq = bed.send(&room, "Until six & later", &[]);
    bed.round();
    let sent = bed.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let stanza = &sent[0];
    assert_eq!(attr(stanza, "to"), format!("{THEIRS}@{GATEWAY}"));
    assert_eq!(attr(stanza, "type"), "chat");
    assert!(stanza.contains("<body>Until six &amp; later</body>"), "{stanza}");
    assert!(stanza.contains("<request xmlns='urn:xmpp:receipts'/>"), "{stanza}");
    let (state, _, remote, _) = bed.delivery(&room, seq);
    assert_eq!(state, "CdsAccepted");
    assert_eq!(remote, attr(stanza, "id"));

    // the receipt (XEP-0184) marks the delivery delivered: that of the number the text went to
    bed.stanza_in(
        GATEWAY,
        &format!("+15550009999@{GATEWAY}"),
        &[("id", text("r-0")), ("receivedId", text(&remote))],
    );
    assert_ne!(bed.delivery(&room, seq).3, "delivered");
    let (outcome, _) = bed.stanza_in(
        GATEWAY,
        &format!("{THEIRS}@{GATEWAY}/phone"),
        &[("id", text("r-1")), ("receivedId", text(&remote))],
    );
    assert_eq!(outcome, "accepted");
    assert_eq!(bed.delivery(&room, seq).3, "delivered");
    // a receipt carries no text: still the two messages
    assert_eq!(bed.messages(&room).len(), 2);
}

#[test]
fn a_stanza_not_from_the_numbers_gateway_is_refused() {
    let bed = bed("+15550001002");
    let _entered = bed.ctx.enter();
    // another server, even naming the gateway's JID
    let (outcome, reason) = bed.stanza_in("evil.example", &format!("{THEIRS}@{GATEWAY}"), &[("body", text("Hi"))]);
    assert_eq!((outcome.as_str(), reason.as_str()), ("refused", "badDomain"));
    // from the gateway, but no outside number
    let (outcome, reason) = bed.stanza_in(GATEWAY, &format!("someone@{GATEWAY}"), &[("body", text("Hi"))]);
    assert_eq!((outcome.as_str(), reason.as_str()), ("refused", "notTaken"));
    // an error or groupchat stanza is no text
    let (_, reason) = bed.stanza_in(
        GATEWAY,
        &format!("{THEIRS}@{GATEWAY}"),
        &[("type", text("error")), ("body", text("Hi"))],
    );
    assert_eq!(reason, "notTaken");
    assert!(bed.pair_room(THEIRS).is_none());
    // a number no JMP bridge has is not found
    let context = bed.ctx.factory().new_context();
    let _request = context.enter();
    let out = call(
        "org.moqui.call.SmsServices.receive#JmpStanza",
        &[
            ("domain", text(GATEWAY)),
            ("number", text("+15559990000")),
            ("from", text(&format!("{THEIRS}@{GATEWAY}"))),
            ("body", text("Hi")),
        ],
    );
    errors();
    assert_eq!(out_text(&out, "reasonCode"), "notFound");
}

#[test]
fn files_come_in_and_go_out_as_links_and_a_group_text_stays_in_the_pair_room() {
    let bed = bed("+15550001003");
    let _entered = bed.ctx.enter();
    // a file in: its body is its link (as XMPP apps send one), so the message has no words of its own
    let link = "https://files.example.test/abc/photo.jpg";
    let (outcome, _) = bed.stanza_in(
        GATEWAY,
        &format!("{THEIRS}@{GATEWAY}"),
        &[
            ("id", text("in-f1")),
            ("body", text(link)),
            ("oobList", Value::List(vec![text(link)])),
        ],
    );
    assert_eq!(outcome, "accepted");
    let room = bed.pair_room(THEIRS).expect("the pair room");
    assert!(bed.count("moqui.chat.ChatEvent", &[("chatRoomId", text(&room))]) > 0);
    assert!(
        !bed.messages(&room)
            .iter()
            .any(|body| body.contains("files.example.test")),
        "the link is no text"
    );

    // a file out: the words, then the file as its link (XEP-0066)
    let file = bed.upload(&room, "map.png");
    let seq = bed.send(&room, "Here", &[file]);
    bed.round();
    let sent = bed.sent();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[0].contains("<body>Here</body>"));
    assert!(
        sent[1].contains("<x xmlns='jabber:x:oob'><url>https://upload.moqui.test/xmpp-upload/"),
        "{}",
        sent[1]
    );
    assert_eq!(bed.delivery(&room, seq).2, attr(&sent[0], "id"));

    // a group text (XEP-0033): until J0 settles how JMP sends one, the bridge carries no group sends, so it is the
    // sender's pair room's, as a reply could not reach the group
    let addresses = Value::List(vec![
        text(&format!("{}@{DOMAIN}", bed.ours)),
        text(&format!("{OTHER}@{GATEWAY}")),
    ]);
    let (outcome, _) = bed.stanza_in(
        GATEWAY,
        &format!("{THEIRS}@{GATEWAY}"),
        &[
            ("id", text("in-g1")),
            ("body", text("Dinner?")),
            ("addressList", addresses),
        ],
    );
    assert_eq!(outcome, "accepted");
    assert_eq!(
        bed.count("moqui.chat.ChatRoomBridge", &[("chatBridgeId", text(&bed.bridge))]),
        1
    );
    assert!(bed.messages(&room).iter().any(|body| body.contains("Dinner?")));
}

#[test]
fn the_bots_messages_have_a_room_of_their_own_both_ways() {
    let bed = bed("+15550001004");
    let _entered = bed.ctx.enter();
    let (outcome, _) = bed.stanza_in(
        GATEWAY,
        GATEWAY,
        &[("id", text("bot-1")), ("body", text("Your balance is $5"))],
    );
    assert_eq!(outcome, "accepted");
    let room = bed.room_of(super::BOT_ROOM).expect("the bot room");
    assert_eq!(bed.messages(&room), ["Your balance is $5"]);
    assert_eq!(
        bed.field(
            "moqui.chat.ChatRoomMember",
            &[("chatRoomId", text(&room)), ("userId", text("alice"))],
            "roleEnumId"
        ),
        "CmrOwner"
    );
    // a second message reuses the room
    bed.stanza_in(GATEWAY, GATEWAY, &[("id", text("bot-2")), ("body", text("Help: ..."))]);
    assert_eq!(
        bed.count("moqui.chat.ChatRoomBridge", &[("chatBridgeId", text(&bed.bridge))]),
        1
    );

    // the owner's command goes to the gateway itself, with no SMS checks
    let seq = bed.send(&room, "balance", &[]);
    bed.round();
    let sent = bed.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(attr(&sent[0], "to"), GATEWAY);
    assert!(sent[0].contains("<body>balance</body>"));
    assert_eq!(bed.delivery(&room, seq).0, "CdsAccepted");

    // the bot hears the number's person while the number texts through this bridge
    {
        let _authz = bed.ctx.disable_authz();
        let number = bed
            .facade
            .find("moqui.call.PhoneNumber")
            .unwrap()
            .eq("phoneNumber", text(bed.ours));
        number
            .update_all(vec![("messagingBridgeId".to_string(), Value::Null)])
            .unwrap();
    }
    let seq = bed.send(&room, "balance", &[]);
    bed.round();
    assert_eq!(bed.sent().len(), 0);
    let (state, reason, ..) = bed.delivery(&room, seq);
    assert_eq!((state.as_str(), reason.as_str()), ("CdsFailed", "notBridgeOwner"));
}

#[test]
fn a_text_and_a_call_share_the_pair_room() {
    let bed = bed("+15550001005");
    let _entered = bed.ctx.enter();
    bed.text_in(THEIRS, "in-c1", "Call me");
    let room = bed.pair_room(THEIRS).unwrap();
    for entity in ["moqui.call.SipNode", "moqui.call.CallMediaNode"] {
        row(
            &bed.facade,
            entity,
            &[("instanceId", text("node-1")), ("heartbeatDate", Value::I64(now()))],
        );
    }
    let received = {
        let _authz = bed.ctx.disable_authz();
        ok(
            "org.moqui.call.VoiceServices.receive#PhoneCall",
            &[
                ("toNumber", text(bed.ours)),
                ("fromNumber", text(THEIRS)),
                ("instanceId", text("node-1")),
            ],
        )
    };
    let session = out_text(&received, "callSessionId");
    assert!(!session.is_empty(), "no call: {received:?}");
    assert_eq!(
        bed.field(
            "moqui.call.CallSession",
            &[("callSessionId", text(&session))],
            "chatRoomId"
        ),
        room
    );
}

#[test]
fn a_refused_text_fails_its_delivery_and_the_owners_own_text_is_theirs() {
    let bed = bed("+15550001006");
    let _entered = bed.ctx.enter();
    bed.text_in(THEIRS, "in-6", "Hello");
    let room = bed.pair_room(THEIRS).expect("the pair room");
    let seq = bed.send(&room, "Hi back", &[]);
    bed.round();
    let remote = bed.delivery(&room, seq).2;
    assert!(!remote.is_empty());
    // JMP refuses the text (a number it cannot reach): the error, its id the text's, fails the delivery
    let (outcome, _) = bed.stanza_in(
        GATEWAY,
        &format!("{THEIRS}@{GATEWAY}"),
        &[
            ("type", text("error")),
            ("id", text(&remote)),
            ("errorCondition", text("item-not-found")),
        ],
    );
    assert_eq!(outcome, "accepted");
    let (state, reason, _, _) = bed.delivery(&room, seq);
    assert_eq!((state.as_str(), reason.as_str()), ("CdsFailed", "deliveryFailed"));
    // an error with no id is nobody's delivery
    let (outcome, reason) = bed.stanza_in(GATEWAY, &format!("{THEIRS}@{GATEWAY}"), &[("type", text("error"))]);
    assert_eq!((outcome.as_str(), reason.as_str()), ("refused", "notTaken"));

    // a text alice sent from her phone (a sent carbon on the client's stream): hers in the pair room, not sent again
    let (bridge, _) = moqui_core::service::chat_bridge::bridge_row(&bed.facade, &bed.bridge)
        .unwrap()
        .unwrap();
    let account = super::Account::of(&bridge).unwrap();
    let own = |id: &str, body: &str| super::Stanza {
        domain: GATEWAY.to_string(),
        from: format!("{THEIRS}@{GATEWAY}"),
        kind: "chat".to_string(),
        id: id.to_string(),
        body: body.to_string(),
        links: Vec::new(),
        receipt: String::new(),
        addresses: Vec::new(),
        error: String::new(),
        owner_echo: true,
        origin_millis: None,
    };
    let deliveries = bed.count("moqui.chat.ChatBridgeDelivery", &[("chatRoomId", text(&room))]);
    let context = bed.ctx.factory().new_context();
    {
        let _request = context.enter();
        let _authz = context.disable_authz();
        super::take(&bed.facade, &bridge, &account, &own("phone-1", "On my way")).unwrap();
        // two texts the account's archive gave, one from days ago: each with its own time
        for (id, body, ago) in [
            ("arch-1", "Days ago", 3 * 86_400_000),
            ("arch-2", "Minutes ago", 11 * 60_000),
        ] {
            let archived = super::Stanza {
                owner_echo: false,
                origin_millis: Some(now() - ago),
                ..own(id, body)
            };
            super::take(&bed.facade, &bridge, &account, &archived).unwrap();
        }
    }
    let event = |body: &str, name: &str| -> i64 {
        let of = [("chatRoomId", text(&room)), ("bodyText", text(body))];
        bed.field("moqui.chat.ChatEvent", &of, name).parse().unwrap()
    };
    let read = bed.field(
        "moqui.chat.ChatRoomMember",
        &[("chatRoomId", text(&room)), ("userId", text("alice"))],
        "lastReadEventSeq",
    );
    for (body, minutes, pushes) in [("Days ago", 3 * 24 * 60, 0), ("Minutes ago", 11, 1)] {
        assert_eq!((now() - event(body, "sentDate")) / 60_000, minutes, "{body}");
        let seq = event(body, "eventSeq");
        assert!(read.parse::<i64>().unwrap() < seq, "{body} is unread: {read}");
        let of = [("chatRoomId", text(&room)), ("eventSeq", Value::I64(seq))];
        assert_eq!(bed.count("moqui.chat.ChatPushJob", &of), pushes, "{body}");
    }
    assert_eq!(
        bed.messages(&room),
        ["Hello", "Hi back", "On my way", "Days ago", "Minutes ago"]
    );
    // her own text from the archive, sent between those two: she has seen the one before it and not the one after
    {
        let _request = context.enter();
        let _authz = context.disable_authz();
        let archived = super::Stanza {
            origin_millis: Some(now() - 86_400_000),
            ..own("arch-3", "A day ago")
        };
        super::take(&bed.facade, &bridge, &account, &archived).unwrap();
    }
    let read = bed.field(
        "moqui.chat.ChatRoomMember",
        &[("chatRoomId", text(&room)), ("userId", text("alice"))],
        "lastReadEventSeq",
    );
    assert_eq!(read, event("Days ago", "eventSeq").to_string());
    let alice = bed.field(
        "moqui.chat.ChatActor",
        &[("userId", text("alice")), ("kindEnumId", text("CakLocal"))],
        "chatActorId",
    );
    let sender = bed.field(
        "moqui.chat.ChatEvent",
        &[("chatRoomId", text(&room)), ("bodyText", text("On my way"))],
        "senderActorId",
    );
    assert_eq!(sender, alice, "stored as the bridge owner's");
    bed.round();
    assert_eq!(
        bed.count("moqui.chat.ChatBridgeDelivery", &[("chatRoomId", text(&room))]),
        deliveries,
        "not sent back to JMP"
    );

    // a bridge with no owner speaks for no one: the owner's own text is refused
    {
        let _authz = bed.ctx.disable_authz();
        let mut row = bed
            .facade
            .find("moqui.chat.ChatBridge")
            .unwrap()
            .eq("chatBridgeId", text(&bed.bridge))
            .one()
            .unwrap()
            .unwrap();
        row.set("ownerUserId", Value::Null);
        row.update(&bed.facade).unwrap();
    }
    {
        let _request = context.enter();
        let _authz = context.disable_authz();
        super::take(&bed.facade, &bridge, &account, &own("phone-2", "Not mine")).unwrap();
    }
    errors();
    assert_eq!(bed.messages(&room).len(), 6, "the unowned bridge's echo is not stored");
}

/// While what came since the stream dropped is still to come, the bridge's status keeps that time, over a reconnect and a
/// failure too, so a restart in between catches up from there; an error has the time it came.
#[test]
fn a_status_keeps_the_time_the_stream_dropped_until_it_is_caught_up() {
    use moqui_core::service::chat_bridge::{note_status, note_status_as_of};
    let bed = bed("+15550001009");
    let _entered = bed.ctx.enter();
    let bridge = [("chatBridgeId", text("JMP1009"))];
    let of = |name: &str| bed.field("moqui.chat.ChatBridge", &bridge, name);
    let dropped = now() - 600_000;
    for (connected, error) in [(false, Some("The stream ended")), (true, None)] {
        note_status_as_of(&bed.facade, "JMP1009", connected, error, Some(dropped));
        assert_eq!(of("lastStatusDate"), dropped.to_string());
    }
    assert!(of("lastErrorDate").parse::<i64>().unwrap() > dropped);
    note_status(&bed.facade, "JMP1009", false, Some("The stream ended"));
    assert!(of("lastStatusDate").parse::<i64>().unwrap() > dropped);
}
