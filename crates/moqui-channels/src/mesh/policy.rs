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

//! What goes out on a mesh mapping, and when (plans/archive/Chat-Mesh.md §4.4, CM4;
//! docs/interfaces/Chat-Mesh.md#airtime). A mapping's policy is generic (`ChatRoomBridge`: `filterEnumId`,
//! `digestMinutes`, `priorityEnumId`, kept for any bridge); only the mesh acts on it now.
//!
//! - **The filter** ([`Filter`]): all; mentions of someone this radio reaches (a user with a mesh address linked through
//!   it or following a room on it, or an outside person of this bridge); tagged, a message that starts with [`MARK`];
//!   none. A command's answer and a
//!   direct room's message always pass; a tagged message passes mentions too. What a filter keeps out goes into the
//!   mapping's digest when it has one, else is not sent.
//! - **The priority** ([`priority_of`]): a command's answer (the node's room, tag 0, or a message of the node's user),
//!   a direct room's message, a tagged message, the rest; a mapping's own priority raises its messages to it, never
//!   lowers them.
//! - **The budget** ([`super::budget`]): a delivery the radio's budget cannot take now waits (not counted as an
//!   attempt), or, on the lowest priority of a mapping with a digest, is counted into the digest instead, as is one of
//!   the rest that has waited [`STALE_MS`] (into an hourly digest where the mapping has none); while the radio's queue
//!   is over its cap, a delivery is dropped when nothing of a lower priority waits in the queue (Failed,
//!   `airtimeQueueFull`), so the heads of the lowest go first, each the oldest of its mapping.
//! - **Answers** (a command's, [`Priority::Command`]): within the command's ceiling and [`super::budget::ANSWERS_AN_HOUR`]
//!   to a key and from a room with the node; past them one busy line in its place, then nothing (Failed, `airtimeBusy`).
//! - **The digest** ([`send_digests`]): `3 new in Ops` (a follower's `1 3 new in Ops`), sent once its interval has
//!   passed since the first message it counts, when the budget has room for a tagged message. It counts as sent when
//!   the radio takes it: the session never waits for its acknowledgement. The count is kept by
//!   `ChatBridgeServices.add#DigestCount` and `take#DigestCount`, each in a transaction with the row locked.
//! - **The mark** is stripped before the message goes to the mesh; other networks get the text as written.

use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::service::chat_bridge::{BridgeInfo, DeliveryOutcome, DeliveryRequest};
use moqui_lib::object::{to_plain_string, Value};

use super::budget::{Answer, Hold, Meter, Priority};
use super::radio::{Radio, Session};
use super::{failed, now_millis, Target};

/// The mark a sender starts a message with to send it to the mesh under a `tagged` filter, and with a tagged
/// message's priority: `@mesh the gate is open`. Stripped before it goes.
pub const MARK: &str = "@mesh";
/// A `none` filter's digest interval when the mapping sets none.
pub const NONE_DIGEST_MINUTES: i64 = 60;
/// The reason code of a delivery dropped for the radio's queue cap.
pub const DROPPED: &str = "airtimeQueueFull";
/// The reason code of a command's answer not sent: the answers to its key or from its room are over their limit.
pub const BUSY: &str = "airtimeBusy";
/// How long one of the rest waits for the budget before it is folded into its mapping's digest.
pub const STALE_MS: i64 = 3_600_000;
/// The interval of a digest a mapping without one gets from the rest that waited too long.
pub const STALE_DIGEST_MINUTES: i64 = 60;
/// The node's user, whose messages are chat commands' answers (moqui-core's `chat_command::NODE_USER_ID`).
const NODE_USER: &str = "_NODE_";

const MAPPING: &str = "moqui.chat.ChatRoomBridge";
const DELIVERY: &str = "moqui.chat.ChatBridgeDelivery";

/// A mapping's filter (`ChatBridgeFilter`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Mentions,
    Tagged,
    None,
}

impl Filter {
    pub fn of_enum(enum_id: &str) -> Option<Filter> {
        match enum_id {
            "CrfAll" => Some(Filter::All),
            "CrfMentions" => Some(Filter::Mentions),
            "CrfTagged" => Some(Filter::Tagged),
            "CrfNone" => Some(Filter::None),
            _ => None,
        }
    }
}

