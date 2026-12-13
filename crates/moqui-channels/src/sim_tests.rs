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

//! The `sim` adapter (plans/archive/Comms-Messaging2.md §2) on an in-memory facade, with a recording push and a test's clock: a
//! send waits for the phone and pushes it once a bridge in 5 minutes, never a signed-out phone; a delivery waiting past
//! 2 minutes marks the bridge not connected, once; one past `chat@sim-send-wait-hours` fails `phoneUnreachable`; a
//! file the phone posted is read once from the server's store, and nothing else is fetched.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::{
    BridgeInfo, ChatBridgeAdapter as _, DeliveryKind, DeliveryOutcome, DeliveryRequest, Encryption,
};
use moqui_lib::object::{to_plain_string, Value};

use super::{upload_id, upload_location, verdict, Phone, SimAdapter, Verdict, SIGNED_OUT, WAITING};

const BRIDGE: &str = "SIM1";
const KEY: &str = "hashed-device-key";
const MINUTE: i64 = 60_000;
const HOUR: i64 = 3_600_000;

struct Bed {
    ctx: ExecutionContext,
    facade: EntityFacade,
    adapter: SimAdapter,
    pushes: Arc<Mutex<Vec<Phone>>>,
    clock: Arc<AtomicI64>,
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

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// alice's phone, bridge SIM1, connected, its device key live; the adapter with a recording push and a clock at now.
fn bed() -> Bed {
    let ctx = ExecutionContextFactory::test_context_in(
        r#"<moqui-conf><chat sim-send-wait-hours="72"/></moqui-conf>"#,
        moqui_core::service::ServicePools::inline(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    // the phone's files (dbresource://) are kept in tables the in-memory facade has
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let pushes = Arc::new(Mutex::new(Vec::new()));
    let clock = Arc::new(AtomicI64::new(now()));
    let recorded = Arc::clone(&pushes);
    let read = Arc::clone(&clock);
    let adapter = SimAdapter::new(
        Arc::new(move |phone: &Phone| {
            recorded.lock().unwrap().push(phone.clone());
            Ok(())
        }),
        Arc::new(move || read.load(Ordering::SeqCst)),
    );
    {
        let _entered = ctx.enter();
        row(
            &facade,
            "moqui.security.UserAccount",
            &[("userId", text("alice")), ("username", text("alice"))],
        );
        row(
            &facade,
            "moqui.security.UserLoginKey",
            &[
                ("loginKey", text(KEY)),
                ("userId", text("alice")),
                ("deviceName", text("Pixel")),
                ("fromDate", Value::I64(0)),
            ],
        );
        row(
            &facade,
            "moqui.chat.ChatBridge",
            &[
                ("chatBridgeId", text(BRIDGE)),
                ("typeEnumId", text("CbtSim")),
                ("adapterName", text("sim")),
                ("ownerUserId", text("alice")),
                ("deviceInstallId", text("0123456789abcdef0123456789abcdef")),
                ("deviceLoginKey", text(KEY)),
                ("statusId", text("CbsConnected")),
            ],
        );
    }
    Bed {
        ctx,
        facade,
        adapter,
        pushes,
        clock,
    }
}

impl Bed {
    fn info(&self) -> BridgeInfo {
        BridgeInfo {
            chat_bridge_id: BRIDGE.to_string(),
            type_enum_id: "CbtSim".to_string(),
            adapter_name: "sim".to_string(),
            name: "SIM texts".to_string(),
            config: serde_json::Value::Null,
        }
    }

    /// Delivery `id` to `room`, made `age` milliseconds before the clock, and its request.
    fn delivery(&self, id: &str, room: &str, age: i64) -> DeliveryRequest {
        row(
            &self.facade,
            "moqui.chat.ChatBridgeDelivery",
            &[
                ("chatBridgeDeliveryId", text(id)),
                ("chatBridgeId", text(BRIDGE)),
                ("statusEnumId", text("CdsPending")),
                ("createdDate", Value::I64(self.clock.load(Ordering::SeqCst) - age)),
            ],
        );
        request(id, room)
    }

    fn deliver(&self, request: &DeliveryRequest) -> DeliveryOutcome {
        let _authz = self.ctx.disable_authz();
        self.adapter.deliver(&self.info(), request)
    }

    fn later(&self, millis: i64) {
        self.clock.fetch_add(millis, Ordering::SeqCst);
    }

    fn pushed(&self) -> usize {
        self.pushes.lock().unwrap().len()
    }

    fn bridge(&self, field: &str) -> String {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatBridge")
            .unwrap()
            .eq("chatBridgeId", text(BRIDGE))
            .one()
            .unwrap()
            .and_then(|row| row.get(field).filter(|value| !value.is_null()).map(to_plain_string))
            .unwrap_or_default()
    }
}

fn request(id: &str, room: &str) -> DeliveryRequest {
    DeliveryRequest {
        chat_bridge_delivery_id: id.to_string(),
        idempotency_key: format!("moqui-chat:R1:1:{id}"),
        chat_room_id: "R1".to_string(),
        event_seq: 1,
        external_room_id: room.to_string(),
        external_thread_id: None,
        kind: DeliveryKind::Message,
        text: Some("On my way".to_string()),
        html: None,
        sender_name: Some("Alice".to_string()),
        sender_user_id: Some("alice".to_string()),
        origin_network: None,
        relay_mark: None,
        attachments: Vec::new(),
        target_remote_id: None,
        reply_to_remote_id: None,
        reaction_key: None,
        rich: None,
        location: None,
        text_form: None,
        poll: None,
        rcs_only: None,
        attempt: 1,
    }
}

/// A wait saying `text`, asked again within the 2 minutes of a fresh delivery or the 10 of an older one.
fn waits_with(outcome: &DeliveryOutcome, text: &str) -> bool {
    matches!(outcome, DeliveryOutcome::Wait { error, retry_after_ms } if error == text && *retry_after_ms <= 600_000 && *retry_after_ms >= 1_000)
}

/// A fresh delivery is asked again once it is just past 2 minutes old, so "not connected" comes then; later every 10.
#[test]
fn the_first_wait_ends_past_two_minutes() {
    assert_eq!(super::first_wait(0), 121_000);
    assert_eq!(super::first_wait(MINUTE), 61_000);
    assert_eq!(super::first_wait(2 * MINUTE), 1_000);
    assert_eq!(super::first_wait(3 * MINUTE), 600_000);
}

#[test]
fn the_rules_of_a_wait() {
    assert_eq!(verdict(73 * HOUR, 72 * HOUR, true, true), Verdict::Unreachable);
    assert_eq!(
        verdict(73 * HOUR, 0, true, false),
        Verdict::Waiting {
            push: false,
            unseen: true
        }
    );
    assert_eq!(verdict(MINUTE, 72 * HOUR, false, true), Verdict::SignedOut);
    assert_eq!(
        verdict(MINUTE, 72 * HOUR, true, true),
        Verdict::Waiting {
            push: true,
            unseen: false
        }
    );
    assert_eq!(
        verdict(3 * MINUTE, 72 * HOUR, true, false),
        Verdict::Waiting {
            push: false,
            unseen: true
        }
    );
}

/// A send waits for the phone, which is pushed once a bridge in 5 minutes on this node, whatever the deliveries; the
/// adapter keeps the status, never sends, and says what the network is.
#[test]
fn a_send_waits_and_pushes_the_phone_once_in_five_minutes() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    assert!(bed.adapter.keeps_status());
    let capabilities = bed.adapter.capabilities(&bed.info());
    assert!(capabilities.idempotent && !capabilities.edit && !capabilities.delete && !capabilities.reaction);
    assert_eq!(capabilities.encryption, Encryption::NoneByNetwork);
    assert_eq!(capabilities.group_max, 20);
    let first = bed.delivery("D1", "+18015550142", 0);
    assert!(waits_with(&bed.deliver(&first), WAITING));
    let second = bed.delivery("D2", "+18015550142", 0);
    assert!(waits_with(&bed.deliver(&second), WAITING));
    assert_eq!(bed.pushed(), 1);
    assert_eq!(
        bed.pushes.lock().unwrap()[0],
        Phone {
            chat_bridge_id: BRIDGE.to_string(),
            owner_user_id: "alice".to_string(),
            login_key: KEY.to_string(),
        }
    );
    bed.later(4 * MINUTE);
    bed.deliver(&first);
    assert_eq!(bed.pushed(), 1);
    bed.later(2 * MINUTE);
    bed.deliver(&first);
    assert_eq!(bed.pushed(), 2);
}

/// A delivery that waits past 2 minutes marks the connected bridge not connected with "Waiting for your phone", once
/// (its phone's last post, lastStatusDate, stays); a fresh one leaves it.
#[test]
fn a_wait_past_two_minutes_marks_the_bridge_not_connected() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let fresh = bed.delivery("D1", "+18015550142", MINUTE);
    bed.deliver(&fresh);
    assert_eq!(bed.bridge("statusId"), "CbsConnected");
    let old = bed.delivery("D2", "+18015550142", 3 * MINUTE);
    bed.deliver(&old);
    assert_eq!(bed.bridge("statusId"), "CbsNotConnected");
    assert_eq!(bed.bridge("lastErrorText"), WAITING);
    assert_eq!(bed.bridge("lastStatusDate"), "");
}

/// A phone whose key is gone or past its time is pushed nothing: the send waits, saying so, and so does the bridge.
#[test]
fn a_signed_out_phone_is_pushed_nothing() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.security.UserLoginKey")
            .unwrap()
            .eq("loginKey", text(KEY))
            .update_all(vec![("thruDate".to_string(), Value::I64(now() - MINUTE))])
            .unwrap();
    }
    let request = bed.delivery("D1", "+18015550142", 0);
    assert!(waits_with(&bed.deliver(&request), SIGNED_OUT));
    assert_eq!(bed.pushed(), 0);
    assert_eq!(bed.bridge("statusId"), "CbsNotConnected");
    assert_eq!(bed.bridge("lastErrorText"), SIGNED_OUT);
}

