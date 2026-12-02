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

//! The delivery preflight of a text, the same for every SMS adapter (see the [`super`] notes, **Out**): the mapping's
//! numbers, the group bound, a room's text member, `org.moqui.call.SmsServices.check#SmsSend` reserving a place in the
//! day's count for each recipient, and those places let go again when the text does not reach the provider. An adapter
//! that sends no HTTP request (`sms-jmp`, plans/JMP-Chat.md) runs it around its own send.

use std::collections::BTreeMap;

use moqui_core::service::chat_bridge::{BridgeInfo, DeliveryKind, DeliveryOutcome, DeliveryRequest};
use moqui_lib::object::{to_plain_string, Value};

use super::{failed, member_of, numbers_of, Settings};

/// Check a text for `bridge` and hand it to `send` with our number and the outside numbers; its places in the day's
/// count go back when the outcome is `Failed`, `Retry` or `Wait`. `name` is the provider's in messages, `group_max`
/// the most outside numbers of a group text it carries (0 for none), and `settings` the bridge's, whose limits shape a
/// room's text member's message ([`member_request`]).
pub(crate) fn deliver_checked(
    bridge: &BridgeInfo,
    request: &DeliveryRequest,
    name: &str,
    group_max: usize,
    settings: &Settings,
    send: impl FnOnce(&DeliveryRequest, &str, &[String]) -> DeliveryOutcome,
) -> DeliveryOutcome {
    if request.kind != DeliveryKind::Message {
        return failed("bridgeUnsupported", "A text cannot be changed once sent");
    }
    let Some((ours, theirs)) = numbers_of(&request.external_room_id) else {
        return failed("badMapping", "The room's mapping is not a pair of numbers");
    };
    if theirs.len() > 1 {
        if group_max == 0 {
            return failed(
                "groupTextsNotSupported",
                format!("{name} does not carry group texts: this group's texts are not sent from this number"),
            );
        }
        if theirs.len() > group_max {
            return failed(
                "tooManyNumbers",
                format!("A group text has at most {group_max} other numbers"),
            );
        }
    }
    // a direct send (send#BridgeDirect) has no room: its caller checked it and holds its place in the day's count
    let in_room = !request.chat_room_id.is_empty();
    // the day's counts this send holds (check#SmsSend reserve, one a recipient), let go when it does not reach the
    // provider
    let mut reserved: Vec<BTreeMap<String, Value>> = Vec::new();
    // a room's text member (plans/archive/Comms-Messaging.md §18.3 phase 18): the room sends, whoever wrote, checked in room
    // mode (the number carries room texts, the pair, the room's and all users' day), and the text names its sender
    let member = in_room && member_of(&request.external_room_id).is_some();
    let shaped;
    let request = if member {
        if request.kind != DeliveryKind::Message {
            return failed("bridgeUnsupported", "A text member gets messages only");
        }
        let parameters = BTreeMap::from([
            ("fromNumber".to_string(), Value::string(&ours)),
            ("toNumber".to_string(), Value::string(&theirs[0])),
            ("chatRoomId".to_string(), Value::string(&request.chat_room_id)),
            ("reserve".to_string(), Value::Bool(true)),
        ]);
        match crate::call("org.moqui.call.SmsServices.check#SmsSend", parameters) {
            Ok(out) if out.get("allowed") == Some(&Value::Bool(true)) => reserved.push(BTreeMap::from([
                ("chatRoomId".to_string(), Value::string(&request.chat_room_id)),
                ("fromNumber".to_string(), Value::string(&ours)),
                // the adder's day it counted on too
                (
                    "userId".to_string(),
                    out.get("counterUserId").cloned().unwrap_or(Value::Null),
                ),
                (
                    "counterDay".to_string(),
                    out.get("counterDay").cloned().unwrap_or(Value::Null),
                ),
            ])),
            Ok(out) => {
                let text = |key: &str| out.get(key).map(to_plain_string).unwrap_or_default();
                return failed(&text("reasonCode"), text("message"));
            }
            Err(error) => {
                return DeliveryOutcome::Retry {
                    error: format!("The send could not be checked: {error}"),
                    not_connected: false,
                }
            }
        }
        shaped = member_request(
            request,
            settings.max_text_length,
            settings.max_media_count,
            settings.max_media_bytes,
        );
        &shaped
    } else {
        request
    };
    if in_room && !member {
        // a text in a room goes from a user granted our number, never as the system
        let Some(user) = request.sender_user_id.as_deref().filter(|user| !user.is_empty()) else {
            return failed("numberNotGranted", "A text goes from a user granted the number");
        };
        // each number a group text goes to is checked as a text to it would be, and counts as one: the carrier
        // bills a group MMS for each recipient, so the day's limits count each
        for to in &theirs {
            let parameters = BTreeMap::from([
                ("fromNumber".to_string(), Value::string(&ours)),
                ("toNumber".to_string(), Value::string(to)),
                ("userId".to_string(), Value::string(user)),
                ("reserve".to_string(), Value::Bool(true)),
                // a pair room's text: refused while the number is a text member of a room on ours
                // (inRoomByText); a group text with them goes as ever, since its replies come to the group
                ("inRoom".to_string(), Value::Bool(theirs.len() == 1)),
            ]);
            let refusal = match crate::call("org.moqui.call.SmsServices.check#SmsSend", parameters) {
                Ok(out) if out.get("allowed") == Some(&Value::Bool(true)) => {
                    reserved.push(BTreeMap::from([
                        ("userId".to_string(), Value::string(user)),
                        (
                            "counterDay".to_string(),
                            out.get("counterDay").cloned().unwrap_or(Value::Null),
                        ),
                    ]));
                    None
                }
                Ok(out) => {
                    let text = |key: &str| out.get(key).map(to_plain_string).unwrap_or_default();
                    Some(failed(&text("reasonCode"), text("message")))
                }
                Err(error) => Some(DeliveryOutcome::Retry {
                    error: format!("The send could not be checked: {error}"),
                    not_connected: false,
                }),
            };
            if let Some(refusal) = refusal {
                release(bridge, std::mem::take(&mut reserved));
                return refusal;
            }
        }
    }
    let outcome = send(request, &ours, &theirs);
    // not sent (refused here or by the provider, or to be tried again): its place in the day's count goes back
    if matches!(
        outcome,
        DeliveryOutcome::Failed { .. } | DeliveryOutcome::Retry { .. } | DeliveryOutcome::Wait { .. }
    ) {
        release(bridge, reserved);
    }
    outcome
}

