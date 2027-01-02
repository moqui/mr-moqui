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

//! The event worker of an SMS bridge, the same for every SMS adapter (see the [`super`] notes, **In**): a text that came
//! in to `SmsServices.receive#Sms`, a receipt to `ChatBridgeServices.note#DeliveryReceipt`, an opt-out or opt-in to
//! `SmsServices.note#SmsOptSignal`, a message's path to `ChatBridgeServices.note#DeliveryPath`. An adapter whose events
//! come other than by a provider's webhook (`sms-jmp`, plans/archive/JMP-Chat.md) runs [`work`] under [`with_mark`].

use std::collections::BTreeMap;

use moqui_core::service::chat_bridge::{BridgeInfo, WebhookResponse, WEBHOOK_MARK};
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};

use super::{Inbound, Keyword, OptSignal, Path, Receipt, Settings, SmsEvent};

/// Work an event of `bridge`, whose settings are `settings`: a text that came in goes where `handover` says
/// ([`Handover::Here`] for any adapter but an RCS one), and a final receipt's content (one the provider made for the
/// send) to `drop_content` with its remote event id. Run under [`with_mark`] by an adapter whose events come other than
/// by the core's webhook.
pub(crate) fn work(
    bridge: &BridgeInfo,
    settings: &Settings,
    event: SmsEvent,
    handover: impl FnOnce(&Inbound) -> Handover,
    drop_content: impl FnOnce(&str, &str),
) -> WebhookResponse {
    match event {
        SmsEvent::Inbound(text) => match handover(&text) {
            Handover::Here => received(bridge, settings, &text),
            // the RCS bridge's verified webhook speaks for the number's own bridge, for this one text
            Handover::To(target) => with_mark(&target.chat_bridge_id, || received(&target, settings, &text)),
            Handover::Left(reason) => {
                WebhookResponse::json(200, &json!({"outcome": "ignored", "reasonCode": reason, "message": ""}))
            }
            Handover::Unreadable => WebhookResponse::text(503, "the text was not taken; try again later"),
        },
        SmsEvent::Receipt(receipt) => {
            let (answer, content) = noted(bridge, &receipt);
            // the message is done: the content made for its send goes (best effort; the daily sweep has the rest)
            if let Some(content) = content {
                drop_content(&receipt.remote_event_id, &content);
            }
            answer
        }
        SmsEvent::OptSignal(signal) => opted(bridge, &signal),
        SmsEvent::Path { remote_event_id, path } => {
            let found = note_path(bridge, &[("remoteEventId", &remote_event_id)], path);
            WebhookResponse::json(200, &json!({"found": found, "path": path.as_str()}))
        }
        SmsEvent::Ignored(what) => WebhookResponse::json(200, &json!({"ignored": what})),
    }
}

/// Where a text an RCS bridge took goes ([`super::SmsAdapter`]'s hand-over).
#[derive(Debug)]
pub(crate) enum Handover {
    Here,
    /// To the room of its number on this bridge, an SMS bridge of the same provider and account.
    To(BridgeInfo),
    /// Left, with the reason code.
    Left(&'static str),
    /// The number's bridge could not be read now: tried again.
    Unreadable,
}

/// Run `work` with the context's webhook mark (`chat_bridge::WEBHOOK_MARK`, what `ingest#Event` takes a
/// transport-verified item by) set to `bridge_id`, and put back as it was after, also when `work` fails or panics.
pub(crate) fn with_mark<T>(bridge_id: &str, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<Value>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            let _ = moqui_core::context::ExecutionContext::with_current(|ec| match previous {
                Some(value) => {
                    ec.shared_map().insert(WEBHOOK_MARK.to_string(), value);
                }
                None => {
                    ec.shared_map().shift_remove(WEBHOOK_MARK);
                }
            });
        }
    }
    let previous = moqui_core::context::ExecutionContext::with_current(|ec| {
        ec.shared_map()
            .insert(WEBHOOK_MARK.to_string(), Value::string(bridge_id))
    })
    .flatten();
    let _restore = Restore(previous);
    work()
}

/// The reason codes of `ingest#Event` that refuse a text for what it is; any other failure is the server's own.
pub const REFUSALS: &[&str] = &[
    "unknownBridge",
    "badToken",
    "badTransaction",
    "batchTooLarge",
    "localIdentity",
];

