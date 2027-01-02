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

//! What an adapter does at its network beside the deliveries (plans/archive/Comms-Messaging.md §18.3 phase 13):
//!
//! - `send#BridgeTyping`: a user of ours types in a room; each outbound bridge of the room whose network has a typing
//!   indicator shows it to the other side ([`super::ChatBridgeAdapter::typing`]: business RCS). At most once in
//!   [`TYPING_EVERY_MILLIS`] for a room on this node, checked before anything is read; nothing is kept or retried, and a
//!   bridge whose indicator fails is logged and the next goes on. `ChatServices.signal#Typing` starts it
//!   asynchronously, so the user's signal never waits on a network.
//! - `send#BridgeRead`: a user of ours read a room up to a message (`ChatServices.mark#Read`, asynchronously); each
//!   outbound bridge of the room whose business sender may send read receipts tells the other side that their latest
//!   message was read, only once the marker reached it ([`super::ChatBridgeAdapter::read`]: Sinch's RCS). Only for a user who chose to
//!   ([`RCS_READ_PREFERENCE`] Y, and their read receipts not off), once for each message of theirs on this node; nothing
//!   is kept or retried, and a bridge whose receipt fails is logged and the next goes on (plans/archive/Comms-Messaging2.md §1).
//! - `clean#ProviderContent` and [`sweep_contents`], once a day from the delivery worker: the contents an adapter made
//!   at its network for a send (a Twilio Content resource of a rich message, `ChatBridgeDelivery.providerContentId`)
//!   still named on a delivery whose last attempt was more than [`CONTENT_SWEEP_AGE_MILLIS`] ago (its message's final
//!   receipt deletes it; this is for one that never came, or a send that never got through). A delivery still pending
//!   or held by a worker is left. Its content is taken off the delivery first, so one that goes again meanwhile makes its
//!   own, and put back when it was not deleted. The oldest go first, each through its adapter
//!   ([`super::ChatBridgeAdapter::delete_content`]); one that fails is logged and counted
//!   (`providerContentTries`), and after [`CONTENT_TRIES`] it is let go (logged), so one that can never be deleted
//!   never holds the others up. Then each bridge's own list of ours made before that time
//!   ([`super::ChatBridgeAdapter::orphan_contents`]: a create whose answer was lost, a content not kept) that no
//!   delivery names is deleted.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use moqui_db::sql::Condition;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::{
    adapter_of, bridge_info, current_factory, force_new, int_of, now_millis, param, stamp, text_of, BridgeInfo,
    ChatBridgeAdapter, BRIDGE, DELIVERY, MAPPING,
};
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;

/// A room's typing indicator goes to its bridges at most this often (a network shows one for about 20 seconds).
pub const TYPING_EVERY_MILLIS: i64 = 15_000;
/// The user preference that sends our read receipts to a network's people (`Y`; off by default): Settings › Chat.
pub const RCS_READ_PREFERENCE: &str = "CHAT_RCS_READ_RECEIPTS";
/// The user preference of read receipts in chat: `N` sends none to anyone, a network's people too.
const READ_RECEIPTS_PREFERENCE: &str = "CHAT_READ_RECEIPTS";
/// The rooms whose last read receipt this node remembers at most; past it the memory starts again (a receipt sent twice
/// is harmless: the network marks the same message read).
const READS_KEPT: usize = 10_000;
/// A provider's content left on a delivery older than this is deleted by the sweep.
pub const CONTENT_SWEEP_AGE_MILLIS: i64 = 2 * 86_400_000;
/// The deliveries one sweep reads at most; the rest wait for the next.
const SWEEP_MAX: i64 = 500;
/// The daily sweeps a content that cannot be deleted is tried in before it is let go.
pub const CONTENT_TRIES: i64 = 5;

pub(super) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, send_bridge_typing)?;
    rust_service!(map, send_bridge_read)?;
    rust_service!(map, clean_provider_content)?;
    Ok(())
}

/// When each room's indicator last went out on this node.
#[derive(Default)]
struct Typing {
    sent: Mutex<HashMap<String, i64>>,
}