/// Past chat@sim-send-wait-hours a send fails phoneUnreachable, with no push; a sender that takes no reply and a
/// change of a message fail at once.
#[test]
fn a_send_past_the_wait_fails_phone_unreachable() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let old = bed.delivery("D1", "+18015550142", 73 * HOUR);
    match bed.deliver(&old) {
        DeliveryOutcome::Failed { reason_code, error } => {
            assert_eq!(reason_code, "phoneUnreachable");
            assert_eq!(error, "Your phone did not send it");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(bed.pushed(), 0);
    let short_code = bed.delivery("D2", "x:72345", 0);
    assert!(waits_with(&bed.deliver(&short_code), WAITING));
    let named = bed.delivery("D3", "x:amazon", 0);
    assert!(matches!(bed.deliver(&named), DeliveryOutcome::Failed { reason_code, .. } if reason_code == "noReply"));
    let mut edit = bed.delivery("D4", "+18015550142", 0);
    edit.kind = DeliveryKind::Edit;
    assert!(matches!(bed.deliver(&edit), DeliveryOutcome::Failed { reason_code, .. } if reason_code == "unsupported"));
}

/// A file the phone posted is read once from the server's store, then gone; an address is never fetched.
#[test]
fn a_posted_file_is_read_once_and_nothing_else_is_fetched() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    assert_eq!(upload_id("sim:upload/U1-a_b"), Some("U1-a_b"));
    assert_eq!(upload_id("sim:upload/../x"), None);
    assert_eq!(upload_id("https://example.com/a.jpg"), None);
    bed.ctx
        .factory()
        .resource()
        .write_bytes(&upload_location(BRIDGE, "U1"), b"jpeg bytes")
        .unwrap();
    let fetched = bed.adapter.fetch_media(&bed.info(), "sim:upload/U1", 1_000).unwrap();
    assert_eq!(fetched.bytes, b"jpeg bytes");
    assert!(bed.adapter.fetch_media(&bed.info(), "sim:upload/U1", 1_000).is_err());
    assert!(bed
        .adapter
        .fetch_media(&bed.info(), "https://example.com/a.jpg", 1_000)
        .is_err());
}