/// A mapping's policy, as read for a delivery.
#[derive(Clone, Debug)]
pub struct Policy {
    pub chat_room_bridge_id: String,
    pub filter: Filter,
    /// 0: no digest.
    pub digest_minutes: i64,
    /// The mapping's own priority: its messages go at least at it.
    pub floor: Priority,
}

/// A digest's interval: the mapping's, else [`NONE_DIGEST_MINUTES`] for a `none` filter; 0 for none.
pub fn digest_minutes(filter: Filter, set: Option<i64>) -> i64 {
    match set.filter(|minutes| *minutes > 0) {
        Some(minutes) => minutes,
        None if filter == Filter::None => NONE_DIGEST_MINUTES,
        None => 0,
    }
}

/// The text without its leading [`MARK`] (any case, then a space, `:` or `,`, or the end), when it has one.
pub fn strip_mark(text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    let head = trimmed.get(..MARK.len())?;
    if !head.eq_ignore_ascii_case(MARK) {
        return None;
    }
    let rest = &trimmed[MARK.len()..];
    if !rest.is_empty() && !rest.starts_with(|c: char| c.is_whitespace() || c == ':' || c == ',') {
        return None;
    }
    Some(
        rest.trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == ',')
            .to_string(),
    )
}

/// What a delivery is, for its filter and priority.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kind {
    /// A chat command's answer.
    pub command: bool,
    /// A direct room's message.
    pub direct: bool,
    /// Its sender tagged it ([`MARK`]).
    pub tagged: bool,
}

/// A delivery's priority: what it is, raised to its mapping's floor.
pub fn priority_of(kind: Kind, floor: Priority) -> Priority {
    let own = if kind.command {
        Priority::Command
    } else if kind.direct {
        Priority::Direct
    } else if kind.tagged {
        Priority::Tagged
    } else {
        Priority::Rest
    };
    own.min(floor)
}

/// Whether a delivery passes its mapping's filter; `mentioned` is asked only for a `mentions` filter.
pub fn passes(filter: Filter, kind: Kind, mentioned: impl FnOnce() -> bool) -> bool {
    if kind.command || kind.direct {
        return true;
    }
    match filter {
        Filter::All => true,
        Filter::Tagged => kind.tagged,
        Filter::Mentions => kind.tagged || mentioned(),
        Filter::None => false,
    }
}

/// What becomes of a delivery the budget cannot take now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Short {
    /// Counted into the mapping's digest.
    Digest,
    /// Dropped: the queue is over its cap and nothing of a lower priority waits.
    Drop,
    /// Tried again after this many milliseconds.
    Wait(i64),
}

/// The state of the queue a short delivery is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Queue {
    /// More deliveries wait on the radio than its cap.
    pub over_cap: bool,
    /// One of a lower priority waits too.
    pub lower_waits: bool,
}

/// The rule for a delivery the budget cannot take for `wait` ms: one of the rest goes into its mapping's digest when the
/// mapping has one (`digest`) or it has waited too long (`stale`); else it waits, unless the queue is over its cap and
/// nothing lower waits.
pub fn when_short(priority: Priority, (digest, stale): (bool, bool), wait: i64, queue: Queue) -> Short {
    if priority == Priority::Rest && (digest || stale) {
        Short::Digest
    } else if queue.over_cap && !queue.lower_waits {
        Short::Drop
    } else {
        Short::Wait(wait)
    }
}

// ---- reading ----