/// `send#BridgeTyping` (chatRoomId, nowMillis: a test's clock): the room's typing indicator to its outbound bridges.
/// Out: `sent` (the bridges whose adapter was asked), `throttled` (true when the room's last was too recent).
fn send_bridge_typing(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let room_id = param(parameters, "chatRoomId").unwrap_or_default();
    let now = param(parameters, "nowMillis")
        .and_then(|text| text.parse::<i64>().ok())
        .unwrap_or_else(now_millis);
    let answer = |sent: i64, throttled: bool| {
        Ok(BTreeMap::from([
            ("sent".to_string(), Value::I64(sent)),
            ("throttled".to_string(), Value::Bool(throttled)),
        ]))
    };
    if room_id.is_empty() {
        return answer(0, false);
    }
    {
        let typing = factory.extension(|_| Typing::default());
        let mut sent = lock(&typing.sent);
        if sent
            .get(&room_id)
            .is_some_and(|at| (0..TYPING_EVERY_MILLIS).contains(&(now - at)))
        {
            return answer(0, true);
        }
        sent.retain(|_, at| (0..TYPING_EVERY_MILLIS).contains(&(now - *at)));
        sent.insert(room_id.clone(), now);
    }
    let mappings = facade
        .find(MAPPING)?
        .eq("chatRoomId", Value::string(&room_id))
        .condition(Condition::is_null("thruDate"))
        .disable_authz()
        .list()?;
    let mut count = 0;
    for mapping in mappings.values() {
        if text_of(mapping, "directionEnumId").as_deref() == Some("CrbIn") {
            continue;
        }
        let (Some(bridge_id), Some(external)) = (text_of(mapping, "chatBridgeId"), text_of(mapping, "externalRoomId"))
        else {
            continue;
        };
        let row = match facade
            .find(BRIDGE)?
            .eq("chatBridgeId", Value::string(&bridge_id))
            .disable_authz()
            .one()
        {
            Ok(Some(row)) => row,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!("chat bridge {bridge_id} was not read for a typing indicator: {error}");
                continue;
            }
        };
        if super::is_stopped(&factory, facade, &row) {
            continue;
        }
        let info = bridge_info(&row);
        let Some(adapter) = adapter_of(&factory, facade, &info) else {
            continue;
        };
        count += 1;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| adapter.typing(&info, &external)));
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!("chat bridge {bridge_id}: the typing indicator was not sent: {error}"),
            Err(_) => tracing::error!("chat bridge {bridge_id}: the adapter failed on a typing indicator"),
        }
    }
    answer(count, false)
}

/// The latest message each room's bridge was told was read, on this node: (room, bridge) to its eventSeq.
#[derive(Default)]
struct Reads {
    sent: Mutex<HashMap<(String, String), i64>>,
}

/// The value of `user_id`'s preference `key`, trimmed; none when unset.
fn preference(facade: &EntityFacade, user_id: &str, key: &str) -> Result<Option<String>, LibError> {
    Ok(facade
        .find("moqui.security.UserPreference")?
        .eq("userId", Value::string(user_id))
        .eq("preferenceKey", Value::string(key))
        .disable_authz()
        .one()?
        .and_then(|row| text_of(&row, "preferenceValue"))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty()))
}

/// `send#BridgeRead` (chatRoomId, eventSeq: the user's read marker, userId: the reader): our read receipt of the room's
/// latest message from the network, to each outbound bridge of the room whose latest message the marker reached (none
/// while a newer one is unread: Sinch's receipt names no message and marks all of the person's read), when the reader
/// chose to send them ([`RCS_READ_PREFERENCE`] Y and [`READ_RECEIPTS_PREFERENCE`] not N). Once for each message on this node.
/// Out: `sent` (the bridges whose adapter was asked), `off` (true when the reader sends none).
fn send_bridge_read(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let room_id = param(parameters, "chatRoomId").unwrap_or_default();
    let user_id = param(parameters, "userId").unwrap_or_default();
    let marker = param(parameters, "eventSeq").and_then(|text| text.parse::<i64>().ok());
    let answer = |sent: i64, off: bool| {
        Ok(BTreeMap::from([
            ("sent".to_string(), Value::I64(sent)),
            ("off".to_string(), Value::Bool(off)),
        ]))
    };
    let (Some(marker), false, false) = (marker, room_id.is_empty(), user_id.is_empty()) else {
        return answer(0, false);
    };
    if preference(facade, &user_id, RCS_READ_PREFERENCE)?.as_deref() != Some("Y")
        || preference(facade, &user_id, READ_RECEIPTS_PREFERENCE)?.as_deref() == Some("N")
    {
        return answer(0, true);
    }
    let mappings = facade
        .find(MAPPING)?
        .eq("chatRoomId", Value::string(&room_id))
        .condition(Condition::is_null("thruDate"))
        .disable_authz()
        .list()?;
    let reads = factory.extension(|_| Reads::default());
    let mut count = 0;
    for mapping in mappings.values() {
        if text_of(mapping, "directionEnumId").as_deref() == Some("CrbIn") {
            continue;
        }
        let (Some(bridge_id), Some(external)) = (text_of(mapping, "chatBridgeId"), text_of(mapping, "externalRoomId"))
        else {
            continue;
        };
        // the latest message from the other side, only once the marker reached it: a network's receipt may name no
        // message and mark all of theirs read (Sinch's), so none goes while a newer one of theirs is unread, and one
        // that came after the marker was set waits for the next read
        let latest = match facade
            .find("moqui.chat.ChatEventExternal")?
            .eq("chatRoomId", Value::string(&room_id))
            .eq("chatBridgeId", Value::string(&bridge_id))
            .eq("externalRoomId", Value::string(&external))
            .eq("originEnumId", Value::string("CeoInbound"))
            .order_by("eventSeq", true)
            .limit(1)
            .disable_authz()
            .list()
        {
            Ok(rows) => rows.values().first().cloned(),
            Err(error) => {
                tracing::warn!(
                    "chat bridge {bridge_id}: the messages of room {room_id} were not read for a read receipt: {error}"
                );
                continue;
            }
        };
        let Some((seq, remote)) = latest.and_then(|row| {
            let seq = int_of(&row, "eventSeq")?;
            Some((seq, text_of(&row, "externalEventId")?))
        }) else {
            continue;
        };
        if seq > marker {
            continue;
        }
        {
            let mut sent = lock(&reads.sent);
            let key = (room_id.clone(), bridge_id.clone());
            if sent.get(&key).is_some_and(|done| *done >= seq) {
                continue;
            }
            if sent.len() >= READS_KEPT {
                sent.clear();
            }
            sent.insert(key, seq);
        }
        let row = match facade
            .find(BRIDGE)?
            .eq("chatBridgeId", Value::string(&bridge_id))
            .disable_authz()
            .one()
        {
            Ok(Some(row)) => row,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!("chat bridge {bridge_id} was not read for a read receipt: {error}");
                continue;
            }
        };
        if super::is_stopped(&factory, facade, &row) {
            continue;
        }
        let info = bridge_info(&row);
        let Some(adapter) = adapter_of(&factory, facade, &info) else {
            continue;
        };
        count += 1;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| adapter.read(&info, &external, &remote)));
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!("chat bridge {bridge_id}: the read receipt was not sent: {error}"),
            Err(_) => tracing::error!("chat bridge {bridge_id}: the adapter failed on a read receipt"),
        }
    }
    answer(count, false)
}

