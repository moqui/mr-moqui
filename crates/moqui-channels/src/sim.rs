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

//! The phone's SIM texts (plans/archive/Comms-Messaging2.md §2, docs/interfaces/SIM.md): adapter `sim`, of a `CbtSim` bridge,
//! one phone install of a user whose texts the phone APK syncs to the server. It has no network of its own: the phone
//! posts what it takes in to `/qapps/simIn` (`org.moqui.chat.SimServices`, `Sim.js`), and takes what goes out from
//! `/qapps/simOutbox`.
//!
//! - Out: [`SimAdapter::deliver`] never sends. It answers [`DeliveryOutcome::Wait`] ("Waiting for your phone"; asked
//!   again when the delivery is 2 minutes old, then every 10 minutes; no attempt counted) and pushes the phone a `simSend` (`send#WebPush`, to the bridge's `deviceLoginKey`
//!   alone) at most once a bridge in [`PUSH_EVERY_MILLIS`] on this node, so its crate takes the outbox. The phone's
//!   answer (`/qapps/simSent`, `finish#SimSend`) ends the delivery. A delivery older than `chat@sim-send-wait-hours`
//!   (72) fails `phoneUnreachable` ("Your phone did not send it"), which the user may send again and a late send from
//!   the phone still corrects.
//! - The phone's key is checked live: a push goes only to a `deviceLoginKey` whose `UserLoginKey` is the owner's and
//!   not past its `thruDate`; else the delivery waits with "Your phone is signed out of this account".
//! - Status: [`keeps_status`](ChatBridgeAdapter::keeps_status), so a start does not mark the bridge connected; the
//!   phone's posts do. A wait for a delivery older than [`UNSEEN_MILLIS`] (2 minutes, the second ask) marks a connected
//!   bridge not connected with "Waiting for your phone", once; the phone's next post marks it connected again.
//! - In: a file the phone posted is kept by `receive#SimItems` at [`upload_location`] and named `sim:upload/<id>`;
//!   [`SimAdapter::fetch_media`] reads it from the server's own store, once (it is deleted), never from an address.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::{
    BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryKind, DeliveryOutcome, DeliveryRequest, Encryption,
    FetchedMedia,
};
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;

/// The adapter's name (`ChatBridge.adapterName`, and `CbtSim`'s code).
pub const ADAPTER: &str = "sim";
/// How long a delivery waits before the worker asks again: the phone's answer ends it sooner.
pub const WAIT_MILLIS: i64 = 600_000;
/// A bridge's phone is pushed at most once in this long on a node.
pub const PUSH_EVERY_MILLIS: i64 = 300_000;
/// A delivery this old that still waits marks its bridge not connected.
pub const UNSEEN_MILLIS: i64 = 120_000;
/// `chat@sim-send-wait-hours` when it is not set.
pub const DEFAULT_WAIT_HOURS: i64 = 72;
/// The most outside numbers of a group text; the phone checks its carrier's own limit.
pub const GROUP_MAX: u32 = 20;
/// What a waiting delivery and its bridge say (the room's line, each pending message).
pub const WAITING: &str = "Waiting for your phone";
/// What they say when the phone's key is gone or past its time.
pub const SIGNED_OUT: &str = "Your phone is signed out of this account";
/// What a delivery past `chat@sim-send-wait-hours` fails with.
pub const UNREACHABLE: &str = "Your phone did not send it";

const BRIDGE: &str = "moqui.chat.ChatBridge";
const DELIVERY: &str = "moqui.chat.ChatBridgeDelivery";
const LOGIN_KEY: &str = "moqui.security.UserLoginKey";
const CONNECTED: &str = "CbsConnected";
const NOT_CONNECTED: &str = "CbsNotConnected";

/// Push a SIM bridge's phone: the owner, the device key and the bridge.
pub type Pusher = dyn Fn(&Phone) -> Result<(), String> + Send + Sync;
/// The time, Unix milliseconds.
pub type Clock = dyn Fn() -> i64 + Send + Sync;

/// A bridge's phone, as a push goes to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phone {
    pub chat_bridge_id: String,
    pub owner_user_id: String,
    /// The stored hash of its device key (`UserLoginKey.loginKey`).
    pub login_key: String,
}