fn text(row: &EntityValue, field: &str) -> Option<String> {
    row.get(field)
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn number(row: &EntityValue, field: &str) -> Option<i64> {
    text(row, field)
        .and_then(|text| text.parse::<f64>().ok())
        .map(|value| value as i64)
}

fn millis(row: &EntityValue, field: &str) -> Option<i64> {
    row.get(field).and_then(moqui_core::user::value_millis)
}

/// The active mapping a delivery goes on.
fn mapping_of(
    facade: &EntityFacade,
    bridge_id: &str,
    request: &DeliveryRequest,
) -> Result<Option<EntityValue>, moqui_lib::error::Error> {
    Ok(facade
        .find(MAPPING)?
        .eq("chatBridgeId", Value::string(bridge_id))
        .eq("externalRoomId", Value::string(&request.external_room_id))
        .eq("chatRoomId", Value::string(&request.chat_room_id))
        .condition(Condition::is_null("thruDate"))
        .disable_authz()
        .list()?
        .values()
        .first()
        .cloned())
}

fn policy_of(row: &EntityValue) -> Policy {
    let filter = text(row, "filterEnumId")
        .and_then(|id| Filter::of_enum(&id))
        .unwrap_or(Filter::All);
    Policy {
        chat_room_bridge_id: text(row, "chatRoomBridgeId").unwrap_or_default(),
        filter,
        digest_minutes: digest_minutes(filter, number(row, "digestMinutes")),
        floor: text(row, "priorityEnumId")
            .and_then(|id| Priority::of_enum(&id))
            .unwrap_or(Priority::Rest),
    }
}

fn is_direct_room(facade: &EntityFacade, room_id: &str) -> bool {
    facade
        .find("moqui.chat.ChatRoom")
        .and_then(|find| find.eq("chatRoomId", Value::string(room_id)).disable_authz().one())
        .ok()
        .flatten()
        .and_then(|room| text(&room, "roomTypeEnumId"))
        .as_deref()
        == Some("CrtDirect")
}

/// Whether user `user_id` has a mesh address this radio reaches: one linked through it, or one that follows a room on
/// it.
fn reached_by(facade: &EntityFacade, bridge: &BridgeInfo, user_id: &str) -> Result<bool, moqui_lib::error::Error> {
    let bridge_id = bridge.chat_bridge_id.as_str();
    // the addresses of the bridge's network
    let network = super::drivers::by_bridge_type(&bridge.type_enum_id)
        .unwrap_or(&super::drivers::meshcore::MESHCORE)
        .network_enum();
    let addresses = facade
        .find("moqui.chat.ChatAddress")?
        .eq("userId", Value::string(user_id))
        .eq("networkEnumId", Value::string(network))
        .condition(Condition::is_null("thruDate"))
        .disable_authz()
        .list()?;
    for address in addresses.values() {
        if text(address, "chatBridgeId").as_deref() == Some(bridge_id) {
            return Ok(true);
        }
        let Some(address_id) = text(address, "chatAddressId") else {
            continue;
        };
        let follows = facade
            .find("moqui.chat.MeshFollow")?
            .eq("chatBridgeId", Value::string(bridge_id))
            .eq("chatAddressId", Value::string(&address_id))
            .condition(Condition::is_null("thruDate"))
            .disable_authz()
            .count()?;
        if follows > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the message mentions someone this radio reaches: a user with a mesh address it reaches ([`reached_by`]), or
/// an outside person of this bridge (a channel's sender, a radio added to a room). A failed read is no mention.
fn mentions_reached(facade: &EntityFacade, bridge: &BridgeInfo, request: &DeliveryRequest) -> bool {
    let bridge_id = bridge.chat_bridge_id.as_str();
    let read = || -> Result<bool, moqui_lib::error::Error> {
        let mentions = facade
            .find("moqui.chat.ChatEventMention")?
            .eq("chatRoomId", Value::string(&request.chat_room_id))
            .eq("eventSeq", Value::I64(request.event_seq))
            .disable_authz()
            .list()?;
        for mention in mentions.values() {
            if let Some(user_id) = text(mention, "userId") {
                if reached_by(facade, bridge, &user_id)? {
                    return Ok(true);
                }
                continue;
            }
            let Some(actor_id) = text(mention, "chatActorId") else {
                continue;
            };
            let external = facade
                .find("moqui.chat.ChatActor")?
                .eq("chatActorId", Value::string(&actor_id))
                .disable_authz()
                .one()?
                .and_then(|actor| text(&actor, "chatExternalUserId"));
            let Some(external) = external else { continue };
            let here = facade
                .find("moqui.chat.ChatExternalUser")?
                .eq("chatExternalUserId", Value::string(&external))
                .eq("chatBridgeId", Value::string(bridge_id))
                .disable_authz()
                .count()?;
            if here > 0 {
                return Ok(true);
            }
        }
        Ok(false)
    };
    read().unwrap_or_else(|error| {
        tracing::warn!("Mesh bridge {bridge_id}: a message's mentions were not read: {error}");
        false
    })
}

/// A delivery as its policy reads it: the request to send (its [`MARK`] stripped), its priority and its mapping's
/// policy; or what came of it already (kept out by the filter).
pub(crate) enum Classified {
    Send {
        request: Box<DeliveryRequest>,
        priority: Priority,
        policy: Option<Policy>,
    },
    Done(DeliveryOutcome),
}

/// Reads a delivery's policy (`tag`: a follow's tag, 0 the node's room) at `at` (the meter's clock). With no context
/// or no mapping row it goes as the rest, unfiltered; one whose mapping could not be read waits, as its filter is not known.
pub(crate) fn classify(bridge: &BridgeInfo, request: &DeliveryRequest, tag: Option<i64>, at: i64) -> Classified {
    let stripped = request.text.as_deref().and_then(strip_mark);
    let mut kind = Kind {
        command: tag == Some(0) || request.sender_user_id.as_deref() == Some(NODE_USER),
        direct: false,
        tagged: stripped.is_some(),
    };
    let request = match stripped {
        Some(text) => DeliveryRequest {
            text: Some(text),
            html: None,
            ..request.clone()
        },
        None => request.clone(),
    };
    let Some(facade) = super::facade() else {
        return Classified::Send {
            priority: priority_of(kind, Priority::Rest),
            request: Box::new(request),
            policy: None,
        };
    };
    kind.direct = !kind.command && is_direct_room(&facade, &request.chat_room_id);
    let policy = match mapping_of(&facade, &bridge.chat_bridge_id, &request) {
        Ok(row) => row.as_ref().map(policy_of),
        Err(error) => {
            tracing::warn!(
                "Mesh bridge {}: a mapping's policy was not read, its message waits: {error}",
                bridge.chat_bridge_id
            );
            return Classified::Done(DeliveryOutcome::Wait {
                error: "The room's filter for the radio could not be read".to_string(),
                retry_after_ms: 15_000,
            });
        }
    };
    let priority = priority_of(kind, policy.as_ref().map_or(Priority::Rest, |policy| policy.floor));
    if let Some(policy) = &policy {
        let filter = policy.filter;
        if !passes(filter, kind, || mentions_reached(&facade, bridge, &request)) {
            let id = &request.chat_bridge_delivery_id;
            if policy.digest_minutes > 0 {
                count_digest(&policy.chat_room_bridge_id, at);
                return Classified::Done(DeliveryOutcome::Accepted {
                    remote_event_id: format!("digest:{id}"),
                });
            }
            return Classified::Done(DeliveryOutcome::Accepted {
                remote_event_id: format!("filtered:{id}"),
            });
        }
    }
    Classified::Send {
        request: Box::new(request),
        priority,
        policy,
    }
}

/// What a delivery needs of the airtime: its parts', the busy line's in their place (a command's answer), and the key
/// it goes to (a follower's).
pub(crate) struct Need {
    pub ms: i64,
    pub busy_ms: i64,
    pub key: Option<String>,
}

/// Whether the radio's budget takes a delivery now; what goes holds its airtime until it is sent.
pub(crate) enum Admit<'a> {
    Go(Option<Hold<'a>>),
    /// A command's answer over its limit: the busy line goes in its place.
    Busy(Option<Hold<'a>>),
    /// Counted into its digest (Accepted), dropped (Failed, [`DROPPED`], [`BUSY`]) or held (Wait, not counted as an
    /// attempt).
    Out(DeliveryOutcome),
}

/// Whether the radio's budget takes a delivery of `need` now, at `priority`, on its mapping's `policy`.
pub(crate) fn admit<'a>(
    meter: &'a Meter,
    bridge: &BridgeInfo,
    request: &DeliveryRequest,
    (priority, policy): (Priority, Option<&Policy>),
    need: &Need,
) -> Admit<'a> {
    let at = meter.now();
    let id = &request.chat_bridge_delivery_id;
    let facade = super::facade();
    if let Some(facade) = &facade {
        note_priority(facade, id, priority);
    }
    if meter.budget().blocked() {
        // kept until the radio is on a channel it may send on; the Mesh section says why
        return Admit::Out(DeliveryOutcome::Wait {
            error: "The radio's channel touches a band where it may not send".to_string(),
            retry_after_ms: 10 * 60_000,
        });
    }
    if priority == Priority::Command {
        let mut names = vec![format!("room:{}", request.chat_room_id)];
        names.extend(need.key.as_ref().map(|key| format!("key:{key}")));
        let (answer, hold) = meter.answer(&names, at, need.ms, need.busy_ms);
        return match answer {
            Answer::Send => Admit::Go(hold),
            Answer::Busy => Admit::Busy(hold),
            Answer::Drop => Admit::Out(failed(
                BUSY,
                "Not sent: the node's answers to this radio are over their limit or the radio's airtime",
            )),
        };
    }
    let wait = match meter.reserve(priority, at, need.ms) {
        Ok(hold) => return Admit::Go(Some(hold)),
        Err(wait) => wait,
    };
    meter.note_limited(at);
    let digest = policy.is_some_and(|policy| policy.digest_minutes > 0);
    // one of the rest that waited an hour goes into the digest, not to the back of the queue again
    let stale = priority == Priority::Rest
        && policy.is_some()
        && facade
            .as_ref()
            .and_then(|facade| created_at(facade, id))
            .is_some_and(|created| at - created >= STALE_MS);
    let mut queue = Queue::default();
    if let Some(facade) = &facade {
        let depth = queue_depth(facade, &bridge.chat_bridge_id).unwrap_or(0);
        queue.over_cap = depth > i64::from(meter.budget().queue_cap);
        queue.lower_waits = queue.over_cap && lower_waits(facade, &bridge.chat_bridge_id, id, priority);
    }
    match when_short(priority, (digest, stale), wait, queue) {
        Short::Digest => {
            if let Some(policy) = policy {
                count_digest(&policy.chat_room_bridge_id, at);
            }
            Admit::Out(DeliveryOutcome::Accepted {
                remote_event_id: format!("digest:{id}"),
            })
        }
        Short::Drop => {
            meter.note_dropped(at);
            Admit::Out(failed(
                DROPPED,
                "Dropped: the radio's airtime was short and its queue over its cap",
            ))
        }
        Short::Wait(wait) => Admit::Out(DeliveryOutcome::Wait {
            error: "The radio's airtime budget is short: it goes when there is room".to_string(),
            retry_after_ms: wait,
        }),
    }
}

/// When delivery `delivery_id` was written.
fn created_at(facade: &EntityFacade, delivery_id: &str) -> Option<i64> {
    facade
        .find(DELIVERY)
        .and_then(|find| {
            find.eq("chatBridgeDeliveryId", Value::string(delivery_id))
                .disable_authz()
                .one()
        })
        .ok()
        .flatten()
        .and_then(|row| millis(&row, "createdDate"))
}

/// A delivery's priority kept on its row (`ChatBridgeDelivery.priorityEnumId`), so the queue's priorities are counted
/// in one query. A failure is logged.
fn note_priority(facade: &EntityFacade, delivery_id: &str, priority: Priority) {
    let result = facade.find(DELIVERY).and_then(|find| {
        find.eq("chatBridgeDeliveryId", Value::string(delivery_id))
            .disable_authz()
            .update_all(vec![("priorityEnumId".to_string(), Value::string(priority.enum_id()))])
    });
    if let Err(error) = result {
        tracing::warn!("Mesh delivery {delivery_id}: its priority was not kept: {error}");
    }
}

/// Whether a delivery other than `delivery_id` waits on the bridge at a lower priority than `priority`, or at one not
/// known yet (a row never tried, behind its mapping's first), counted in one query on the rows' kept priorities; a
/// failed read is none.
fn lower_waits(facade: &EntityFacade, bridge_id: &str, delivery_id: &str, priority: Priority) -> bool {
    // nothing is lower than the rest, and a row not tried yet is at best the rest too
    if priority == Priority::Rest {
        return false;
    }
    let lower: Vec<Value> = [Priority::Direct, Priority::Tagged, Priority::Rest]
        .into_iter()
        .filter(|other| *other > priority)
        .map(|other| Value::string(other.enum_id()))
        .collect();
    let mut unknown_or_lower = vec![Condition::is_null("priorityEnumId")];
    if !lower.is_empty() {
        unknown_or_lower.push(Condition::is_in("priorityEnumId", lower));
    }
    let count = facade.find(DELIVERY).and_then(|find| {
        find.eq("chatBridgeId", Value::string(bridge_id))
            .eq("statusId", Value::string("CdsPending"))
            .condition(Condition::not_equals(
                "chatBridgeDeliveryId",
                Value::string(delivery_id),
            ))
            .condition(Condition::or(unknown_or_lower))
            .disable_authz()
            .count()
    });
    match count {
        Ok(count) => count > 0,
        Err(error) => {
            tracing::warn!("Mesh bridge {bridge_id}: its queue was not read: {error}");
            false
        }
    }
}

/// The deliveries waiting on a bridge; none when they cannot be counted.
pub fn queue_depth(facade: &EntityFacade, bridge_id: &str) -> Option<i64> {
    let count = facade.find(DELIVERY).and_then(|find| {
        find.eq("chatBridgeId", Value::string(bridge_id))
            .eq("statusId", Value::string("CdsPending"))
            .disable_authz()
            .count()
    });
    match count {
        Ok(count) => Some(count),
        Err(error) => {
            tracing::warn!("Mesh bridge {bridge_id}: its queue was not counted: {error}");
            None
        }
    }
}

/// One more message in mapping `mapping_id`'s digest, the first of it at `at` (`add#DigestCount`, the row locked). A
/// failure is logged.
fn count_digest(mapping_id: &str, at: i64) {
    let result = crate::call(
        "org.moqui.chat.ChatBridgeServices.add#DigestCount",
        crate::groupme::parameters(&serde_json::json!({"chatRoomBridgeId": mapping_id, "atMillis": at})),
    );
    if let Err(error) = result {
        tracing::error!("Mesh mapping {mapping_id}: a message was not counted into its digest: {error}");
    }
}

// ---- the digests ----

/// The room's name for a digest line.
fn room_name(facade: &EntityFacade, room_id: &str) -> String {
    facade
        .find("moqui.chat.ChatRoom")
        .and_then(|find| find.eq("chatRoomId", Value::string(room_id)).disable_authz().one())
        .ok()
        .flatten()
        .and_then(|room| text(&room, "roomName"))
        .map_or_else(|| "the room".to_string(), |name| name.chars().take(30).collect())
}

/// Sends the digests of the session's bridge that are due, as far as the budget has room for them: each mapping with
/// messages counted whose interval has passed since the first. A digest that does not go stays counted for the next
/// time. The digests sent.
pub fn send_digests(session: &Session, facade: &EntityFacade) -> usize {
    let radio = &session.radio;
    if !radio.is_connected() {
        return 0;
    }
    let bridge_id = &session.row.chat_bridge_id;
    let rows = facade.find(MAPPING).and_then(|find| {
        find.eq("chatBridgeId", Value::string(bridge_id))
            .condition(Condition::is_null("thruDate"))
            .condition(Condition::greater("digestCount", Value::I64(0)))
            .disable_authz()
            .list()
    });
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!("Mesh bridge {bridge_id}: its digests were not read: {error}");
            return 0;
        }
    };
    let mut sent = 0;
    for row in rows.values() {
        let policy = policy_of(row);
        let count = number(row, "digestCount").unwrap_or(0);
        let at = radio.meter.now();
        // a mapping without a digest has one hourly for what waited too long
        let minutes = if policy.digest_minutes > 0 {
            policy.digest_minutes
        } else {
            STALE_DIGEST_MINUTES
        };
        let due = millis(row, "digestSinceDate").is_none_or(|since| since + minutes * 60_000 <= at);
        if count <= 0 || !due {
            continue;
        }
        let room_id = text(row, "chatRoomId").unwrap_or_default();
        let line = format!("{count} new in {}", room_name(facade, &room_id));
        let went = match Target::parse(&text(row, "externalRoomId").unwrap_or_default()) {
            Some(Target::Channel) => digest_to_channel(radio, row, &line, at),
            Some(Target::Follow(key)) => digest_to_follower(radio, bridge_id, &room_id, &key, &line, at),
            None => false,
        };
        if went {
            sent += 1;
            take_digest(&policy.chat_room_bridge_id, count, at);
        }
    }
    sent
}

