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

//! The bridge layer (plans/archive/Comms-Framework.md §7.1 C1) against an in-memory adapter registered only here, with crash and
//! failure injection, on a simulated clock (`run#BridgeDeliveries` at `nowMillis`): a crash before and after the network
//! took a message (sent once to a network that dedupes, uncertain to one that cannot), one failing destination while
//! another delivers, permanent failures and the authorized retry, duplicate batches and echoes, edits that arrive before
//! their message, a whole batch refused for security and a malformed item rejected by name, an unsupported edit refused
//! before the change, and the external actors in the room's reads and counts.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use moqui_lib::object::{to_plain_string, Value};
use serde_json::json;

use super::{
    current_factory, register_adapter, worker, BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryKind,
    DeliveryOutcome, DeliveryRequest, Encryption, FetchedMedia, RetrySchedule, BACKOFF, MAX_ATTEMPTS,
};
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;

const CHAT: &str = "org.moqui.chat.ChatServices";
const BRIDGES: &str = "org.moqui.chat.ChatBridgeServices";
const MINUTE: i64 = 60_000;

/// What the next delivery of a test adapter does.
#[derive(Clone, Copy, Debug)]
enum Inject {
    /// The process dies before the network has it.
    CrashBefore,
    /// The network takes it, then the process dies before it keeps the outcome.
    CrashAfter,
    /// A failure worth trying again.
    Retry,
    /// A permanent failure.
    Fail,
}

/// One message as the network has it.
#[derive(Clone, Debug)]
struct Sent {
    remote_id: String,
    key: String,
    kind: DeliveryKind,
    text: Option<String>,
    target: Option<String>,
    thread: Option<String>,
    rich: Option<serde_json::Value>,
    /// A poll's question and option count (CM16).
    poll: Option<super::PollSummary>,
    /// The sender as the request names them (`Ana (XMPP)`).
    label: Option<String>,
    /// The origin mark it carried.
    mark: Option<String>,
    /// The network's id of the message it replies to.
    reply: Option<String>,
}

#[derive(Default)]
struct Network {
    sent: Vec<Sent>,
    by_key: HashMap<String, String>,
    next: u64,
    script: VecDeque<Inject>,
    /// The rooms (external ids) a typing indicator was asked for.
    typed: Vec<String>,
    /// The read receipts asked for: (external room, the network's message id).
    reads: Vec<(String, String)>,
}

/// An in-memory network: it dedupes by idempotency key when `idempotent`.
struct TestAdapter {
    name: String,
    caps: Capabilities,
    network: Mutex<Network>,
    /// Its start fails: settings it refuses.
    start_fails: std::sync::atomic::AtomicBool,
    /// It signs in with its owner's own account.
    owners: std::sync::atomic::AtomicBool,
    /// Its own retry schedule, else the default.
    schedule: Mutex<Option<RetrySchedule>>,
}

impl TestAdapter {
    fn new(name: &str, idempotent: bool, edit: bool) -> Arc<Self> {
        Arc::new(Self {
            name: name.to_string(),
            caps: Capabilities {
                edit,
                delete: true,
                reaction: true,
                idempotent,
                sends_per_minute: 0,
                encryption: Encryption::BridgeDecrypted,
                group_max: 0,
                media_max_bytes: 0,
                sender_verified: false,
                text_max: 0,
                relay_marks: false,
            },
            network: Mutex::new(Network::default()),
            start_fails: std::sync::atomic::AtomicBool::new(false),
            owners: std::sync::atomic::AtomicBool::new(false),
            schedule: Mutex::new(None),
        })
    }

    /// One that carries relay origin marks (a mesh channel's adapter), for the relay tests.
    fn marking(name: &str) -> Arc<Self> {
        let plain = Self::new(name, true, true);
        let mut caps = plain.caps.clone();
        caps.relay_marks = true;
        Arc::new(Self {
            name: name.to_string(),
            caps,
            network: Mutex::new(Network::default()),
            start_fails: std::sync::atomic::AtomicBool::new(false),
            owners: std::sync::atomic::AtomicBool::new(false),
            schedule: Mutex::new(None),
        })
    }

    fn inject(&self, steps: &[Inject]) {
        self.network.lock().unwrap().script.extend(steps.iter().copied());
    }

    fn sent(&self) -> Vec<Sent> {
        self.network.lock().unwrap().sent.clone()
    }

    fn typed(&self) -> Vec<String> {
        self.network.lock().unwrap().typed.clone()
    }

    fn reads(&self) -> Vec<(String, String)> {
        self.network.lock().unwrap().reads.clone()
    }
}