/// The `sim` adapter. See the module notes.
#[derive(Clone)]
pub struct SimAdapter {
    /// When this node last pushed each bridge's phone.
    pushed: Arc<Mutex<HashMap<String, i64>>>,
    push: Arc<Pusher>,
    clock: Arc<Clock>,
}

impl Default for SimAdapter {
    fn default() -> Self {
        Self::new(Arc::new(push_phone), Arc::new(moqui_core::user::now_millis))
    }
}

impl SimAdapter {
    /// The adapter with its push and clock (a test's).
    pub fn new(push: Arc<Pusher>, clock: Arc<Clock>) -> Self {
        Self {
            pushed: Arc::new(Mutex::new(HashMap::new())),
            push,
            clock,
        }
    }

    /// Whether this node pushes the bridge's phone now: not when it did in the last [`PUSH_EVERY_MILLIS`]. Kept before
    /// the push, so two deliveries at once push once.
    fn push_due(&self, bridge_id: &str, now: i64) -> bool {
        let mut pushed = lock(&self.pushed);
        if pushed
            .get(bridge_id)
            .is_some_and(|at| now - *at < PUSH_EVERY_MILLIS && now >= *at)
        {
            return false;
        }
        pushed.insert(bridge_id.to_string(), now);
        true
    }
}

fn facade() -> Option<EntityFacade> {
    ExecutionContext::with_current(|ec| ec.factory().entity()).flatten()
}