/// A text that came in, to `SmsServices.receive#Sms` (the pair or group room, then `ingest#Event`, stored before this
/// answers).
pub(crate) fn received(bridge: &BridgeInfo, settings: &Settings, text: &Inbound) -> WebhookResponse {
    let message_id = &text.message_id;
    let media: Vec<Value> = text
        .media
        .iter()
        .map(|file| {
            moqui_lib::json::from_json(&json!({
                "url": file.url,
                "contentType": file.content_type,
                "maxBytes": settings.max_inbound_media_bytes,
            }))
        })
        .collect();
    let mut parameters = BTreeMap::from([
        ("chatBridgeId".to_string(), Value::string(&bridge.chat_bridge_id)),
        ("eventId".to_string(), Value::string(&text.event_id)),
        ("messageId".to_string(), Value::string(message_id)),
        ("ourNumber".to_string(), Value::string(&text.our_number)),
        ("theirNumber".to_string(), Value::string(&text.their_number)),
        ("mediaList".to_string(), Value::List(media)),
    ]);
    // a group text went to several numbers: every one of them, our number among them
    if text.recipients.len() > 1 {
        parameters.insert(
            "recipientList".to_string(),
            Value::List(text.recipients.iter().map(Value::string).collect()),
        );
    }
    if let Some(words) = &text.text {
        parameters.insert("text".to_string(), Value::string(words));
    }
    // an RCS message to the agent: the person's own number of the bridge, not the home number, is ours
    if text.to_agent {
        parameters.insert("toAgent".to_string(), Value::Bool(true));
    }
    if text.owner_echo {
        parameters.insert("ownerEcho".to_string(), Value::Bool(true));
    }
    if let Some(thread) = text.thread_id.as_deref().filter(|thread| !thread.is_empty()) {
        parameters.insert("externalThreadId".to_string(), Value::string(thread));
    }
    if let Some(at) = text.origin_millis {
        parameters.insert("originMillis".to_string(), Value::I64(at));
        if text.archived {
            parameters.insert("archived".to_string(), Value::Bool(true));
        }
    }
    // RCS: a place and a tapped suggestion, kept on the message (Sms.js makes a place with no words its text)
    let mut metadata = serde_json::Map::new();
    if let Some(place) = &text.location {
        metadata.insert(
            "location".to_string(),
            // the coordinates as text: a JSON number is a decimal in the service scripts
            json!({"latitude": place.latitude.to_string(), "longitude": place.longitude.to_string(), "label": place.label,
                "address": place.address}),
        );
    }
    if let Some(postback) = &text.postback {
        metadata.insert("postback".to_string(), Json::String(postback.clone()));
    }
    if !metadata.is_empty() {
        parameters.insert(
            "metadata".to_string(),
            moqui_lib::json::from_json(&Json::Object(metadata)),
        );
    }
    match crate::call("org.moqui.call.SmsServices.receive#Sms", parameters) {
        Ok(out) => {
            let field = |key: &str| out.get(key).map(to_plain_string).unwrap_or_default();
            let outcome = field("outcome");
            if outcome == "failed" {
                let reason = field("reasonCode");
                tracing::error!(
                    "SMS bridge {}: text {message_id} was not taken: {reason}",
                    bridge.chat_bridge_id
                );
                // refused for what it is: another try changes nothing; anything else is the server's own
                return if REFUSALS.contains(&reason.as_str()) {
                    WebhookResponse::text(422, &format!("the text was refused: {reason}"))
                } else {
                    WebhookResponse::text(503, "the text was not taken; try again later")
                };
            }
            if outcome == "ignored" {
                tracing::warn!(
                    "SMS bridge {}: a text to {} was left: {}",
                    bridge.chat_bridge_id,
                    text.our_number,
                    field("reasonCode")
                );
            }
            WebhookResponse::json(
                200,
                &json!({"outcome": outcome, "reasonCode": field("reasonCode"), "message": field("message")}),
            )
        }
        Err(error) => {
            tracing::error!(
                "SMS bridge {}: text {message_id} was not taken: {error}",
                bridge.chat_bridge_id
            );
            WebhookResponse::text(503, "the text was not taken; try again later")
        }
    }
}