/// `clean#ProviderContent` (nowMillis: a test's clock): [`sweep_contents`] now. Out: `deleted`, `kept`.
fn clean_provider_content(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let now = param(parameters, "nowMillis")
        .and_then(|text| text.parse::<i64>().ok())
        .unwrap_or_else(now_millis);
    let (deleted, kept) = sweep_contents(&factory, facade, now);
    let as_value = |count: usize| Value::I64(i64::try_from(count).unwrap_or(i64::MAX));
    Ok(BTreeMap::from([
        ("deleted".to_string(), as_value(deleted)),
        ("kept".to_string(), as_value(kept)),
    ]))
}

/// A bridge and the adapter that serves it.
type Served = (BridgeInfo, Arc<dyn ChatBridgeAdapter>);

/// Take content `content_id` off delivery `delivery_id` before it is deleted: whether it was, which it is only while the
/// delivery names it, is not pending and no worker holds it. The row is read FOR UPDATE, as the delivery's claim is.
fn take_content(facade: &EntityFacade, delivery_id: &str, content_id: &str, now: i64) -> Result<bool, LibError> {
    force_new(facade, DELIVERY, || {
        let row = facade
            .find(DELIVERY)?
            .eq("chatBridgeDeliveryId", Value::string(delivery_id))
            .use_cache(false)
            .for_update(true)
            .disable_authz()
            .one()?;
        let Some(mut row) = row else { return Ok(false) };
        let is_held = row
            .get("leaseExpireDate")
            .and_then(crate::user::value_millis)
            .is_some_and(|until| until > now);
        if is_held
            || text_of(&row, "statusId").as_deref() == Some("CdsPending")
            || text_of(&row, "providerContentId").as_deref() != Some(content_id)
        {
            return Ok(false);
        }
        row.set("providerContentId", Value::Null);
        row.set("providerContentTries", Value::Null);
        row.update(facade)?;
        Ok(true)
    })
}