fn text_of(row: &moqui_core::entity::EntityValue, field: &str) -> Option<String> {
    row.get(field)
        .filter(|value| !value.is_null())
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn millis_of(row: &moqui_core::entity::EntityValue, field: &str) -> Option<i64> {
    row.get(field).and_then(moqui_core::user::value_millis)
}

/// `chat@sim-send-wait-hours` in milliseconds; 0 for no limit.
fn send_wait_millis() -> i64 {
    let hours = moqui_core::context::conf_env::setting("chat@sim-send-wait-hours")
        .trim()
        .parse::<i64>()
        .unwrap_or(DEFAULT_WAIT_HOURS)
        .max(0);
    hours.saturating_mul(3_600_000)
}

/// Where `receive#SimItems` keeps file `id` the phone of bridge `bridge_id` posted, until the bridge's message takes
/// it ([`SimAdapter::fetch_media`]).
pub fn upload_location(bridge_id: &str, id: &str) -> String {
    format!("dbresource://chat-sim/{bridge_id}/{id}")
}

/// The id of a file the phone posted, from its `sim:upload/<id>` (letters, digits, `_` and `-`, at most 64).
pub fn upload_id(url: &str) -> Option<&str> {
    let id = url.strip_prefix("sim:upload/")?;
    (!id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'))
    .then_some(id)
}

/// Whether a room's key can be texted from the phone: a number (`+15551234567`), a short code (`x:72345`) or a group
/// (`g:...`); an alphanumeric sender (`x:amazon`) takes no reply.
pub fn textable(external_room_id: &str) -> bool {
    match external_room_id.strip_prefix("x:") {
        Some(sender) => !sender.is_empty() && sender.bytes().all(|byte| byte.is_ascii_digit()),
        None => true,
    }
}

/// What a delivery's wait comes to, from what it and its bridge are now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Past `chat@sim-send-wait-hours`: failed `phoneUnreachable`.
    Unreachable,
    /// The phone's key is gone or past its time: wait, saying so.
    SignedOut,
    /// Wait for the phone, pushing it when `push` and marking the bridge not connected when `unseen`.
    Waiting { push: bool, unseen: bool },
}

/// The rules of a delivery that waits for the phone: `age` since it was made, `wait` the most it waits (0: no limit),
/// whether the phone's key is `live`, and whether this node may push now.
pub fn verdict(age: i64, wait: i64, live: bool, push_due: bool) -> Verdict {
    if wait > 0 && age > wait {
        Verdict::Unreachable
    } else if !live {
        Verdict::SignedOut
    } else {
        Verdict::Waiting {
            push: push_due,
            unseen: age > UNSEEN_MILLIS,
        }
    }
}

/// The phone of bridge `bridge_id` when its device key is live at `now`: the owner's `UserLoginKey`, not past its
/// `thruDate`. None when the bridge has no owner or key, or the key is gone.
fn live_phone(facade: &EntityFacade, bridge_id: &str, now: i64) -> Option<Phone> {
    let bridge = facade
        .find(BRIDGE)
        .and_then(|find| find.eq("chatBridgeId", Value::string(bridge_id)).disable_authz().one())
        .ok()
        .flatten()?;
    let owner = text_of(&bridge, "ownerUserId")?;
    let key = text_of(&bridge, "deviceLoginKey")?;
    let row = facade
        .find(LOGIN_KEY)
        .and_then(|find| find.eq("loginKey", Value::string(&key)).disable_authz().one())
        .ok()
        .flatten()?;
    let live = text_of(&row, "userId").as_deref() == Some(owner.as_str())
        && millis_of(&row, "thruDate").is_none_or(|thru| thru > now);
    live.then(|| Phone {
        chat_bridge_id: bridge_id.to_string(),
        owner_user_id: owner,
        login_key: key,
    })
}

/// Mark bridge `bridge_id` not connected with `text`, only while it is connected or says something else not connected
/// (so once); its `lastStatusDate`, the phone's last post, stays. A failure is logged.
fn mark_unseen(facade: &EntityFacade, bridge_id: &str, text: &str, now: i64) {
    let row = facade
        .find(BRIDGE)
        .and_then(|find| find.eq("chatBridgeId", Value::string(bridge_id)).disable_authz().one())
        .ok()
        .flatten();
    let Some(row) = row else {
        return;
    };
    let status = text_of(&row, "statusId").unwrap_or_default();
    let said = text_of(&row, "lastErrorText");
    if !(status == CONNECTED || (status == NOT_CONNECTED && said.as_deref() != Some(text))) {
        return;
    }
    // only while it is as read: a bridge disabled meanwhile stays disabled
    let result = facade.find(BRIDGE).and_then(|find| {
        find.eq("chatBridgeId", Value::string(bridge_id))
            .eq("statusId", Value::string(&status))
            .disable_authz()
            .update_all(vec![
                ("statusId".to_string(), Value::string(NOT_CONNECTED)),
                ("lastErrorText".to_string(), Value::string(text)),
                ("lastErrorDate".to_string(), moqui_core::user::stamp_value(now)),
            ])
    });
    if let Err(error) = result {
        tracing::warn!("SIM bridge {bridge_id}: its status was not kept: {error}");
    }
}

/// The production push: `send#WebPush` of kind `simSend` to the bridge's device key alone.
fn push_phone(phone: &Phone) -> Result<(), String> {
    let parameters = BTreeMap::from([
        (
            "userIdList".to_string(),
            Value::List(vec![Value::string(&phone.owner_user_id)]),
        ),
        (
            "loginKeyList".to_string(),
            Value::List(vec![Value::string(&phone.login_key)]),
        ),
        ("kind".to_string(), Value::string("simSend")),
        ("chatBridgeId".to_string(), Value::string(&phone.chat_bridge_id)),
    ]);
    crate::call("org.moqui.ui.NotificationServices.send#WebPush", parameters).map(|_| ())
}

/// A wait for the phone: asked again once the delivery is [`UNSEEN_MILLIS`] old (so the bridge says "not connected" then),
/// and every [`WAIT_MILLIS`] after.
fn wait(error: &str, age: i64) -> DeliveryOutcome {
    DeliveryOutcome::Wait {
        error: error.to_string(),
        retry_after_ms: first_wait(age),
    }
}

/// How long a delivery `age` milliseconds old waits before the next ask: until it is just past [`UNSEEN_MILLIS`] old,
/// then [`WAIT_MILLIS`].
pub fn first_wait(age: i64) -> i64 {
    if age <= UNSEEN_MILLIS {
        (UNSEEN_MILLIS - age.max(0) + 1_000).max(1_000)
    } else {
        WAIT_MILLIS
    }
}

impl ChatBridgeAdapter for SimAdapter {
    fn name(&self) -> &str {
        ADAPTER
    }

    fn capabilities(&self, _bridge: &BridgeInfo) -> Capabilities {
        Capabilities {
            edit: false,
            delete: false,
            reaction: false,
            // the phone keeps the ids it sent and never sends one twice
            idempotent: true,
            sends_per_minute: 0,
            // SMS and MMS: the carrier reads every text
            encryption: Encryption::NoneByNetwork,
            group_max: GROUP_MAX,
            media_max_bytes: 0,
            // anyone can send a text from any number
            sender_verified: false,
            text_max: 0,
            relay_marks: false,
        }
    }

    /// The phone's posts keep the status: a start says nothing of it.
    fn keeps_status(&self) -> bool {
        true
    }

    fn start(&self, _bridge: &BridgeInfo) -> Result<(), String> {
        Ok(())
    }

    fn stop(&self, chat_bridge_id: &str) {
        lock(&self.pushed).remove(chat_bridge_id);
    }

    fn deliver(&self, bridge: &BridgeInfo, request: &DeliveryRequest) -> DeliveryOutcome {
        if request.kind != DeliveryKind::Message {
            return DeliveryOutcome::Failed {
                reason_code: "unsupported".to_string(),
                error: "The phone sends texts only".to_string(),
            };
        }
        if !textable(&request.external_room_id) {
            return DeliveryOutcome::Failed {
                reason_code: "noReply".to_string(),
                error: "This sender takes no replies".to_string(),
            };
        }
        let Some(facade) = facade() else {
            return wait(WAITING, 0);
        };
        let now = (self.clock)();
        let bridge_id = &bridge.chat_bridge_id;
        let created = facade
            .find(DELIVERY)
            .and_then(|find| {
                find.eq("chatBridgeDeliveryId", Value::string(&request.chat_bridge_delivery_id))
                    .disable_authz()
                    .one()
            })
            .ok()
            .flatten()
            .and_then(|row| millis_of(&row, "createdDate"))
            .unwrap_or(now);
        let phone = live_phone(&facade, bridge_id, now);
        let age = now - created;
        // the push is counted only when one is to go: a delivery past its wait or of a signed-out phone takes none
        let would_push = phone.is_some() && !(send_wait_millis() > 0 && age > send_wait_millis());
        let due = would_push && self.push_due(bridge_id, now);
        match verdict(age, send_wait_millis(), phone.is_some(), due) {
            Verdict::Unreachable => DeliveryOutcome::Failed {
                reason_code: "phoneUnreachable".to_string(),
                error: UNREACHABLE.to_string(),
            },
            Verdict::SignedOut => {
                mark_unseen(&facade, bridge_id, SIGNED_OUT, now);
                wait(SIGNED_OUT, age)
            }
            Verdict::Waiting { push, unseen } => {
                if let (true, Some(phone)) = (push, phone.as_ref()) {
                    if let Err(error) = (self.push)(phone) {
                        tracing::warn!("SIM bridge {bridge_id}: its phone was not pushed: {error}");
                    }
                }
                if unseen {
                    mark_unseen(&facade, bridge_id, WAITING, now);
                }
                wait(WAITING, age)
            }
        }
    }

    /// A file the phone posted (`sim:upload/<id>`), read once from the server's own store and then deleted; never an
    /// address.
    fn fetch_media(&self, bridge: &BridgeInfo, url: &str, max_bytes: u64) -> Result<FetchedMedia, String> {
        let id = upload_id(url).ok_or_else(|| "not a file the phone posted".to_string())?;
        let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())).ok_or("no execution context")?;
        let location = upload_location(&bridge.chat_bridge_id, id);
        let bytes = factory
            .resource()
            .location_bytes(&location)
            .map_err(|error| error.message().to_string())?
            .ok_or_else(|| "the phone's file is not kept".to_string())?;
        if let Err(error) = factory.resource().delete(&location) {
            tracing::warn!(
                "SIM bridge {}: file {id} was not deleted: {}",
                bridge.chat_bridge_id,
                error.message()
            );
        }
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
            return Err(format!("it is over {max_bytes} bytes"));
        }
        Ok(FetchedMedia {
            bytes,
            content_type: None,
        })
    }
}

#[cfg(test)]
#[path = "sim_tests.rs"]
mod tests;