/// A delivery receipt, to `ChatBridgeServices.note#DeliveryReceipt`: the message's state at its recipient. A group
/// text's names the group's message (the delivery's remote id) and its one recipient. With the answer, the content made
/// for the send ([`keep_content`](super::keep_content)) when the receipt is final: its message is done with it.
pub(crate) fn noted(bridge: &BridgeInfo, receipt: &Receipt) -> (WebhookResponse, Option<String>) {
    let status = receipt.status.as_str();
    let mut parameters = BTreeMap::from([
        ("chatBridgeId".to_string(), Value::string(&bridge.chat_bridge_id)),
        ("remoteEventId".to_string(), Value::string(&receipt.remote_event_id)),
        ("status".to_string(), Value::string(status)),
    ]);
    if let Some(error) = &receipt.error {
        parameters.insert("error".to_string(), Value::string(error));
    }
    if let Some(number) = &receipt.recipient_number {
        parameters.insert("recipientNumber".to_string(), Value::string(number));
    }
    if let Some(own) = &receipt.other_remote_event_id {
        parameters.insert("otherRemoteEventId".to_string(), Value::string(own));
    }
    if let Some(room) = &receipt.external_room_id {
        parameters.insert("externalRoomId".to_string(), Value::string(room));
    }
    if let Some(stamp) = receipt
        .receipt_millis
        .and_then(|at| jiff::Timestamp::from_millisecond(at).ok())
    {
        parameters.insert("receiptDate".to_string(), Value::Timestamp(stamp));
    }
    match crate::call("org.moqui.chat.ChatBridgeServices.note#DeliveryReceipt", parameters) {
        Ok(out) => {
            if let Some(path) = receipt.path {
                note_path(bridge, &[("remoteEventId", &receipt.remote_event_id)], path);
            }
            if let Some(signal) = &receipt.opt_signal {
                let answer = opted(bridge, signal);
                if !(200..300).contains(&answer.status) {
                    return (answer, None);
                }
            }
            let content = out
                .get("providerContentId")
                .map(to_plain_string)
                .filter(|content| !content.is_empty());
            (
                WebhookResponse::json(
                    200,
                    &json!({"found": out.get("found") == Some(&Value::Bool(true)), "status": status}),
                ),
                content,
            )
        }
        Err(error) => {
            tracing::error!(
                "SMS bridge {}: the receipt of {} was not kept: {error}",
                bridge.chat_bridge_id,
                receipt.remote_event_id
            );
            (
                WebhookResponse::text(503, "the receipt was not kept; try again later"),
                None,
            )
        }
    }
}

/// The way a sent message went, to `ChatBridgeServices.note#DeliveryPath` by `key` (its delivery's id, or its remote
/// id): whether a delivery was found. One not kept is logged and changes nothing else: the path is what the room shows,
/// never what the send or its receipt depends on.
pub(crate) fn note_path(bridge: &BridgeInfo, key: &[(&str, &str)], path: Path) -> bool {
    if key.is_empty() || key.iter().any(|(_, value)| value.is_empty()) {
        return false;
    }
    let mut parameters = BTreeMap::from([
        ("chatBridgeId".to_string(), Value::string(&bridge.chat_bridge_id)),
        ("path".to_string(), Value::string(path.as_str())),
    ]);
    for (name, value) in key {
        parameters.insert((*name).to_string(), Value::string(*value));
    }
    match crate::call("org.moqui.chat.ChatBridgeServices.note#DeliveryPath", parameters) {
        Ok(out) => out.get("found") == Some(&Value::Bool(true)),
        Err(error) => {
            tracing::warn!(
                "RCS bridge {}: the path {} of a message was not kept: {error}",
                bridge.chat_bridge_id,
                path.as_str()
            );
            false
        }
    }
}

/// An opt-out or opt-in the provider tells of, to `SmsServices.note#SmsOptSignal`: for a number of ours on this bridge
/// only, and once for its event.
pub(crate) fn opted(bridge: &BridgeInfo, signal: &OptSignal) -> WebhookResponse {
    let keyword = match signal.keyword {
        Keyword::Stop => "STOP",
        Keyword::Start => "START",
    };
    let parameters = BTreeMap::from([
        ("chatBridgeId".to_string(), Value::string(&bridge.chat_bridge_id)),
        ("eventId".to_string(), Value::string(&signal.event_id)),
        ("ourNumber".to_string(), Value::string(&signal.our_number)),
        ("theirNumber".to_string(), Value::string(&signal.their_number)),
        ("keyword".to_string(), Value::string(keyword)),
    ]);
    match crate::call("org.moqui.call.SmsServices.note#SmsOptSignal", parameters) {
        Ok(out) => {
            let field = |key: &str| out.get(key).map(to_plain_string).unwrap_or_default();
            WebhookResponse::json(
                200,
                &json!({"outcome": field("outcome"), "reasonCode": field("reasonCode"), "keyword": keyword}),
            )
        }
        Err(error) => {
            tracing::error!(
                "SMS bridge {}: a {keyword} of {} was not kept: {error}",
                bridge.chat_bridge_id,
                signal.their_number
            );
            WebhookResponse::text(503, "the opt-out was not kept; try again later")
        }
    }
}