/// What a text member gets of a room's message: `<sender>: <text>` (the sender's name cut to 30 characters, the whole cut
/// to `max_text` characters, ending `…`), the photos, videos and sounds the bridge's MMS limits take, and a line for each
/// other file, which a text member could not open from a link. No rich cards: their text is the fallback.
pub fn member_request(request: &DeliveryRequest, max_text: usize, max_count: usize, max_bytes: i64) -> DeliveryRequest {
    let name: String = request
        .sender_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("?")
        .chars()
        .take(30)
        .collect();
    let mut lines: Vec<String> = Vec::new();
    let mut kept = Vec::new();
    let mut bytes = 0_i64;
    for file in &request.attachments {
        let media = file
            .content_type
            .as_deref()
            .is_some_and(|kind| kind.starts_with("image/") || kind.starts_with("video/") || kind.starts_with("audio/"));
        let size = file.file_size.unwrap_or(0);
        if media && kept.len() < max_count && bytes + size <= max_bytes {
            bytes += size;
            kept.push(file.clone());
        } else {
            lines.push(format!(
                "[{}: a file, not sent by text]",
                file.file_name.as_deref().unwrap_or("a file")
            ));
        }
    }
    let body = request.text.as_deref().map(str::trim).unwrap_or_default();
    let mut text = if body.is_empty() && !kept.is_empty() && lines.is_empty() {
        format!("{name}:")
    } else {
        let words = [body.to_string()]
            .into_iter()
            .chain(lines)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        format!("{name}: {words}")
    };
    if text.chars().count() > max_text.max(2) {
        text = text.chars().take(max_text.max(2) - 1).collect::<String>() + "…";
    }
    DeliveryRequest {
        text: Some(text),
        html: None,
        rich: None,
        attachments: kept,
        ..request.clone()
    }
}

/// A text that did not reach the provider: its places in the day's count (check#SmsSend reserve, one a recipient) go
/// back.
fn release(bridge: &BridgeInfo, reserved: Vec<BTreeMap<String, Value>>) {
    for parameters in reserved {
        if let Err(error) = crate::call("org.moqui.call.SmsServices.release#SmsSend", parameters) {
            tracing::warn!(
                "a text of bridge {} was not taken off the day's count: {error}",
                bridge.chat_bridge_id
            );
        }
    }
}