impl ChatBridgeAdapter for TestAdapter {
    fn start(&self, _bridge: &BridgeInfo) -> Result<(), String> {
        if self.start_fails.load(std::sync::atomic::Ordering::SeqCst) {
            Err("its settings are refused".to_string())
        } else {
            Ok(())
        }
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn capabilities(&self, _bridge: &BridgeInfo) -> Capabilities {
        self.caps.clone()
    }

    fn signs_in_as_owner(&self) -> bool {
        self.owners.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn retry_schedule(&self) -> RetrySchedule {
        self.schedule.lock().unwrap().unwrap_or_default()
    }

    /// The network keeps one file.
    fn fetch_media(&self, _bridge: &BridgeInfo, url: &str, _max_bytes: u64) -> Result<FetchedMedia, String> {
        if url == "https://files.example.test/notes.txt" {
            Ok(FetchedMedia {
                bytes: b"notes".to_vec(),
                content_type: Some("text/plain".to_string()),
            })
        } else if url == "https://files.example.test/tool.bin" {
            Ok(FetchedMedia {
                bytes: crate::resource::malware::stand_in::eicar().into_bytes(),
                content_type: Some("application/octet-stream".to_string()),
            })
        } else {
            Err("no such file".to_string())
        }
    }

    fn deliver(&self, _bridge: &BridgeInfo, request: &DeliveryRequest) -> DeliveryOutcome {
        let mut network = self.network.lock().unwrap();
        let step = network.script.pop_front();
        if matches!(step, Some(Inject::CrashBefore)) {
            drop(network);
            panic!("injected crash before the network took it");
        }
        match step {
            Some(Inject::Retry) => {
                return DeliveryOutcome::Retry {
                    error: "the network is away".to_string(),
                    not_connected: true,
                };
            }
            Some(Inject::Fail) => {
                return DeliveryOutcome::Failed {
                    reason_code: "tooLong".to_string(),
                    error: "the network refused it".to_string(),
                };
            }
            _ => {}
        }
        let remote_id = match network.by_key.get(&request.idempotency_key) {
            Some(known) if self.caps.idempotent => known.clone(),
            _ => {
                network.next += 1;
                let id = format!("{}-{}", self.name, network.next);
                network.by_key.insert(request.idempotency_key.clone(), id.clone());
                network.sent.push(Sent {
                    remote_id: id.clone(),
                    key: request.idempotency_key.clone(),
                    kind: request.kind,
                    text: request.text.clone(),
                    target: request.target_remote_id.clone(),
                    thread: request.external_thread_id.clone(),
                    rich: request.rich.clone(),
                    poll: request.poll.clone(),
                    label: request.sender_label(0),
                    mark: request.relay_mark.clone(),
                    reply: request.reply_to_remote_id.clone(),
                });
                id
            }
        };
        if matches!(step, Some(Inject::CrashAfter)) {
            drop(network);
            panic!("injected crash after the network took it");
        }
        DeliveryOutcome::Accepted {
            remote_event_id: remote_id,
        }
    }

    fn read(&self, _bridge: &BridgeInfo, external_room_id: &str, remote_event_id: &str) -> Result<(), String> {
        self.network
            .lock()
            .unwrap()
            .reads
            .push((external_room_id.to_string(), remote_event_id.to_string()));
        Ok(())
    }

    /// The network that edits (the bed's `a`) has a typing indicator that fails; the other's works.
    fn typing(&self, _bridge: &BridgeInfo, external_room_id: &str) -> Result<(), String> {
        self.network.lock().unwrap().typed.push(external_room_id.to_string());
        if self.caps.idempotent {
            Err("the network's typing indicator is away".to_string())
        } else {
            Ok(())
        }
    }
}

// ---- the bed ----

struct Bed {
    ctx: ExecutionContext,
    facade: EntityFacade,
    a: Arc<TestAdapter>,
    b: Arc<TestAdapter>,
    room: String,
    now: i64,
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

fn login(user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    crate::user::internal_login_user(user_id).unwrap();
}

fn call(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    crate::service::sync(name, &parameters).unwrap_or_else(|err| panic!("{name}: {err}"))
}

/// The errors so far, cleared.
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

fn out_number(out: &BTreeMap<String, Value>, key: &str) -> i64 {
    out.get(key)
        .map(to_plain_string)
        .and_then(|text| text.parse().ok())
        .unwrap_or(-1)
}

fn maps(value: Option<&Value>) -> Vec<moqui_lib::object::ValueMap> {
    match value {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::Map(map) => Some(map.clone()),
                _ => None,
            })
            .collect(),
        other => panic!("not a list: {other:?}"),
    }
}

fn field(map: &moqui_lib::object::ValueMap, key: &str) -> String {
    map.get(key).map(to_plain_string).unwrap_or_default()
}

/// A room of alice's with bob in it, mapped to two networks: A (dedupes, carries edits as `edit` says) and B (cannot
/// dedupe, no edits), both ways.
fn bed(name: &str, a_edits: bool) -> Bed {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    // the files (dbresource://) are kept in tables the in-memory facade has
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let a = TestAdapter::new(&format!("{name}-a"), true, a_edits);
    let b = TestAdapter::new(&format!("{name}-b"), false, false);
    register_adapter(ctx.factory(), a.clone());
    register_adapter(ctx.factory(), b.clone());
    let entered_ctx = ctx;
    let bed = {
        let _entered = entered_ctx.enter();
        for id in ["alice", "bob", "carol", "dave"] {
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
        row(
            &facade,
            "moqui.basic.Enumeration",
            &[
                ("enumId", text("CbtSms")),
                ("enumTypeId", text("ChatBridgeType")),
                ("enumCode", text("sms")),
                ("description", text("SMS")),
            ],
        );
        for (id, adapter, token) in [("BA", &a, "token-a"), ("BB", &b, "token-b")] {
            row(
                &facade,
                "moqui.chat.ChatBridge",
                &[
                    ("chatBridgeId", text(id)),
                    ("typeEnumId", text("CbtSms")),
                    ("adapterName", text(adapter.name())),
                    ("name", text(&format!("Network {id}"))),
                    ("statusId", text("CbsNotConnected")),
                    ("inboundTokenHash", text(&super::sha256_hex(token))),
                ],
            );
        }
        login("alice");
        let room = out_text(
            &ok(
                &format!("{CHAT}.create#Room"),
                &[
                    ("roomTypeEnumId", text("private")),
                    ("roomName", text("Bridged")),
                    ("memberUserIdList", Value::List(vec![text("bob"), text("carol")])),
                ],
            ),
            "chatRoomId",
        );
        for (id, bridge, external) in [("MA", "BA", "+1555000A"), ("MB", "BB", "+1555000B")] {
            row(
                &facade,
                "moqui.chat.ChatRoomBridge",
                &[
                    ("chatRoomBridgeId", text(id)),
                    ("chatRoomId", text(&room)),
                    ("chatBridgeId", text(bridge)),
                    ("externalRoomId", text(external)),
                    ("directionEnumId", text("CrbBoth")),
                    ("fromDate", Value::I64(now())),
                ],
            );
        }
        room
    };
    Bed {
        ctx: entered_ctx,
        facade,
        a,
        b,
        room: bed,
        now: now(),
    }
}

impl Bed {
    fn send(&self, body: &str) -> i64 {
        out_number(
            &ok(
                &format!("{CHAT}.send#Message"),
                &[("chatRoomId", text(&self.room)), ("body", text(body))],
            ),
            "eventSeq",
        )
    }

    /// One delivery round `offset` milliseconds after the bed was made.
    fn round(&self, offset: i64) -> BTreeMap<String, Value> {
        let _authz = self.ctx.disable_authz();
        ok(
            &format!("{BRIDGES}.run#BridgeDeliveries"),
            &[("nowMillis", Value::I64(self.now + offset))],
        )
    }

    /// The delivery of event `seq` on mapping `mapping`: (state, reason, attempts, remote id).
    fn delivery(&self, seq: i64, mapping: &str) -> (String, String, i64, String) {
        let _authz = self.ctx.disable_authz();
        let row = self
            .facade
            .find("moqui.chat.ChatBridgeDelivery")
            .unwrap()
            .eq("chatRoomId", text(&self.room))
            .eq("eventSeq", Value::I64(seq))
            .eq("chatRoomBridgeId", text(mapping))
            .one()
            .unwrap()
            .unwrap_or_else(|| panic!("no delivery of {seq} on {mapping}"));
        let get = |name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
        (
            get("statusId"),
            get("reasonCode"),
            get("attemptCount").parse().unwrap_or(0),
            get("remoteEventId"),
        )
    }

    fn deliveries_of(&self, seq: i64) -> usize {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatBridgeDelivery")
            .unwrap()
            .eq("chatRoomId", text(&self.room))
            .eq("eventSeq", Value::I64(seq))
            .list()
            .unwrap()
            .values()
            .len()
    }

    fn ingest(
        &self,
        bridge: &str,
        token: &str,
        transaction: &str,
        items: serde_json::Value,
    ) -> BTreeMap<String, Value> {
        call(
            &format!("{BRIDGES}.ingest#Event"),
            &[
                ("chatBridgeId", text(bridge)),
                ("token", text(token)),
                ("transactionId", text(transaction)),
                ("itemList", moqui_lib::json::from_json(&items)),
            ],
        )
    }

    fn count(&self, entity: &str, fields: &[(&str, Value)]) -> i64 {
        let _authz = self.ctx.disable_authz();
        let mut find = self.facade.find(entity).unwrap();
        for (name, value) in fields {
            find = find.eq(name, value.clone());
        }
        find.count().unwrap()
    }

    fn timeline(&self) -> Vec<moqui_lib::object::ValueMap> {
        maps(ok(&format!("{CHAT}.get#Timeline"), &[("chatRoomId", text(&self.room))]).get("eventList"))
    }
}

fn outcomes(out: &BTreeMap<String, Value>) -> Vec<(String, String, String)> {
    maps(out.get("outcomeList"))
        .iter()
        .map(|item| (field(item, "itemId"), field(item, "outcome"), field(item, "reasonCode")))
        .collect()
}

fn quiet_panics() {
    // the injected crashes are panics the worker catches; keep their reports out of the test output
    std::panic::set_hook(Box::new(|info| {
        let text = info.to_string();
        if !text.contains("injected crash") {
            eprintln!("{text}");
        }
    }));
}

// ---- the tests ----

#[path = "chat_bridge_relay_tests.rs"]
mod relay;

#[test]
fn local_actors_are_their_users() {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let users = vec!["ua".to_string(), "ub".to_string()];
    let first = super::local_actors(&facade, &users).unwrap();
    let second = super::local_actors(&facade, &users).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.get("ua").map(String::as_str), Some("ua"));
}

/// An adapter that panics before the network took a message and one after: a network that dedupes has each message once,
/// by another attempt; one that cannot tell ends uncertain, with the authorized retry; the other destination is not held up.
#[test]
fn a_crash_before_and_after_remote_acceptance() {
    quiet_panics();
    let bed = bed("crash", true);
    let _entered = bed.ctx.enter();
    login("alice");
    bed.a.inject(&[Inject::CrashBefore]);
    let first = bed.send("<p>first</p>");
    assert_eq!(
        bed.deliveries_of(first),
        2,
        "one delivery row per mapping, in the event's transaction"
    );
    bed.round(0);
    assert_eq!(
        bed.delivery(first, "MA").0,
        "CdsPending",
        "the crash was an attempt, and there is another"
    );
    assert_eq!(
        bed.delivery(first, "MB").0,
        "CdsAccepted",
        "the other network is not held up"
    );
    bed.round(1_000);
    assert_eq!(bed.a.sent().len(), 0, "the schedule's wait holds it");
    bed.round(MINUTE + 1_000);
    assert_eq!(bed.delivery(first, "MA").0, "CdsAccepted");
    assert_eq!(bed.a.sent().len(), 1);

    // the network took it, then the crash: sent again with the same key, the network has it once
    bed.a.inject(&[Inject::CrashAfter]);
    bed.b.inject(&[Inject::CrashAfter]);
    let second = bed.send("<p>second</p>");
    bed.round(2 * MINUTE);
    assert_eq!(bed.a.sent().len(), 2);
    assert_eq!(bed.delivery(second, "MA").0, "CdsPending");
    bed.round(4 * MINUTE);
    let (state, _, attempts, remote) = bed.delivery(second, "MA");
    assert_eq!((state.as_str(), attempts), ("CdsAccepted", 2));
    assert_eq!(
        remote,
        bed.a.sent()[1].remote_id,
        "the same message the network took first"
    );
    assert_eq!(bed.a.sent().len(), 2, "no second copy on a network that dedupes");
    assert_eq!(
        bed.a
            .sent()
            .iter()
            .filter(|sent| sent.key == bed.a.sent()[1].key)
            .count(),
        1
    );
    // B cannot dedupe: it is uncertain, not sent again
    let (state, reason, _, _) = bed.delivery(second, "MB");
    assert_eq!((state.as_str(), reason.as_str()), ("CdsUncertain", "uncertain"));
    assert_eq!(bed.b.sent().len(), 2, "B has it once, from before the crash");

    // the timeline says so, and the sender may send it again; another member who is not a moderator may not
    let event = bed
        .timeline()
        .into_iter()
        .find(|event| field(event, "eventSeq") == second.to_string())
        .unwrap();
    let delivery = match event.get("delivery") {
        Some(Value::Map(map)) => map.clone(),
        other => panic!("no delivery: {other:?}"),
    };
    assert_eq!(field(&delivery, "state"), "uncertain");
    let destination = maps(delivery.get("destinations"))
        .into_iter()
        .find(|destination| field(destination, "state") == "uncertain")
        .unwrap();
    let id = field(&destination, "chatBridgeDeliveryId");
    login("bob");
    let refused = call(
        &format!("{BRIDGES}.retry#Delivery"),
        &[("chatBridgeDeliveryId", text(&id))],
    );
    assert!(errors().contains("Only the sender or a moderator"));
    assert_eq!(out_text(&refused, "reasonCode"), "notAllowed");
    login("dave");
    let stranger = call(
        &format!("{BRIDGES}.retry#Delivery"),
        &[("chatBridgeDeliveryId", text(&id))],
    );
    assert!(errors().contains("Delivery not found"));
    assert_eq!(out_text(&stranger, "reasonCode"), "notFound");
    login("alice");
    ok(
        &format!("{BRIDGES}.retry#Delivery"),
        &[("chatBridgeDeliveryId", text(&id))],
    );
    bed.round(5 * MINUTE);
    assert_eq!(bed.delivery(second, "MB").0, "CdsAccepted");
    assert_eq!(
        bed.b.sent().len(),
        3,
        "a retry of an uncertain one may send it twice: the user chose"
    );
}

/// One destination failing while the other delivers: its rows wait in order behind the one that failed, back off, and
/// go once it is back; a permanent failure is visible and the next one goes.
/// SEC-COM-88: a bridge whose start failed sends nothing: its rows wait (no attempt) until a start succeeds, while
/// another bridge delivers.
#[test]
fn a_bridge_whose_start_failed_sends_nothing() {
    let bed = bed("unstarted", true);
    let _entered = bed.ctx.enter();
    login("alice");
    bed.b.start_fails.store(true, std::sync::atomic::Ordering::SeqCst);
    let one = bed.send("<p>one</p>");
    bed.round(0);
    assert_eq!(bed.delivery(one, "MA").0, "CdsAccepted");
    let held = bed.delivery(one, "MB");
    assert_eq!((held.0.as_str(), held.2), ("CdsPending", 0), "held, not tried");
    assert!(bed.b.sent().is_empty());
    bed.b.start_fails.store(false, std::sync::atomic::Ordering::SeqCst);
    bed.round(1_000);
    assert_eq!(bed.delivery(one, "MB").0, "CdsAccepted", "sent once it starts");
}

/// A person's own bridge is held while their account is closed: its messages wait, its status says why, and it goes on by
/// itself once the account is open again. Another bridge delivers meanwhile.
#[test]
fn a_persons_own_bridge_waits_while_their_account_is_closed() {
    let bed = bed("owners", true);
    let _entered = bed.ctx.enter();
    login("alice");
    bed.b.owners.store(true, std::sync::atomic::Ordering::SeqCst);
    let set = |entity: &str, key: &str, id: &str, field: &str, value: Value| {
        let _authz = bed.ctx.disable_authz();
        let find = bed.facade.find(entity).unwrap().eq(key, text(id));
        find.update_all(vec![(field.to_string(), value)]).unwrap();
    };
    set(
        "moqui.chat.ChatBridge",
        "chatBridgeId",
        "BB",
        "ownerUserId",
        text("dave"),
    );
    let one = bed.send("<p>one</p>");
    bed.round(0);
    assert_eq!(bed.delivery(one, "MB").0, "CdsAccepted");
    set("moqui.security.UserAccount", "userId", "dave", "disabled", text("Y"));
    let two = bed.send("<p>two</p>");
    bed.round(1_000);
    assert_eq!(bed.delivery(two, "MA").0, "CdsAccepted");
    let waiting = bed.delivery(two, "MB");
    assert_eq!((waiting.0.as_str(), waiting.2), ("CdsPending", 0));
    let status = || {
        let _authz = bed.ctx.disable_authz();
        let row = bed
            .facade
            .find("moqui.chat.ChatBridge")
            .unwrap()
            .eq("chatBridgeId", text("BB"))
            .one()
            .unwrap()
            .unwrap();
        ["statusId", "lastError", "held"].map(|name| row.get(name).map(to_plain_string).unwrap_or_default())
    };
    assert_eq!(status(), ["CbsNotConnected", super::HELD, "Y"]);
    set("moqui.security.UserAccount", "userId", "dave", "disabled", text("N"));
    bed.round(2_000);
    assert_eq!(bed.delivery(two, "MB").0, "CdsAccepted");
    assert_eq!([&status()[0], &status()[2]], ["CbsConnected", "N"]);
}

/// A job that ran out of time is gone on with after the room it stopped at, so every room has its turn.
#[test]
fn the_rooms_of_a_bridge_are_served_in_turn() {
    let rooms = || ["a", "b", "c"].map(str::to_string).into_iter().collect();
    assert_eq!(super::in_turn(rooms(), None), ["a", "b", "c"]);
    assert_eq!(super::in_turn(rooms(), Some("a")), ["b", "c", "a"]);
    assert_eq!(super::in_turn(rooms(), Some("bb")), ["c", "a", "b"]);
    assert_eq!(super::in_turn(rooms(), Some("c")), ["a", "b", "c"]);
}

/// SEC-COM-90: the hourly cleanup removes inbound batches done more than 30 days ago, and keeps a keyword's once-only
/// mark (signal:) as long as the opt-out.
#[test]
fn old_batches_go_and_keyword_marks_stay() {
    let bed = bed("cleanup", true);
    let _entered = bed.ctx.enter();
    let old = bed.now - 31 * 86_400_000;
    for id in ["signal:text:old", "old-batch"] {
        row(
            &bed.facade,
            "moqui.chat.ChatBridgeInbound",
            &[
                ("chatBridgeId", text("BA")),
                ("transactionId", text(id)),
                ("receivedDate", Value::I64(old)),
                ("statusId", text("CbiDone")),
            ],
        );
    }
    bed.round(0);
    let kept = |id: &str| bed.count("moqui.chat.ChatBridgeInbound", &[("transactionId", text(id))]);
    assert_eq!(kept("old-batch"), 0);
    assert_eq!(kept("signal:text:old"), 1);
}

#[test]
fn one_failing_destination_does_not_block_another() {
    let bed = bed("failing", true);
    let _entered = bed.ctx.enter();
    login("alice");
    bed.a.inject(&[Inject::Retry, Inject::Retry]);
    let one = bed.send("<p>one</p>");
    let two = bed.send("<p>two</p>");
    bed.round(0);
    assert_eq!(bed.delivery(one, "MB").0, "CdsAccepted");
    assert_eq!(bed.delivery(two, "MB").0, "CdsAccepted", "B delivers both");
    assert_eq!(bed.delivery(one, "MA").0, "CdsPending");
    assert_eq!(
        bed.delivery(two, "MA").2,
        0,
        "A's next waits behind its first, in order"
    );
    assert_eq!(
        bed.count(
            "moqui.chat.ChatBridge",
            &[("chatBridgeId", text("BA")), ("statusId", text("CbsNotConnected"))]
        ),
        1
    );
    bed.round(1_000);
    assert_eq!(
        bed.delivery(one, "MA").2,
        1,
        "backed off: not tried before its next attempt"
    );
    bed.round(6_000);
    assert_eq!(bed.delivery(one, "MA").2, 2);
    bed.round(40_000);
    assert_eq!(bed.delivery(one, "MA").0, "CdsAccepted");
    assert_eq!(bed.delivery(two, "MA").0, "CdsAccepted");
    let texts: Vec<String> = bed.a.sent().iter().filter_map(|sent| sent.text.clone()).collect();
    assert_eq!(texts, vec!["one".to_string(), "two".to_string()], "in order");
    assert_eq!(
        bed.count(
            "moqui.chat.ChatBridge",
            &[("chatBridgeId", text("BA")), ("statusId", text("CbsConnected"))]
        ),
        1
    );

    // a permanent failure is visible, and the next message goes
    bed.a.inject(&[Inject::Fail]);
    let three = bed.send("<p>three</p>");
    let four = bed.send("<p>four</p>");
    bed.round(2 * MINUTE);
    let (state, reason, _, _) = bed.delivery(three, "MA");
    assert_eq!((state.as_str(), reason.as_str()), ("CdsFailed", "tooLong"));
    assert_eq!(bed.delivery(four, "MA").0, "CdsAccepted");
    // the admin list shows it, to an administrator only
    for (entity, fields) in [
        ("moqui.security.UserGroup", vec![("userGroupId", text("BRIDGE_ADMINS"))]),
        (
            "moqui.security.UserPermission",
            vec![("userPermissionId", text("ChatBridgeAdmin"))],
        ),
        (
            "moqui.security.UserGroupPermission",
            vec![
                ("userGroupId", text("BRIDGE_ADMINS")),
                ("userPermissionId", text("ChatBridgeAdmin")),
                ("fromDate", Value::I64(0)),
            ],
        ),
        (
            "moqui.security.UserGroupMember",
            vec![
                ("userGroupId", text("BRIDGE_ADMINS")),
                ("userId", text("carol")),
                ("fromDate", Value::I64(0)),
            ],
        ),
    ] {
        row(&bed.facade, entity, &fields);
    }
    login("bob");
    let _ = call(&format!("{BRIDGES}.find#Bridges"), &[]);
    assert!(errors().contains("Chat bridges are for administrators"));
    login("carol");
    let admin = ok(&format!("{BRIDGES}.find#Bridges"), &[]);
    let bridge = maps(admin.get("bridgeList"))
        .into_iter()
        .find(|bridge| field(bridge, "chatBridgeId") == "BA")
        .unwrap();
    assert_eq!(field(&bridge, "failedCount"), "1");
    assert_eq!(field(&bridge, "statusId"), "CbsConnected");
    let problem = &maps(admin.get("problemList"))[0];
    assert_eq!(field(problem, "reasonCode"), "tooLong");
    assert_eq!(field(problem, "eventSeq"), three.to_string());
    // an administrator may send it again too
    ok(
        &format!("{BRIDGES}.retry#Delivery"),
        &[("chatBridgeDeliveryId", text(&field(problem, "chatBridgeDeliveryId")))],
    );
    bed.round(3 * MINUTE);
    assert_eq!(bed.delivery(three, "MA").0, "CdsAccepted");
}

/// An adapter's own retry schedule decides when a delivery is tried again and when it fails; an adapter with none keeps
/// the default (5 s, 30 s, 2 min, 10 min, 30 min, then hourly, 8 attempts).
#[test]
fn an_adapters_retry_schedule_decides_its_waits_and_attempts() {
    quiet_panics();
    assert_eq!(
        RetrySchedule::DEFAULT,
        RetrySchedule {
            backoff: &BACKOFF,
            max_attempts: MAX_ATTEMPTS
        }
    );
    let waits: Vec<i64> = (1..=8)
        .map(|attempt| RetrySchedule::DEFAULT.wait_after(attempt))
        .collect();
    assert_eq!(
        waits,
        vec![5_000, 30_000, 120_000, 600_000, 1_800_000, 3_600_000, 3_600_000, 3_600_000]
    );
    let bed = bed("schedule", true);
    assert_eq!(
        bed.b.retry_schedule(),
        RetrySchedule::DEFAULT,
        "an adapter with none keeps the default"
    );
    *bed.a.schedule.lock().unwrap() = Some(RetrySchedule {
        backoff: &[MINUTE, 2 * MINUTE],
        max_attempts: 3,
    });
    let _entered = bed.ctx.enter();
    login("alice");
    // an attempt whose adapter panics counts as the others do
    bed.a.inject(&[Inject::Retry, Inject::CrashBefore, Inject::Retry]);
    let one = bed.send("<p>one</p>");
    bed.round(0);
    assert_eq!(bed.delivery(one, "MA").2, 1);
    bed.round(30_000);
    assert_eq!(
        bed.delivery(one, "MA").2,
        1,
        "its own first wait, a minute, not the default's 5 s"
    );
    bed.round(61_000);
    assert_eq!(bed.delivery(one, "MA").2, 2);
    bed.round(61_000 + MINUTE);
    assert_eq!(bed.delivery(one, "MA").2, 2, "then its second, 2 minutes");
    bed.round(61_000 + 2 * MINUTE + 1_000);
    let (state, reason, attempts, _) = bed.delivery(one, "MA");
    assert_eq!(
        (state.as_str(), reason.as_str(), attempts),
        ("CdsFailed", "attempts", 3),
        "failed after its own 3 attempts, not the default's 8"
    );
    assert_eq!(
        bed.delivery(one, "MB").0,
        "CdsAccepted",
        "the other network on the default delivers"
    );
}

/// A batch sent again does nothing; an event seen before is a duplicate; the network's echo of what this server sent
/// changes nothing; what came from one bridge goes to the other and not back.
#[test]
fn duplicate_batches_and_echo_loops_change_nothing() {
    let bed = bed("dupes", true);
    let _entered = bed.ctx.enter();
    login("alice");
    let batch = json!([{"itemId": "i1", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "a-m1",
        "externalUserId": "+15559990", "displayName": "Pat Outside", "text": "hello from outside"}]);
    let first = bed.ingest("BA", "token-a", "T1", batch.clone());
    assert_eq!(errors(), "");
    assert_eq!(outcomes(&first), vec![("i1".into(), "accepted".into(), String::new())]);
    let messages = || {
        bed.count(
            "moqui.chat.ChatEvent",
            &[("chatRoomId", text(&bed.room)), ("eventTypeEnumId", text("CetMessage"))],
        )
    };
    assert_eq!(messages(), 1);
    let again = bed.ingest("BA", "token-a", "T1", batch.clone());
    assert_eq!(out_text(&again, "duplicate"), "true");
    assert_eq!(outcomes(&again), outcomes(&first), "the outcomes it had");
    let other = bed.ingest("BA", "token-a", "T2", batch);
    assert_eq!(
        outcomes(&other)[0].1,
        "duplicate",
        "the same event in another transaction"
    );
    assert_eq!(messages(), 1);

    // the external actor is a member with its network, the sender has its name, alice's count went up
    let event = bed
        .timeline()
        .into_iter()
        .find(|event| field(event, "type") == "message")
        .unwrap();
    assert_eq!(field(&event, "senderName"), "Pat Outside");
    assert_eq!(field(&event, "senderUserId"), "");
    let room = ok(&format!("{CHAT}.get#Room"), &[("chatRoomId", text(&bed.room))]);
    let external = maps(room.get("memberList"))
        .into_iter()
        .find(|member| field(member, "external") == "true")
        .unwrap();
    assert_eq!(field(&external, "name"), "Pat Outside");
    assert_eq!(field(&external, "networkName"), "SMS");
    let counts = ok(&format!("{CHAT}.get#UnreadCounts"), &[]);
    assert_eq!(out_number(&counts, "unread"), 1);

    // it came from A: it goes to B, not back to A
    let seq: i64 = field(&event, "eventSeq").parse().unwrap();
    assert_eq!(bed.deliveries_of(seq), 1);
    bed.round(0);
    assert_eq!(bed.delivery(seq, "MB").0, "CdsAccepted");
    assert_eq!(bed.b.sent()[0].text.as_deref(), Some("hello from outside"));
    // B echoes it back: nothing changes, and nothing goes out again
    let echo = bed.ingest(
        "BB",
        "token-b",
        "B1",
        json!([{"itemId": "e1", "type": "message", "externalRoomId": "+1555000B", "externalEventId": bed.b.sent()[0].remote_id,
            "externalUserId": "bridge-bot", "text": "hello from outside"}]),
    );
    assert_eq!(outcomes(&echo)[0].1, "echo");
    assert_eq!(messages(), 1);
    // a local message goes to both; A's echo of it changes nothing
    let local = bed.send("<p>from alice</p>");
    bed.round(1_000);
    let (_, _, _, remote) = bed.delivery(local, "MA");
    let echo = bed.ingest(
        "BA",
        "token-a",
        "T3",
        json!([{"itemId": "e2", "type": "message", "externalRoomId": "+1555000A", "externalEventId": remote,
            "externalUserId": "+15559990", "text": "from alice"}]),
    );
    assert_eq!(outcomes(&echo)[0].1, "echo");
    assert_eq!(messages(), 2);
}

/// An edit, a reaction and a delete that arrive before their message wait, and are applied, in order, once it comes; an
/// edit older than the one applied is stale; the edit goes on to the other network only if it carries edits.
#[test]
fn reordered_edits_wait_for_their_message() {
    let bed = bed("reorder", true);
    let _entered = bed.ctx.enter();
    login("alice");
    let base = bed.now;
    let early = bed.ingest(
        "BA",
        "token-a",
        "R1",
        json!([
            {"itemId": "edit", "type": "edit", "externalRoomId": "+1555000A", "externalEventId": "a-e1", "externalUserId": "+15551",
                "relatesToExternalEventId": "a-m1", "text": "hello, edited", "originDate": base + 2_000},
            {"itemId": "react", "type": "reaction", "externalRoomId": "+1555000A", "externalEventId": "a-r1", "externalUserId": "+15551",
                "relatesToExternalEventId": "a-m1", "key": "👍"}
        ]),
    );
    assert_eq!(
        outcomes(&early)
            .iter()
            .map(|outcome| outcome.1.clone())
            .collect::<Vec<_>>(),
        vec!["waiting", "waiting"]
    );
    let late = bed.ingest(
        "BA",
        "token-a",
        "R2",
        json!([{"itemId": "m1", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "a-m1",
            "externalUserId": "+15551", "displayName": "Sam", "text": "hello", "originDate": base + 1_000}]),
    );
    assert_eq!(outcomes(&late)[0].1, "accepted");
    let message = bed
        .timeline()
        .into_iter()
        .find(|event| field(event, "type") == "message")
        .unwrap();
    assert_eq!(
        field(&message, "bodyText"),
        "hello, edited",
        "the waiting edit applied after its message"
    );
    assert_eq!(field(&message, "edited"), "true");
    assert_eq!(maps(message.get("reactions")).len(), 1);
    let again = call(
        &format!("{BRIDGES}.get#InboundOutcomes"),
        &[("chatBridgeId", text("BA")), ("transactionId", text("R1"))],
    );
    assert_eq!(
        outcomes(&again)
            .iter()
            .map(|outcome| outcome.1.clone())
            .collect::<Vec<_>>(),
        vec!["accepted", "accepted"]
    );
    // an older edit that comes late changes nothing
    let stale = bed.ingest(
        "BA",
        "token-a",
        "R3",
        json!([{"itemId": "old", "type": "edit", "externalRoomId": "+1555000A", "externalEventId": "a-e0", "externalUserId": "+15551",
            "relatesToExternalEventId": "a-m1", "text": "hello, first edit", "originDate": base + 1_500}]),
    );
    assert_eq!(outcomes(&stale)[0].1, "stale");
    let message = bed
        .timeline()
        .into_iter()
        .find(|event| field(event, "type") == "message")
        .unwrap();
    assert_eq!(field(&message, "bodyText"), "hello, edited");
    // another sender may not edit Sam's message
    let other = bed.ingest(
        "BA",
        "token-a",
        "R4",
        json!([{"itemId": "x", "type": "edit", "externalRoomId": "+1555000A", "externalEventId": "a-e9", "externalUserId": "+15552",
            "relatesToExternalEventId": "a-m1", "text": "not mine"}]),
    );
    assert_eq!(outcomes(&other)[0].2, "notOwn");
    // B got the message; B carries no edits, so the edit fails there as unsupported, never shown as synchronized
    bed.round(0);
    let seq: i64 = field(&message, "eventSeq").parse().unwrap();
    assert_eq!(bed.delivery(seq, "MB").0, "CdsAccepted");
    let edits = bed.count(
        "moqui.chat.ChatBridgeDelivery",
        &[
            ("chatRoomBridgeId", text("MB")),
            ("reasonCode", text("bridgeUnsupported")),
        ],
    );
    assert!(edits >= 1, "the edit is refused for B");
    let reactions: Vec<Sent> = bed
        .b
        .sent()
        .into_iter()
        .filter(|sent| sent.kind == DeliveryKind::Reaction)
        .collect();
    assert_eq!(reactions.len(), 1, "the reaction went to B, about B's copy");
    assert_eq!(reactions[0].target.as_deref(), Some(bed.b.sent()[0].remote_id.as_str()));
}

/// A security failure rejects the whole batch before anything is stored; a malformed item is rejected by its name and
/// the others go on.
#[test]
fn a_security_failure_rejects_the_batch_and_a_malformed_item_only_itself() {
    let bed = bed("security", true);
    let _entered = bed.ctx.enter();
    let good = json!([{"itemId": "ok", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "s1",
        "externalUserId": "+15553", "text": "fine"}]);
    let wrong = bed.ingest("BA", "token-b", "S1", good.clone());
    assert!(errors().contains("token does not match"));
    assert_eq!(out_text(&wrong, "reasonCode"), "badToken");
    let local = bed.ingest(
        "BA",
        "token-a",
        "S2",
        json!([{"itemId": "ok", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "s2",
            "externalUserId": "+15553", "text": "fine"},
            {"itemId": "spoof", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "s3",
            "externalUserId": "+15553", "senderUserId": "alice", "text": "as alice"}]),
    );
    assert!(errors().contains("may not name a local user"));
    assert_eq!(out_text(&local, "reasonCode"), "localIdentity");
    assert_eq!(bed.count("moqui.chat.ChatBridgeInbound", &[]), 0, "nothing stored");
    assert_eq!(
        bed.count(
            "moqui.chat.ChatEvent",
            &[("chatRoomId", text(&bed.room)), ("eventTypeEnumId", text("CetMessage"))]
        ),
        0
    );

    let mixed = bed.ingest(
        "BA",
        "token-a",
        "S3",
        json!([
            {"itemId": "bad", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "s4", "text": "no sender"},
            {"itemId": "files", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "s5", "externalUserId": "+15553",
                "text": "a file", "attachments": [{"url": "https://example.com/x.png"}]},
            {"itemId": "unmapped", "type": "message", "externalRoomId": "+19990000", "externalEventId": "s6", "externalUserId": "+15553",
                "text": "elsewhere"},
            {"itemId": "ok", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "s7", "externalUserId": "+15553",
                "text": "fine"}
        ]),
    );
    assert_eq!(errors(), "");
    assert_eq!(
        outcomes(&mixed),
        vec![
            ("bad".into(), "rejected".into(), "malformed".into()),
            ("files".into(), "rejected".into(), "attachmentsUnsupported".into()),
            ("unmapped".into(), "rejected".into(), "noMapping".into()),
            ("ok".into(), "accepted".into(), String::new()),
        ]
    );
    assert_eq!(
        bed.count(
            "moqui.chat.ChatEvent",
            &[("chatRoomId", text(&bed.room)), ("eventTypeEnumId", text("CetMessage"))]
        ),
        1
    );
}

/// An edit, delete or reaction a destination cannot carry is refused before the change, with its reason code; the room
/// says what it carries.
#[test]
fn an_unsupported_edit_is_refused_before_the_change() {
    let bed = bed("unsupported", false);
    let _entered = bed.ctx.enter();
    login("alice");
    let seq = bed.send("<p>keep me</p>");
    bed.round(0);
    let out = call(
        &format!("{CHAT}.edit#Message"),
        &[
            ("chatRoomId", text(&bed.room)),
            ("eventSeq", Value::I64(seq)),
            ("body", text("<p>changed</p>")),
        ],
    );
    assert!(errors().contains("Edits do not reach Network"));
    assert_eq!(out_text(&out, "reasonCode"), "bridgeUnsupported");
    assert_eq!(
        bed.count(
            "moqui.chat.ChatEvent",
            &[("chatRoomId", text(&bed.room)), ("eventTypeEnumId", text("CetEdit"))]
        ),
        0
    );
    let room = ok(&format!("{CHAT}.get#Room"), &[("chatRoomId", text(&bed.room))]);
    let room = match room.get("room") {
        Some(Value::Map(map)) => map.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(field(&room, "bridged"), "true");
    let caps = match room.get("bridgeCapabilities") {
        Some(Value::Map(map)) => map.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(field(&caps, "edit"), "false");
    assert_eq!(field(&caps, "reaction"), "true");
    // each bridge carries its network's encryption, from its adapter, for the room's label (Comms-Messaging §6.2)
    let encryptions: Vec<String> = match room.get("bridges") {
        Some(Value::List(list)) => list
            .iter()
            .map(|bridge| match bridge {
                Value::Map(map) => field(map, "encryption"),
                other => panic!("{other:?}"),
            })
            .collect(),
        other => panic!("{other:?}"),
    };
    assert!(!encryptions.is_empty());
    assert!(
        encryptions.iter().all(|value| value == "BridgeDecrypted"),
        "{encryptions:?}"
    );
    // a reaction both carry goes
    ok(
        &format!("{CHAT}.react#Message"),
        &[
            ("chatRoomId", text(&bed.room)),
            ("eventSeq", Value::I64(seq)),
            ("key", text("👍")),
        ],
    );
}

/// A delivery's outcome is kept only by the worker that holds the row's attempt: one whose lease ran out while it sent
/// (another took the row over) changes nothing, but an acceptance is kept over any outcome, and nothing overwrites it.
#[test]
fn a_stale_worker_does_not_overwrite_the_next_ones_outcome() {
    let bed = bed("stale", true);
    let _entered = bed.ctx.enter();
    login("alice");
    let seq = bed.send("<p>hello</p>");
    let _authz = bed.ctx.disable_authz();
    let row = bed
        .facade
        .find("moqui.chat.ChatBridgeDelivery")
        .unwrap()
        .eq("chatRoomId", text(&bed.room))
        .eq("eventSeq", Value::I64(seq))
        .eq("chatRoomBridgeId", text("MB"))
        .one()
        .unwrap()
        .unwrap();
    let id = row.get("chatBridgeDeliveryId").map(to_plain_string).unwrap();
    // another worker took the row over: its attempt 2
    bed.facade
        .find("moqui.chat.ChatBridgeDelivery")
        .unwrap()
        .eq("chatBridgeDeliveryId", text(&id))
        .update_all([
            ("attemptCount".to_string(), Value::I64(2)),
            ("leaseOwner".to_string(), text("other-node")),
        ])
        .unwrap();
    let finish = |attempt: i64, status: &str, remote: Option<&str>| {
        super::finish(
            &bed.facade,
            &id,
            attempt,
            status,
            Some("late"),
            Some("late"),
            remote,
            bed.now,
        )
        .unwrap();
        bed.delivery(seq, "MB")
    };
    let (state, _, attempts, _) = finish(1, super::FAILED, None);
    assert_eq!(
        (state.as_str(), attempts),
        ("CdsPending", 2),
        "the first worker's late failure"
    );
    let (state, _, _, _) = finish(2, super::UNCERTAIN, None);
    assert_eq!(state, "CdsUncertain", "the holder's outcome");
    let (state, _, _, remote) = finish(1, super::ACCEPTED, Some("net-1"));
    assert_eq!(
        (state.as_str(), remote.as_str()),
        ("CdsAccepted", "net-1"),
        "the network had it after all"
    );
    let (state, _, _, remote) = finish(3, super::ACCEPTED, Some("net-2"));
    assert_eq!((state.as_str(), remote.as_str()), ("CdsAccepted", "net-1"));
    let (state, _, _, _) = finish(3, super::FAILED, None);
    assert_eq!(state, "CdsAccepted");
}

/// The lease of a delivery goes on while it is being sent, and no more once the node stopped.
#[test]
fn a_stop_ends_the_renewing_of_leases() {
    let bed = bed("stopping", true);
    let _entered = bed.ctx.enter();
    login("alice");
    let seq = bed.send("<p>hello</p>");
    let _authz = bed.ctx.disable_authz();
    let find = || {
        bed.facade
            .find("moqui.chat.ChatBridgeDelivery")
            .unwrap()
            .eq("chatRoomId", text(&bed.room))
            .eq("eventSeq", Value::I64(seq))
            .eq("chatRoomBridgeId", text("MB"))
    };
    let of_row = |name: &str| find().one().unwrap().unwrap().get(name).map(to_plain_string);
    let id = of_row("chatBridgeDeliveryId").unwrap();
    let factory = bed.ctx.factory();
    let soon = super::now_millis() + 1_000;
    find()
        .update_all([
            ("attemptCount".to_string(), Value::I64(1)),
            ("leaseOwner".to_string(), text(&super::node_id(factory))),
            ("leaseExpireDate".to_string(), Value::I64(soon)),
        ])
        .unwrap();
    let worker = super::worker(factory);
    let _sending = super::Sending::new(&worker, &id, 1);
    super::renew_leases(factory, &bed.facade);
    assert!(of_row("leaseExpireDate").unwrap().parse::<i64>().unwrap() > soon + 1_000);
    let (weak, renewing) = (Arc::downgrade(factory), Arc::clone(&worker));
    let renewer = std::thread::spawn(move || super::renew_while_running(&weak, &renewing));
    super::stop_all(factory);
    renewer.join().unwrap();
    assert!(worker.state.lock().unwrap().stopped);
}

/// A transaction sent again while it is still being worked answers its outcomes so far and works nothing twice; a second
/// worker's stale outcomes never undo the first's; a batch done keeps its items' names, not their text.
#[test]
fn a_repeated_transaction_works_nothing_twice_and_a_done_batch_keeps_no_text() {
    let bed = bed("tombstone", true);
    let _entered = bed.ctx.enter();
    login("alice");
    let batch = json!([
        {"itemId": "i1", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "t-m1",
            "externalUserId": "+15557", "text": "secret words"},
        {"itemId": "i2", "type": "edit", "externalRoomId": "+1555000A", "externalEventId": "t-e1",
            "externalUserId": "+15557", "relatesToExternalEventId": "t-m0", "text": "edited secret"}
    ]);
    let first = bed.ingest("BA", "token-a", "W1", batch.clone());
    assert_eq!(errors(), "");
    let states = |out: &BTreeMap<String, Value>| outcomes(out).into_iter().map(|item| item.1).collect::<Vec<_>>();
    assert_eq!(states(&first), vec!["accepted", "waiting"]);
    let messages = || {
        bed.count(
            "moqui.chat.ChatEvent",
            &[("chatRoomId", text(&bed.room)), ("eventTypeEnumId", text("CetMessage"))],
        )
    };
    let again = bed.ingest("BA", "token-a", "W1", batch);
    assert_eq!(out_text(&again, "duplicate"), "true");
    assert_eq!(states(&again), vec!["accepted", "waiting"]);
    assert_eq!(messages(), 1);
    // a second worker that saw i1 waiting and lost the race on it
    {
        let _authz = bed.ctx.disable_authz();
        ok(
            &format!("{BRIDGES}.update#InboundOutcomes"),
            &[
                ("chatBridgeId", text("BA")),
                ("transactionId", text("W1")),
                (
                    "outcomesJson",
                    text(r#"{"i1":{"outcome":"rejected","reasonCode":"failed"},"i2":{"outcome":"waiting"}}"#),
                ),
                ("waitingCount", Value::I64(1)),
            ],
        );
    }
    let kept = || {
        call(
            &format!("{BRIDGES}.get#InboundOutcomes"),
            &[("chatBridgeId", text("BA")), ("transactionId", text("W1"))],
        )
    };
    assert_eq!(states(&kept()), vec!["accepted", "waiting"]);
    // the edit's message comes: the batch is done, and keeps no text
    let target = bed.ingest(
        "BA",
        "token-a",
        "W2",
        json!([{"itemId": "m0", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "t-m0",
            "externalUserId": "+15557", "text": "first words"}]),
    );
    assert_eq!(states(&target), vec!["accepted"]);
    assert_eq!(states(&kept()), vec!["accepted", "accepted"]);
    let _authz = bed.ctx.disable_authz();
    let row = bed
        .facade
        .find("moqui.chat.ChatBridgeInbound")
        .unwrap()
        .eq("chatBridgeId", text("BA"))
        .eq("transactionId", text("W1"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(row.get("statusId").map(to_plain_string).as_deref(), Some("CbiDone"));
    let stored = row.get("batchJson").map(to_plain_string).unwrap_or_default();
    assert!(!stored.contains("secret"), "a done batch keeps no text: {stored}");
    assert!(stored.contains("i2"), "its items' names: {stored}");
}

/// The bridge an event came from is an external actor's only: a local user who names one still sends to every bridge.
/// A network's own conversation of a mapping (a Twilio Conversation), kept by store#MappingThread right after the adapter
/// made it, goes with each later send; another mapping of the bridge cannot take it, and a room with no mapping has none.
#[test]
fn a_mappings_thread_is_kept_once_and_goes_with_its_sends() {
    let bed = bed("thread", true);
    let _entered = bed.ctx.enter();
    let store = |room: &str, thread: &str| {
        let _authz = bed.ctx.disable_authz();
        let out = call(
            &format!("{BRIDGES}.store#MappingThread"),
            &[
                ("chatBridgeId", text("BA")),
                ("externalRoomId", text(room)),
                ("externalThreadId", text(thread)),
            ],
        );
        errors();
        out
    };
    assert_eq!(out_text(&store("+1555000A", "CH-1"), "chatRoomBridgeId"), "MA");
    assert_eq!(out_text(&store("+1555000Z", "CH-2"), "reasonCode"), "noMapping");
    login("alice");
    bed.send("<p>in the conversation</p>");
    bed.round(0);
    let sent = bed.a.sent();
    assert_eq!(sent.last().and_then(|sent| sent.thread.as_deref()), Some("CH-1"));
    assert_eq!(bed.b.sent().last().and_then(|sent| sent.thread.clone()), None);
    // another room's mapping on the bridge: refused
    row(
        &bed.facade,
        "moqui.chat.ChatRoomBridge",
        &[
            ("chatRoomBridgeId", text("MZ")),
            ("chatRoomId", text("OTHER_ROOM")),
            ("chatBridgeId", text("BA")),
            ("externalRoomId", text("+1555000Z")),
            ("directionEnumId", text("CrbBoth")),
            ("fromDate", Value::I64(now())),
        ],
    );
    assert_eq!(out_text(&store("+1555000Z", "CH-1"), "reasonCode"), "threadTaken");
}

#[test]
fn a_local_message_names_no_source_bridge() {
    let bed = bed("source", true);
    let _entered = bed.ctx.enter();
    login("alice");
    let seq = out_number(
        &ok(
            &format!("{CHAT}.send#Message"),
            &[
                ("chatRoomId", text(&bed.room)),
                ("body", text("<p>to everyone</p>")),
                ("sourceChatBridgeId", text("BA")),
            ],
        ),
        "eventSeq",
    );
    assert_eq!(bed.deliveries_of(seq), 2);
}

/// A reply names the network's id of what it replies to (plans/archive/Comms-Messaging2.md §5): a message this server sent there
/// (its accepted delivery's id) or one that came from there (its external mapping); a reply to a message the network
/// never had names none, and goes as a plain message.
#[test]
fn a_reply_names_its_targets_id_on_the_network_when_it_has_one() {
    let bed = bed("reply", true);
    let _entered = bed.ctx.enter();
    login("alice");
    let first = bed.send("<p>first</p>");
    bed.round(0);
    let ingested = bed.ingest(
        "BB",
        "token-b",
        "reply-1",
        json!([{"itemId": "m1", "type": "message", "externalRoomId": "+1555000B", "externalEventId": "ext-1",
            "externalUserId": "+15550001", "text": "from outside"}]),
    );
    assert_eq!(outcomes(&ingested)[0].1, "accepted", "{ingested:?}");
    let outside = bed
        .timeline()
        .iter()
        .map(|event| field(event, "eventSeq"))
        .filter_map(|seq| seq.parse::<i64>().ok())
        .max()
        .unwrap();
    let reply = |to: i64, body: &str| {
        login("alice");
        ok(
            &format!("{CHAT}.send#Message"),
            &[
                ("chatRoomId", text(&bed.room)),
                ("body", text(body)),
                ("replyToEventSeq", Value::I64(to)),
            ],
        );
        bed.round(0);
        bed.b.sent().last().unwrap().clone()
    };
    let mine = bed.delivery(first, "MB").3;
    assert_eq!(reply(first, "<p>to mine</p>").reply.as_deref(), Some(mine.as_str()));
    assert_eq!(reply(outside, "<p>to theirs</p>").reply.as_deref(), Some("ext-1"));
    // a message that never reached network a (its delivery failed): the reply goes there plain
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.ChatBridgeDelivery")
            .unwrap()
            .eq("chatRoomId", text(&bed.room))
            .eq("eventSeq", Value::I64(first))
            .eq("chatRoomBridgeId", text("MA"))
            .update_all(vec![("statusId".to_string(), text("CdsFailed"))])
            .unwrap();
        bed.facade
            .find("moqui.chat.ChatEventExternal")
            .unwrap()
            .eq("chatRoomId", text(&bed.room))
            .eq("eventSeq", Value::I64(first))
            .eq("chatBridgeId", text("BA"))
            .delete_all()
            .unwrap();
    }
    reply(first, "<p>again</p>");
    let plain = bed.a.sent().last().unwrap().clone();
    assert_eq!((plain.text.as_deref(), plain.reply), (Some("again"), None));
}

/// `get#BridgeCapabilities` answers whether this build has each adapter asked for by name (Settings › Chat's iMessage).
#[test]
fn bridge_capabilities_say_which_adapters_this_build_has() {
    let bed = bed("built", true);
    let _entered = bed.ctx.enter();
    let out = ok(
        &format!("{CHAT}.get#BridgeCapabilities"),
        &[(
            "adapterNameList",
            Value::List(vec![text("built-a"), text("bluebubbles-not-here")]),
        )],
    );
    let Some(Value::Map(adapters)) = out.get("adapterMap") else {
        panic!("no adapterMap: {out:?}");
    };
    assert_eq!(adapters.get("built-a"), Some(&Value::Bool(true)));
    assert_eq!(adapters.get("bluebubbles-not-here"), Some(&Value::Bool(false)));
}

#[test]
fn a_webhooks_replay_window_is_at_most_half_the_time_its_signature_is_held() {
    // a timestamp up to the window ahead of now is taken until the window past it, so the replay cache must hold a
    // signature twice the window: the default cache (300 s live) gives 150 s either side of now
    assert_eq!(super::web::window_within(300_000, 300_000, 0), 150_000);
    assert_eq!(super::web::window_within(300_000, 900_000, 0), 300_000);
    // the shorter of the live and idle times
    assert_eq!(super::web::window_within(300_000, 900_000, 200_000), 100_000);
    // a cache that holds entries for good leaves the wanted window
    assert_eq!(super::web::window_within(300_000, 0, 0), 300_000);
}

#[test]
fn a_rich_message_goes_to_the_adapter_with_its_fallback_as_its_text() {
    let bed = bed("rich", true);
    let _entered = bed.ctx.enter();
    login("alice");
    let rich = json!({"kind": "text", "text": "Your table is ready", "suggestions": [
        {"type": "reply", "text": "On my way", "postback": "table:yes"},
        {"type": "url", "text": "Menu", "url": "https://example.test/menu"}]});
    let out = ok(
        "org.moqui.chat.ChatRichServices.send#Rich",
        &[
            ("chatRoomId", text(&bed.room)),
            ("rich", moqui_lib::json::from_json(&rich)),
        ],
    );
    let seq = out_number(&out, "eventSeq");
    bed.round(0);
    let sent = bed.b.sent();
    let last = sent.last().expect("sent to the bridge");
    assert_eq!(
        last.text.as_deref(),
        Some("Your table is ready\n\nMenu: https://example.test/menu\nReply: On my way"),
        "the fallback, for a network with no cards"
    );
    let given = last.rich.as_ref().expect("the cards go with it");
    assert_eq!(given["kind"], "text");
    assert_eq!(
        given["suggestions"][0]["postback"], "user:On my way",
        "a member's postback is its words"
    );
    // an edit or a reaction carries none; a plain message none
    bed.send("<p>plain</p>");
    bed.round(0);
    assert!(bed.b.sent().last().unwrap().rich.is_none());
    assert_eq!(bed.deliveries_of(seq), 2);
}

#[test]
fn a_poll_goes_to_the_adapter_with_its_question_and_the_count_of_its_options() {
    let bed = bed("poll", true);
    let _entered = bed.ctx.enter();
    login("alice");
    let options = Value::List(["Pizza", "Sushi", "Salad"].iter().map(|option| text(option)).collect());
    ok(
        "org.moqui.chat.ChatServices.create#Poll",
        &[
            ("chatRoomId", text(&bed.room)),
            ("question", text("Lunch?")),
            ("optionList", options),
        ],
    );
    bed.round(0);
    let sent = bed.b.sent();
    let last = sent.last().expect("sent to the bridge");
    assert_eq!(
        last.poll,
        Some(super::PollSummary {
            question: "Lunch?".to_string(),
            options: 3
        })
    );
    // a plain message is no poll
    bed.send("<p>plain</p>");
    bed.round(0);
    assert!(bed.b.sent().last().unwrap().poll.is_none());
}

#[test]
fn a_rooms_typing_goes_to_each_bridge_at_most_once_in_15_seconds_and_one_failing_skips_none() {
    let bed = bed("typing", true);
    let _entered = bed.ctx.enter();
    let typing = |at: i64| {
        let _authz = bed.ctx.disable_authz();
        ok(
            &format!("{BRIDGES}.send#BridgeTyping"),
            &[("chatRoomId", text(&bed.room)), ("nowMillis", Value::I64(at))],
        )
    };
    let start = now();
    let first = typing(start);
    assert_eq!(out_number(&first, "sent"), 2, "both bridges are asked");
    assert_eq!(bed.a.typed().len(), 1, "a's indicator failed and was logged");
    assert_eq!(bed.b.typed().len(), 1, "and b's went all the same");
    let again = typing(start + 5_000);
    assert_eq!(again.get("throttled"), Some(&Value::Bool(true)));
    assert_eq!(bed.b.typed().len(), 1);
    typing(start + super::TYPING_EVERY_MILLIS + 1);
    assert_eq!(bed.b.typed().len(), 2, "past the window it goes again");
}

/// Our read receipts (plans/archive/Comms-Messaging2.md §1): only for a reader who chose them, of each bridge's latest message
/// the marker reached (none while a newer one is unread), once for each message.
#[test]
fn a_read_receipt_goes_for_each_bridges_latest_message_once_and_only_when_the_reader_chose_it() {
    let bed = bed("reads", false);
    let _entered = bed.ctx.enter();
    login("alice");
    let message = |bridge: &str, token: &str, room: &str, id: &str| {
        let out = bed.ingest(
            bridge,
            token,
            id,
            json!([{"itemId": id, "type": "message", "externalRoomId": room, "externalEventId": id,
                "externalUserId": "+15559990", "text": "from outside"}]),
        );
        assert_eq!(outcomes(&out)[0].1, "accepted");
    };
    message("BA", "token-a", "+1555000A", "a-1");
    message("BA", "token-a", "+1555000A", "a-2");
    message("BB", "token-b", "+1555000B", "b-1");
    let mine = bed.send("<p>ours</p>");
    let read = |seq: i64| {
        let _authz = bed.ctx.disable_authz();
        ok(
            &format!("{BRIDGES}.send#BridgeRead"),
            &[
                ("chatRoomId", text(&bed.room)),
                ("eventSeq", Value::I64(seq)),
                ("userId", text("alice")),
            ],
        )
    };
    let off = read(mine);
    assert_eq!(
        (out_number(&off, "sent"), out_text(&off, "off")),
        (0, "true".to_string())
    );
    row(
        &bed.facade,
        "moqui.security.UserPreference",
        &[
            ("userId", text("alice")),
            ("preferenceKey", text(super::RCS_READ_PREFERENCE)),
            ("preferenceValue", text("Y")),
        ],
    );
    assert_eq!(out_number(&read(mine), "sent"), 2);
    assert_eq!(bed.a.reads(), vec![("+1555000A".to_string(), "a-2".to_string())]);
    assert_eq!(bed.b.reads(), vec![("+1555000B".to_string(), "b-1".to_string())]);
    assert_eq!(out_number(&read(mine), "sent"), 0, "once for a message");
    message("BA", "token-a", "+1555000A", "a-3");
    assert_eq!(
        out_number(&read(mine + 1), "sent"),
        1,
        "only the bridge with a new message"
    );
    assert_eq!(bed.a.reads().last().unwrap().1, "a-3");
    // a newer message of theirs unread: none (a network's receipt may mark all of theirs read), until the marker
    // reaches it
    message("BA", "token-a", "+1555000A", "a-4");
    message("BA", "token-a", "+1555000A", "a-5");
    assert_eq!(out_number(&read(mine + 2), "sent"), 0, "a-5 is not read yet");
    assert_eq!(bed.a.reads().len(), 2);
    assert_eq!(out_number(&read(mine + 3), "sent"), 1);
    assert_eq!(bed.a.reads().last().unwrap().1, "a-5");
}

/// The spam filter's number lookup (plans/archive/Comms-Messaging.md §18.3 phase 11): a bridge whose adapter has none, and a
/// bridge not found, answer notSupported, never an error, so the text it judges goes on.
#[test]
fn a_bridge_with_no_number_lookup_answers_not_supported() {
    let bed = bed("lookup", false);
    let _entered = bed.ctx.enter();
    for id in ["BA", "NONE"] {
        let out = ok(
            &format!("{BRIDGES}.lookup#BridgeNumber"),
            &[("chatBridgeId", text(id)), ("phoneNumber", text("+15550001111"))],
        );
        assert_eq!(out_text(&out, "reasonCode"), "notSupported", "{id}");
    }
}

/// A message whose files the adapter refuses (too large for a text, too many, none taken) goes as its words alone when
/// it has some (a sticker's "Sticker 👍", plans/archive/Comms-Messaging.md §18.3 phase 20); another failure, or no words, stays.
#[test]
fn a_refused_file_goes_as_the_messages_words() {
    let request = super::DeliveryRequest {
        chat_bridge_delivery_id: "D1".to_string(),
        idempotency_key: "moqui-chat:D1".to_string(),
        chat_room_id: "R1".to_string(),
        event_seq: 1,
        external_room_id: "+15550001111/+15550002222".to_string(),
        external_thread_id: None,
        kind: super::DeliveryKind::Message,
        text: None,
        html: None,
        sender_name: None,
        sender_user_id: Some("alice".to_string()),
        origin_network: None,
        relay_mark: None,
        attachments: vec![super::DeliveryAttachment {
            chat_attachment_id: "A1".to_string(),
            file_name: Some("sticker.webp".to_string()),
            content_type: Some("image/webp".to_string()),
            file_size: Some(900_000),
        }],
        target_remote_id: None,
        reply_to_remote_id: None,
        reaction_key: None,
        rich: None,
        location: None,
        text_form: Some("Sticker 👍".to_string()),
        poll: None,
        rcs_only: None,
        attempt: 1,
    };
    let refused = |reason: &str| super::DeliveryOutcome::Failed {
        reason_code: reason.to_string(),
        error: "no".to_string(),
    };
    for reason in ["mediaTooLarge", "tooManyFiles", "mmsNotSetUp"] {
        let words = super::words_instead(&request, &refused(reason)).expect(reason);
        assert_eq!(words.text.as_deref(), Some("Sticker 👍"));
        assert!(words.attachments.is_empty());
    }
    assert!(
        super::words_instead(&request, &refused("optedOut")).is_none(),
        "another refusal stays"
    );
    let silent = super::DeliveryRequest {
        text_form: None,
        poll: None,
        ..request.clone()
    };
    assert!(
        super::words_instead(&silent, &refused("mediaTooLarge")).is_none(),
        "no words: it stays refused"
    );
    let accepted = super::DeliveryOutcome::Accepted {
        remote_event_id: "x".to_string(),
    };
    assert!(super::words_instead(&request, &accepted).is_none());
}

/// A message's files are fetched before it is posted, each on its own: one that is not there is named in the message. With
/// `filesLater` and a bridge worker running, the message waits for them, and is posted with them once they are here.
#[test]
fn a_message_comes_with_its_files_at_once_or_once_they_are_fetched() {
    let bed = bed("files", false);
    let _entered = bed.ctx.enter();
    let message = |id: &str, later: bool| {
        json!([{"itemId": id, "type": "message", "externalRoomId": "+1555000A", "externalEventId": id,
            "externalUserId": "dora@files.example.test", "displayName": "Dora", "text": "See these", "filesLater": later,
            "media": [{"url": "https://files.example.test/notes.txt", "contentType": "text/plain"},
                {"url": "https://files.example.test/gone.png", "contentType": "image/png"}]}])
    };
    let posted = |count: usize| {
        let texts: Vec<String> = bed
            .timeline()
            .iter()
            .map(|event| field(event, "bodyText"))
            .filter(|text| text.contains("See these"))
            .collect();
        assert!(
            texts.iter().all(|text| text.contains("A file not received: image/png")),
            "{texts:?}"
        );
        let files = bed.count("moqui.chat.ChatAttachment", &[("chatRoomId", text(&bed.room))]);
        texts.len() == count && files == i64::try_from(count).unwrap()
    };
    // no bridge worker runs in this process: fetched by the caller
    let out = bed.ingest("BA", "token-a", "files-1", message("f1", true));
    assert_eq!(outcomes(&out)[0].1, "accepted", "{out:?}");
    assert!(posted(1));

    let factory = current_factory().unwrap();
    worker(&factory)
        .started
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let out = bed.ingest("BA", "token-a", "files-2", message("f2", true));
    let first = outcomes(&out)[0].clone();
    assert_eq!((first.1.as_str(), first.2.as_str()), ("waiting", "files"), "{out:?}");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let done = || {
        bed.count(
            "moqui.chat.ChatBridgeInbound",
            &[("transactionId", text("files-2")), ("statusId", text("CbiDone"))],
        ) == 1
    };
    while !done() {
        assert!(std::time::Instant::now() < until, "the files were not fetched");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(posted(2));
}

/// A file from a bridge is scanned for malware before it is kept: one with something in it is named in the message as not
/// received, and the finding names the bridge, not a user.
#[test]
fn a_bridge_file_that_the_malware_scan_refuses_is_not_kept() {
    let _alone = moqui_lib::sync::lock(&crate::resource::malware::ALONE);
    let bed = bed("scanned", false);
    let _entered = bed.ctx.enter();
    let scanner = crate::resource::malware::stand_in::StandIn::start().unwrap();
    // set for the whole process: put back before the lock goes to the next test of the scan
    struct Address(std::sync::Arc<ExecutionContextFactory>);
    impl Address {
        fn set(&self, value: Option<&str>) {
            let set = self
                .0
                .set_conf_value("resource-facade/malware-scan@address", value, false);
            assert!(set.is_ok() || std::thread::panicking(), "{set:?}");
        }
    }
    impl Drop for Address {
        fn drop(&mut self) {
            self.set(None);
        }
    }
    let address = Address(current_factory().unwrap());
    address.set(Some(&scanner.address()));
    let message = json!([{"itemId": "s1", "type": "message", "externalRoomId": "+1555000A", "externalEventId": "s1",
        "externalUserId": "dora@files.example.test", "displayName": "Dora", "text": "See these",
        "media": [{"url": "https://files.example.test/notes.txt", "contentType": "text/plain"},
            {"url": "https://files.example.test/tool.bin", "contentType": "application/octet-stream"}]}]);
    let out = bed.ingest("BA", "token-a", "scanned-1", message);
    assert_eq!(outcomes(&out)[0].1, "accepted", "{out:?}");
    let files = bed.count("moqui.chat.ChatAttachment", &[("chatRoomId", text(&bed.room))]);
    assert_eq!(files, 1, "the ordinary file alone is kept");
    assert_eq!(
        bed.count("moqui.security.MalwareFinding", &[("sender", text("chat bridge BA"))]),
        1
    );
}