/// Delete the provider's contents left on deliveries whose last attempt was before `now` less
/// [`CONTENT_SWEEP_AGE_MILLIS`], then each bridge's own contents of that age that no delivery names (see the module
/// notes). Each is on its own: one that fails is logged and kept, or let go after [`CONTENT_TRIES`]. Returns (deleted,
/// kept).
pub fn sweep_contents(factory: &ExecutionContextFactory, facade: &EntityFacade, now: i64) -> (usize, usize) {
    let before = now - CONTENT_SWEEP_AGE_MILLIS;
    let rows = facade.find(DELIVERY).and_then(|find| {
        find.condition(Condition::is_not_null("providerContentId"))
            .condition(Condition::not_equals("statusId", Value::string("CdsPending")))
            .condition(Condition::less("lastAttemptDate", stamp(before)))
            .condition(Condition::or(vec![
                Condition::is_null("leaseExpireDate"),
                Condition::less("leaseExpireDate", stamp(now)),
            ]))
            .order_by("lastAttemptDate", false)
            .limit(SWEEP_MAX)
            .disable_authz()
            .list()
    });
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => {
            tracing::error!("the chat bridges' provider contents were not read: {error}");
            return (0, 0);
        }
    };
    let mut bridges: HashMap<String, Option<Served>> = HashMap::new();
    let mut of_bridge = |id: &str| -> Option<Served> {
        bridges
            .entry(id.to_string())
            .or_insert_with(|| {
                facade
                    .find(BRIDGE)
                    .and_then(|find| find.eq("chatBridgeId", Value::string(id)).disable_authz().one())
                    .ok()
                    .flatten()
                    .map(|row| bridge_info(&row))
                    .and_then(|info| adapter_of(factory, facade, &info).map(|adapter| (info, adapter)))
            })
            .clone()
    };
    let (mut deleted, mut kept) = (0, 0);
    for row in rows.values() {
        let (Some(delivery_id), Some(bridge_id), Some(content_id)) = (
            text_of(row, "chatBridgeDeliveryId"),
            text_of(row, "chatBridgeId"),
            text_of(row, "providerContentId"),
        ) else {
            continue;
        };
        let tries = super::int_of(row, "providerContentTries").unwrap_or(0) + 1;
        match take_content(facade, &delivery_id, &content_id, now) {
            Ok(true) => {}
            // it goes again, or went, since the list was read
            Ok(false) => continue,
            Err(error) => {
                tracing::warn!("delivery {delivery_id}: its content {content_id} was not taken off it: {error}");
                kept += 1;
                continue;
            }
        }
        let result = match of_bridge(&bridge_id) {
            Some((info, adapter)) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                adapter.delete_content(&info, &content_id)
            }))
            .unwrap_or_else(|_| Err("the adapter failed".to_string())),
            None => Err("the bridge or its adapter is gone".to_string()),
        };
        match &result {
            Ok(()) => deleted += 1,
            Err(error) if tries >= CONTENT_TRIES => {
                tracing::error!(
                    "chat bridge {bridge_id}: content {content_id} of delivery {delivery_id} was not deleted in \
                     {tries} sweeps and is let go: {error}"
                );
                kept += 1;
            }
            Err(error) => {
                tracing::warn!("chat bridge {bridge_id}: content {content_id} was not deleted: {error}");
                kept += 1;
                // back on the delivery for the next sweep, unless it has one of its own by now
                let put_back = force_new(facade, DELIVERY, || {
                    facade
                        .find(DELIVERY)?
                        .eq("chatBridgeDeliveryId", Value::string(&delivery_id))
                        .condition(Condition::is_null("providerContentId"))
                        .disable_authz()
                        .update_all([
                            ("providerContentId".to_string(), Value::string(&content_id)),
                            ("providerContentTries".to_string(), Value::I64(tries)),
                        ])
                });
                if let Err(error) = put_back {
                    tracing::warn!("delivery {delivery_id}: its content {content_id} was not put back on it: {error}");
                }
            }
        }
    }
    // each bridge's own of that age that no delivery names
    let all = facade.find(BRIDGE).and_then(|find| {
        find.condition(Condition::or(vec![
            Condition::is_null("statusId"),
            Condition::not_equals("statusId", Value::string("CbsDisabled")),
        ]))
        .disable_authz()
        .list()
    });
    let all = match all {
        Ok(all) => all,
        Err(error) => {
            tracing::error!("the chat bridges were not read for their contents: {error}");
            return (deleted, kept);
        }
    };
    for row in all.values() {
        let info = bridge_info(row);
        let Some(adapter) = adapter_of(factory, facade, &info) else {
            continue;
        };
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| adapter.orphan_contents(&info, before)))
            .unwrap_or_else(|_| Err("the adapter failed".to_string()));
        let found = match found {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!(
                    "chat bridge {}: its contents were not listed: {error}",
                    info.chat_bridge_id
                );
                continue;
            }
        };
        for content_id in found {
            let named = facade
                .find(DELIVERY)
                .and_then(|find| {
                    find.eq("providerContentId", Value::string(&content_id))
                        .disable_authz()
                        .count()
                })
                .unwrap_or(1);
            if named > 0 {
                continue;
            }
            match adapter.delete_content(&info, &content_id) {
                Ok(()) => deleted += 1,
                Err(error) => {
                    kept += 1;
                    tracing::warn!(
                        "chat bridge {}: its content {content_id}, kept by no delivery, was not deleted: {error}",
                        info.chat_bridge_id
                    );
                }
            }
        }
    }
    (deleted, kept)
}