fn digest_to_channel(radio: &Radio, row: &EntityValue, line: &str, at: i64) -> bool {
    let Some(room) = text(row, "externalRoomId").filter(|room| radio.slot_of(room).is_some()) else {
        return false;
    };
    let need = i64::try_from(radio.channel_airtime(line).as_millis()).unwrap_or(i64::MAX);
    let Ok(_hold) = radio.meter.reserve(Priority::Tagged, at, need) else {
        return false;
    };
    let sent_at = u32::try_from(now_millis() / 1000).unwrap_or(u32::MAX);
    match radio.send_to_room(&room, line, sent_at) {
        None => false,
        Some(Ok(())) => true,
        Some(Err(error)) => {
            tracing::info!("Mesh bridge {}: a digest did not go: {error}", radio.bridge_id);
            false
        }
    }
}

fn digest_to_follower(
    radio: &Radio,
    bridge_id: &str,
    room_id: &str,
    key: &moqui_mesh::NodeKey,
    line: &str,
    at: i64,
) -> bool {
    // the follow in force and not quiet, as a delivery checks it
    let checked = crate::call(
        "org.moqui.chat.MeshServices.check#FollowOut",
        crate::groupme::parameters(&serde_json::json!({"chatBridgeId": bridge_id,
            "externalKey": key.to_hex(), "chatRoomId": room_id})),
    );
    let Ok(checked) = checked else { return false };
    if checked
        .get("reasonCode")
        .map(to_plain_string)
        .is_some_and(|reason| !reason.is_empty())
    {
        return false;
    }
    let quiet = checked
        .get("quietUntil")
        .map(to_plain_string)
        .and_then(|until| until.parse::<i64>().ok())
        .is_some_and(|until| until > now_millis());
    if quiet {
        return false;
    }
    let tag = checked
        .get("tagNum")
        .map(to_plain_string)
        .and_then(|tag| tag.split('.').next().and_then(|whole| whole.parse::<i64>().ok()))
        .unwrap_or(0);
    let line = format!("{tag} {line}");
    let need = i64::try_from(radio.direct_airtime(&line).as_millis()).unwrap_or(i64::MAX);
    let Ok(_hold) = radio.meter.reserve(Priority::Tagged, at, need) else {
        return false;
    };
    // sent once the radio takes it: the session does not wait for an acknowledgement, nor send it again
    match radio.send_direct(key, &line, 0, std::time::Duration::ZERO) {
        Ok(_) => true,
        Err(error) => {
            tracing::info!("Mesh bridge {bridge_id}: a digest did not go: {error}");
            false
        }
    }
}

/// `count` of mapping `mapping_id`'s digest sent at `at` (`take#DigestCount`, the row locked): what came since stays
/// counted, from then.
fn take_digest(mapping_id: &str, count: i64, at: i64) {
    let result = crate::call(
        "org.moqui.chat.ChatBridgeServices.take#DigestCount",
        crate::groupme::parameters(
            &serde_json::json!({"chatRoomBridgeId": mapping_id, "digestCount": count, "atMillis": at}),
        ),
    );
    if let Err(error) = result {
        tracing::error!("Mesh mapping {mapping_id}: its digest was sent but not reset: {error}");
    }
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
