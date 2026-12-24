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

//! Remote chat members (docs/ai/Assist.md "Remote members"): an outside agent (a Claude Code routine, or any agent woken
//! by an https webhook) that is a room member of its own. Its `AgentDefinition` has a `chatUserId`, the member, and a
//! `remoteEndpointId`, where it is woken (`AgentRemoteEndpoint`); the member's `agentRef` is
//! `org.moqui.agent.RemoteAgentServices.deliver#ChatTurn`, so `send#Message` hands it each message of the room.
//!
//! [`deliver_chat_turn`] wakes it for the messages the chat agent of this server would answer ([`crate::chat`]): a
//! mention, any message of a direct room with it, and the sender's next message in a thread where it already had a
//! turn for them; never a message of an agent, never in an encrypted room, and not in a room with a member from outside
//! the organization nor for a sender without `AgentUse` (one line in the room says why, as the chat agent's does). It
//! records a turn (`AgentRemoteTurn`, its token kept as a hash) and posts the wake through the A2A push outbox
//! ([`crate::a2a::push::enqueue`]: the URL's checks, no redirect, internal addresses refused, retries), with the room,
//! the sender, the message, its thread and the MCP URL, and no history: the member reads the room with
//! `chat_get_timeline` as its chat user.
//!
//! Over MCP, as its chat user, the member answers with `chat_reply` ([`reply`]: the turn's token, at most
//! `mcp@turn-replies` posts, the last closing the turn), its own speech, so no approval; and a write it calls with the
//! turn's token in `_meta` (`org.moqui/turn`) asks for its approval as a card in the turn's room, which a person there
//! decides (`crate::mcp::tools`, [`crate::chat::room_approval`]); the member's own user never decides one.

use std::collections::BTreeMap;
use std::sync::Arc;

use base64::Engine;
use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use serde_json::{json, Value as Json};

use crate::chat::{self, RoomMessage};
use crate::run::{in_tx, now_millis, quietly, stamp};
use crate::{int_of, millis_of, text_of};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;

const AGENT: &str = "moqui.agent.AgentDefinition";
const ENDPOINT: &str = "moqui.agent.AgentRemoteEndpoint";
pub(crate) const TURN: &str = "moqui.agent.AgentRemoteTurn";
const ROOM: &str = "moqui.chat.ChatRoom";
const EVENT: &str = "moqui.chat.ChatEvent";
/// The conf element of the turn's settings.
const CONF: &str = "llm-facade/mcp";
/// The prefix of a turn's token, so a log or a scanner tells it apart.
const TOKEN_PREFIX: &str = "mrt_";
/// The longest reply text.
const REPLY_MAX_CHARS: usize = 20_000;
/// The longest message text a wake carries (a routine takes at most 65,536 characters in all).
const WAKE_TEXT_CHARS: usize = 8_000;
/// The Claude Code routine fire API's headers (the routine's own token goes as `Authorization: Bearer`).
const ROUTINE_HEADERS: [(&str, &str); 2] = [
    ("anthropic-version", "2023-06-01"),
    ("anthropic-beta", "experimental-cc-routine-2026-04-01"),
];

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, deliver_chat_turn)?;
    rust_service!(map, store_remote_endpoint)?;
    rust_service!(map, get_turn_rooms)?;
    Ok(())
}

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

fn param(parameters: &Parameters, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(|value| to_plain_string(value).trim().to_string())
        .filter(|text| !text.is_empty())
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
}

/// The turn's settings: its minutes and the replies it takes, read live.
fn turn_minutes(factory: &ExecutionContextFactory) -> i64 {
    factory.conf_number(CONF, "turn-minutes", 30_i64).clamp(1, 24 * 60)
}

fn turn_replies(factory: &ExecutionContextFactory) -> i64 {
    factory.conf_number(CONF, "turn-replies", 3_i64).clamp(1, 100)
}

/// How a remote member is woken (`AgentRemoteEndpoint.kindEnumId`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `ArekWebhook`: an A2A push shaped JSON body, the token as `X-A2A-Notification-Token`.
    Webhook,
    /// `ArekRoutine`: a Claude Code routine's fire URL, `{"text": ...}`, the token as its Bearer credential.
    Routine,
}

impl Kind {
    pub fn parse(enum_id: &str) -> Option<Self> {
        match enum_id {
            "ArekWebhook" => Some(Self::Webhook),
            "ArekRoutine" => Some(Self::Routine),
            _ => None,
        }
    }
}

/// What a wake tells the member: the turn and its token, the room, who wrote what, and where the MCP server is.
#[derive(Clone, Debug, Default)]
pub struct Wake {
    pub turn_id: String,
    pub token: String,
    pub expires_at: i64,
    pub replies: i64,
    pub room_id: String,
    pub room_name: String,
    pub direct: bool,
    pub event_seq: i64,
    pub thread_root: Option<i64>,
    pub sender_name: String,
    pub text: String,
    pub mcp_url: String,
}

/// The body a webhook gets: an A2A push (a `StreamResponse` with a `statusUpdate`, docs/ai/A2A.md "Push
/// notifications") of the turn as a task waiting for its answer, the message as the status's, and the rest under
/// `metadata["org.moqui/chatTurn"]`. Change the shape here, and in docs/ai/Assist.md "Remote members".
pub fn webhook_body(wake: &Wake) -> Json {
    let message = crate::a2a::types::message(
        &format!("chat-{}-{}", wake.room_id, wake.event_seq),
        &wake.room_id,
        &wake.turn_id,
        false,
        vec![crate::a2a::types::text_part(&wake.text)],
    );
    let status = crate::a2a::types::status("TASK_STATE_INPUT_REQUIRED", Some(message), Some(now_millis()));
    let mut update = crate::a2a::types::status_update(&wake.turn_id, &wake.room_id, status);
    update["statusUpdate"]["metadata"] = json!({"org.moqui/chatTurn": {
        "turn": wake.token, "turnId": wake.turn_id, "expiresAt": crate::a2a::types::rfc3339(wake.expires_at),
        "replies": wake.replies, "chatRoomId": wake.room_id, "roomName": wake.room_name, "direct": wake.direct,
        "eventSeq": wake.event_seq, "threadRootEventSeq": wake.thread_root, "senderName": wake.sender_name,
        "mcpUrl": wake.mcp_url}});
    update
}

/// The body a Claude Code routine gets: `{"text": ...}`, which the routine's run reads as its fire payload (untrusted
/// data its own saved prompt tells it how to use): the turn, the room, the message wrapped as untrusted, and the tools
/// to call. Change the shape here, and in docs/ai/Connect-Claude.md.
pub fn routine_body(wake: &Wake) -> Json {
    let thread = match wake.thread_root {
        Some(root) => format!(", in the thread of message {root}"),
        None => String::new(),
    };
    let read = match wake.thread_root {
        Some(root) => format!(
            "{{\"chatRoomId\": \"{}\", \"threadRootEventSeq\": {root}}}",
            wake.room_id
        ),
        None => format!("{{\"chatRoomId\": \"{}\"}}", wake.room_id),
    };
    // the room's and the sender's names are written by people: inside the untrusted block, on one line each
    let name = |text: &str| -> String {
        crate::prompt::one_line(text, 80)
            .chars()
            .filter(|ch| !matches!(ch, '"' | '<' | '>' | '`'))
            .collect()
    };
    let said = format!(
        "Room: {}\nFrom: {}\n\n{}",
        name(&wake.room_name),
        name(&wake.sender_name),
        wake.text
    );
    let text = format!(
        "Moqui chat turn {turn_id}.\n\
         Room chatRoomId {room_id}{direct}: message {seq}{thread}, for you:\n{message}\n\n\
         Turn token: {token} (until {expires}).\n\
         On the Moqui MCP server ({mcp}), read the room with chat_get_timeline {read} and answer with chat_reply \
         {{\"turn\": \"{token}\", \"text\": \"...\"}}: at most {replies} replies, and the last ends the turn. A tool \
         call that changes data, made with _meta {{\"org.moqui/turn\": \"{token}\"}}, waits for a person in the room to \
         approve its card: call it again with the requestState it answers.",
        turn_id = wake.turn_id,
        room_id = wake.room_id,
        direct = if wake.direct { ", a direct room" } else { "" },
        seq = wake.event_seq,
        message = crate::prompt::untrusted("chat", &said),
        token = wake.token,
        expires = crate::a2a::types::rfc3339(wake.expires_at),
        mcp = wake.mcp_url,
        replies = wake.replies,
    );
    json!({"text": text})
}

/// The hash a turn's token is kept and found by.
fn token_hash(token: &str) -> String {
    moqui_lib::sigv4::sha256_hex(token.trim().as_bytes())
}

fn new_token() -> Result<String, Error> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| Error::new(format!("random source failed: {error}")))?;
    Ok(format!(
        "{TOKEN_PREFIX}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    ))
}

/// The remote member a user is: the agent whose chat user it is, not disabled, and its remote endpoint, there and not
/// disabled.
///
/// # Errors
///
/// The rows cannot be read.
fn member_of(facade: &EntityFacade, user_id: &str) -> Result<Option<(EntityValue, EntityValue)>, Error> {
    let agents = facade
        .find(AGENT)?
        .eq("chatUserId", Value::string(user_id))
        .disable_authz()
        .list()?;
    for agent in agents.values() {
        if crate::flag_of(agent, "disabled") == Some(true) {
            continue;
        }
        let Some(endpoint_id) = text_of(agent, "remoteEndpointId") else {
            continue;
        };
        let endpoint = facade
            .find(ENDPOINT)?
            .eq("remoteEndpointId", Value::string(endpoint_id))
            .disable_authz()
            .one()?
            .filter(|row| crate::flag_of(row, "disabled") != Some(true));
        if let Some(endpoint) = endpoint {
            return Ok(Some((agent.clone(), endpoint)));
        }
    }
    Ok(None)
}

/// The agent of the remote member a user is ([`member_of`]): `None` for a user that is none, or whose agent or
/// endpoint is disabled, so its `chat_reply` and its turns stop with them.
///
/// # Errors
///
/// The rows cannot be read.
pub(crate) fn agent_of_member(facade: &EntityFacade, user_id: &str) -> Result<Option<String>, Error> {
    Ok(member_of(facade, user_id)?.and_then(|(agent, _)| text_of(&agent, "agentId")))
}

/// What a remote member's user may do over MCP beyond reading: `None` for a user who is no remote member, else whether
/// its agents' live endpoints allow writes (`AgentRemoteEndpoint.allowWrites`, off unless set): every one of them, when
/// more than one live agent has the user as its chat user; a member whose endpoint is disabled or removed asks for none.
/// Its writes then go through a card that a moderator of the room decides.
///
/// # Errors
///
/// The rows cannot be read.
pub fn member_writes(facade: &EntityFacade, user_id: &str) -> Result<Option<bool>, Error> {
    if !was_member(facade, user_id)? {
        return Ok(None);
    }
    let agents = facade
        .find(AGENT)?
        .eq("chatUserId", Value::string(user_id))
        .disable_authz()
        .list()?;
    let mut live = 0;
    for agent in agents.values() {
        let Some(endpoint_id) = text_of(agent, "remoteEndpointId") else {
            continue;
        };
        if crate::flag_of(agent, "disabled") == Some(true) {
            continue;
        }
        let endpoint = facade
            .find(ENDPOINT)?
            .eq("remoteEndpointId", Value::string(endpoint_id))
            .disable_authz()
            .one()?
            .filter(|row| crate::flag_of(row, "disabled") != Some(true));
        let Some(endpoint) = endpoint else {
            continue;
        };
        if crate::flag_of(&endpoint, "allowWrites") != Some(true) {
            return Ok(Some(false));
        }
        live += 1;
    }
    Ok(Some(live > 0))
}

/// A turn row as [`Turn`].
fn turn_of_row(row: &EntityValue) -> Turn {
    Turn {
        turn_id: text_of(row, "turnId").unwrap_or_default(),
        agent_id: text_of(row, "agentId").unwrap_or_default(),
        room_id: text_of(row, "chatRoomId").unwrap_or_default(),
        thread_root: int_of(row, "threadRootEventSeq"),
        replied: int_of(row, "repliedCount").unwrap_or(0),
        event_seq: int_of(row, "eventSeq").unwrap_or(0),
        sender: text_of(row, "senderUserId").unwrap_or_default(),
    }
}

/// The live turns (not expired, not closed) of agent `agent_id`, oldest first.
fn live_turns(facade: &EntityFacade, agent_id: &str) -> Result<Vec<Turn>, Error> {
    Ok(facade
        .find(TURN)?
        .eq("agentId", Value::string(agent_id))
        .condition(moqui_db::sql::Condition::is_null("closedDate"))
        .condition(moqui_db::sql::Condition::greater("expireDate", stamp(now_millis())))
        .order_by("createdDate", false)
        .order_by("turnId", false)
        .disable_authz()
        .list()?
        .values()
        .iter()
        .map(turn_of_row)
        .collect())
}

/// The live turns of the remote member `user_id` is, `None` when it is none ([`member_of`]): what an MCP call of it
/// with no turn token is bound to when there is one ([`crate::mcp::tools`]), and the rooms its chat reads keep to.
///
/// # Errors
///
/// The rows cannot be read.
pub fn member_live_turns(facade: &EntityFacade, user_id: &str) -> Result<Option<Vec<Turn>>, Error> {
    match agent_of_member(facade, user_id)? {
        Some(agent_id) => Ok(Some(live_turns(facade, &agent_id)?)),
        None => Ok(None),
    }
}

/// Whether `user_id` is, or was, a remote member's user: the chat user of an agent that names a remote endpoint (a
/// removed one stays named, disabled), or that had a turn, whether or not the agent or the endpoint is on now.
///
/// # Errors
///
/// The rows cannot be read.
pub(crate) fn was_member(facade: &EntityFacade, user_id: &str) -> Result<bool, Error> {
    let agents = facade
        .find(AGENT)?
        .eq("chatUserId", Value::string(user_id))
        .disable_authz()
        .list()?;
    for agent in agents.values() {
        if text_of(agent, "remoteEndpointId").is_some() {
            return Ok(true);
        }
        let agent_id = text_of(agent, "agentId").unwrap_or_default();
        if facade
            .find(TURN)?
            .eq("agentId", Value::string(agent_id))
            .disable_authz()
            .count()?
            > 0
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Close turn `turn_id` when it is open. Out whether this call closed it.
///
/// # Errors
///
/// The row cannot be written.
pub(crate) fn close_turn(facade: &EntityFacade, turn_id: &str) -> Result<bool, Error> {
    in_tx(facade, || {
        Ok(facade
            .find(TURN)?
            .eq("turnId", Value::string(turn_id))
            .condition(moqui_db::sql::Condition::is_null("closedDate"))
            .disable_authz()
            .update_all([("closedDate".to_string(), stamp(now_millis()))])?
            > 0)
    })
}

/// The wake of turn `turn_id` failed for good (its last try, its endpoint changed or off, never queued): the turn is
/// closed, so the next message for the member is a new turn, and one line in its thread says the member was not
/// reached, as the chat agent says why it does not act.
///
/// # Errors
///
/// The rows cannot be read or written.
pub(crate) fn wake_failed(facade: &EntityFacade, turn_id: &str) -> Result<(), Error> {
    if !close_turn(facade, turn_id)? {
        return Ok(());
    }
    let Some(turn) = facade
        .find(TURN)?
        .eq("turnId", Value::string(turn_id))
        .disable_authz()
        .one()?
    else {
        return Ok(());
    };
    let agent_user = facade
        .find(AGENT)?
        .eq("agentId", Value::string(text_of(&turn, "agentId").unwrap_or_default()))
        .disable_authz()
        .one()?
        .and_then(|agent| text_of(&agent, "chatUserId"));
    if let (Some(agent_user), Some(room_id)) = (agent_user, text_of(&turn, "chatRoomId")) {
        chat::post_line(
            &room_id,
            &agent_user,
            int_of(&turn, "threadRootEventSeq"),
            "I could not be reached, so I did not see that message. Ask again later, or ask someone here.",
        );
    }
    Ok(())
}

/// Turns whose wake check fails as if the database could not be read (the tests of a retry).
#[cfg(test)]
pub(crate) static FAILING_CHECKS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// `get#TurnRooms` (internal, for `ChatServices.find#AgentHiddenRooms`): whether the current user is a remote member
/// (`remoteMember`), and the rooms of its live turns (`chatRoomIdList`), the only rooms its chat reads answer for.
fn get_turn_rooms(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    let user_id = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    // a member whose agent or endpoint is off, or whose endpoint was removed, is still kept to its open turns' rooms:
    // it has none
    let member = !user_id.is_empty() && quietly(|| was_member(facade, &user_id))?;
    let turns = if member {
        quietly(|| member_live_turns(facade, &user_id))?.unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut rooms: Vec<String> = turns.iter().map(|turn| turn.room_id.clone()).collect();
    rooms.sort();
    rooms.dedup();
    Ok(BTreeMap::from([
        ("remoteMember".to_string(), Value::Bool(member)),
        (
            "chatRoomIdList".to_string(),
            Value::List(rooms.into_iter().map(Value::string).collect()),
        ),
    ]))
}

/// Whether a routine's fire that failed may be sent again. Claude Code's fire API has no idempotency key: a fire the API
/// got starts a session whether or not its answer comes back, so only a fire it never got (no connection) or one it
/// refused in a way that started nothing (429, 500, 503, as its reference has them for a retry) is sent again; a
/// timeout or a connection lost after the request went out is not, so one message never starts two sessions.
pub(crate) fn routine_may_retry(status: Option<u16>, never_sent: bool) -> bool {
    match status {
        Some(status) => matches!(status, 429 | 500 | 503),
        None => never_sent,
    }
}

/// Whether a wake waiting in the push outbox may still go ([`crate::a2a::push`] asks before each try), and then how its
/// member is woken: its turn is not closed or expired, and its agent's endpoint is there, not disabled, and still at
/// `url`. An admin who removes, disables or moves the endpoint stops the wakes it had. `None`: it may not go.
///
/// # Errors
///
/// The rows cannot be read: the wake is left for its next try, not failed.
pub(crate) fn wake_still_wanted(facade: &EntityFacade, turn_id: &str, url: &str) -> Result<Option<Kind>, Error> {
    #[cfg(test)]
    if moqui_lib::sync::lock(&FAILING_CHECKS).iter().any(|id| id == turn_id) {
        return Err(Error::new("the turn could not be read (a test)"));
    }
    let check = || -> Result<Option<Kind>, Error> {
        let Some(turn) = facade
            .find(TURN)?
            .eq("turnId", Value::string(turn_id))
            .disable_authz()
            .one()?
        else {
            return Ok(None);
        };
        if turn.get("closedDate").is_some_and(|value| !is_empty(value))
            || turn
                .get("expireDate")
                .and_then(millis_of)
                .is_none_or(|at| at <= now_millis())
        {
            return Ok(None);
        }
        let agent_id = text_of(&turn, "agentId").unwrap_or_default();
        let Some(agent) = facade
            .find(AGENT)?
            .eq("agentId", Value::string(&agent_id))
            .disable_authz()
            .one()?
        else {
            return Ok(None);
        };
        let Some(user_id) = text_of(&agent, "chatUserId") else {
            return Ok(None);
        };
        Ok(member_of(facade, &user_id)?.and_then(|(member, endpoint)| {
            (text_of(&member, "agentId").as_deref() == Some(agent_id.as_str())
                && text_of(&endpoint, "url").as_deref() == Some(url))
            .then(|| text_of(&endpoint, "kindEnumId").and_then(|kind| Kind::parse(&kind)))
            .flatten()
        }))
    };
    quietly(check)
}

/// `text` with every turn token in it replaced by `mrt_[redacted]`: a wake's stored body once it is delivered or
/// failed for good, so the outbox keeps no live token.
pub(crate) fn redact_tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(TOKEN_PREFIX) {
        out.push_str(&rest[..at]);
        let after = &rest[at + TOKEN_PREFIX.len()..];
        let length = after
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
            .unwrap_or(after.len());
        out.push_str(TOKEN_PREFIX);
        out.push_str(if length > 0 { "[redacted]" } else { "" });
        rest = &after[length..];
    }
    out.push_str(rest);
    out
}

/// Fail the wakes of agent `agent_id` still waiting in the push outbox, their stored bodies redacted (its endpoint was
/// changed or removed: they would go to what the admin left).
fn fail_pending_wakes(facade: &EntityFacade, agent_id: &str, why: &str) -> Result<usize, Error> {
    let turn_ids: Vec<Value> = facade
        .find(TURN)?
        .eq("agentId", Value::string(agent_id))
        .condition(moqui_db::sql::Condition::greater(
            "createdDate",
            stamp(now_millis() - 8 * 86_400_000),
        ))
        .select_field("turnId")
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| text_of(row, "turnId").map(Value::string))
        .collect();
    if turn_ids.is_empty() {
        return Ok(0);
    }
    let configs = facade
        .find("moqui.agent.AgentPushConfig")?
        .condition(moqui_db::sql::Condition::is_in("remoteTurnId", turn_ids))
        .select_field("pushConfigId")
        .select_field("remoteTurnId")
        .disable_authz()
        .list()?;
    let turn_of: std::collections::HashMap<String, String> = configs
        .values()
        .iter()
        .filter_map(|row| Some((text_of(row, "pushConfigId")?, text_of(row, "remoteTurnId")?)))
        .collect();
    let config_ids: Vec<Value> = turn_of.keys().map(Value::string).collect();
    if config_ids.is_empty() {
        return Ok(0);
    }
    let waiting = facade
        .find("moqui.agent.AgentPushDelivery")?
        .condition(moqui_db::sql::Condition::is_in("pushConfigId", config_ids))
        .condition(moqui_db::sql::Condition::is_null("deliveredDate"))
        .condition(moqui_db::sql::Condition::is_null("failedDate"))
        .disable_authz()
        .list()?;
    let mut failed = 0;
    for row in waiting.values() {
        let delivery_id = text_of(row, "agentPushDeliveryId").unwrap_or_default();
        failed += facade
            .find("moqui.agent.AgentPushDelivery")?
            .eq("agentPushDeliveryId", Value::string(&delivery_id))
            .condition(moqui_db::sql::Condition::is_null("deliveredDate"))
            .condition(moqui_db::sql::Condition::is_null("failedDate"))
            .disable_authz()
            .update_all([
                ("failedDate".to_string(), stamp(now_millis())),
                ("lastError".to_string(), Value::string(why)),
                (
                    "payloadJson".to_string(),
                    Value::string(redact_tokens(&text_of(row, "payloadJson").unwrap_or_default())),
                ),
            ])?;
        // a turn whose wake failed is closed: the next message for the member is a new turn
        if let Some(turn_id) = text_of(row, "pushConfigId").and_then(|id| turn_of.get(&id)) {
            wake_failed(facade, turn_id)?;
        }
    }
    Ok(usize::try_from(failed).unwrap_or(0))
}

/// What a message wakes: the member's agent and endpoint, the room, the message and its thread.
struct Prepared {
    agent_id: String,
    endpoint: EntityValue,
    sender: String,
    room_name: String,
    direct: bool,
    thread_root: Option<i64>,
    message: RoomMessage,
}

/// Whether message `seq` is for the remote member `agent_user_id`, by the chat agent's rules ([`crate::chat`]).
fn prepare(facade: &EntityFacade, room_id: &str, seq: i64, agent_user_id: &str) -> Result<Option<Prepared>, Error> {
    let Some(message) = chat::room_message(facade, room_id, seq)? else {
        return Ok(None);
    };
    if message.sender.is_empty() || message.sender == agent_user_id {
        return Ok(None);
    }
    if chat::member_role(facade, room_id, agent_user_id)?.as_deref() != Some("CmrAgent") {
        tracing::info!("chat user {agent_user_id} is no agent member of room {room_id}, so it is not woken");
        return Ok(None);
    }
    // agents never wake each other
    if chat::member_role(facade, room_id, &message.sender)?.as_deref() == Some("CmrAgent")
        || chat::is_agent_user(facade, &message.sender)?
    {
        return Ok(None);
    }
    let Some((agent, endpoint)) = member_of(facade, agent_user_id)? else {
        tracing::info!(
            "no agent with a remote endpoint that is on has chat user {agent_user_id}, so room {room_id} wakes none"
        );
        return Ok(None);
    };
    let agent_id = text_of(&agent, "agentId").unwrap_or_default();
    let Some(room) = facade
        .find(ROOM)?
        .eq("chatRoomId", Value::string(room_id))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    // the server has no text of an encrypted room, and an agent reads none
    if text_of(&room, "encrypted").as_deref() == Some("Y") {
        return Ok(None);
    }
    let direct = text_of(&room, "roomTypeEnumId").as_deref() == Some("CrtDirect");
    let thread_root = match (direct, message.thread_root) {
        (true, root) => root,
        (false, Some(root)) => Some(root),
        (false, None) => Some(seq),
    };
    let mentioned = message
        .content
        .get("mentions")
        .and_then(Json::as_array)
        .is_some_and(|mentions| mentions.iter().any(|id| id.as_str() == Some(agent_user_id)));
    // the sender's next message in a thread where the member had a turn for them
    let mut earlier = facade
        .find(TURN)?
        .eq("agentId", Value::string(&agent_id))
        .eq("chatRoomId", Value::string(room_id))
        .eq("senderUserId", Value::string(&message.sender));
    earlier = match thread_root {
        Some(root) => earlier.eq("threadRootEventSeq", Value::I64(root)),
        None => earlier.condition(moqui_db::sql::Condition::is_null("threadRootEventSeq")),
    };
    let earlier: Vec<EntityValue> = earlier.disable_authz().list()?.values().to_vec();
    let in_thread = !earlier.is_empty();
    if !mentioned && !direct && !in_thread {
        return Ok(None);
    }
    // one turn a message
    if facade
        .find(TURN)?
        .eq("agentId", Value::string(&agent_id))
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(seq))
        .disable_authz()
        .count()?
        > 0
    {
        return Ok(None);
    }
    if !chat::answerable(facade, room_id, seq, &message, agent_user_id, None)? {
        tracing::info!(
            "chat message {room_id}::{seq} is older than what agent {agent_id} may be woken for, so it is left"
        );
        return Ok(None);
    }
    Ok(Some(Prepared {
        agent_id,
        endpoint,
        sender: message.sender.clone(),
        room_name: text_of(&room, "roomName").unwrap_or_else(|| "a direct conversation".to_string()),
        direct,
        thread_root,
        message,
    }))
}

/// `deliver#ChatTurn`: the remote member `agentUserId` got message `eventSeq` of room `chatRoomId`: when the message is
/// for it, a turn and its wake at the member's endpoint. Out `turnId`, nothing when the message was not for it.
fn deliver_chat_turn(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (Some(room_id), Some(agent_user_id)) = (param(parameters, "chatRoomId"), param(parameters, "agentUserId"))
    else {
        add_error("deliver#ChatTurn needs chatRoomId and agentUserId");
        return Ok(BTreeMap::new());
    };
    let Some(seq) = param(parameters, "eventSeq").and_then(|text| text.parse::<i64>().ok()) else {
        add_error("deliver#ChatTurn needs the eventSeq of the message");
        return Ok(BTreeMap::new());
    };
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    if !crate::facade(&factory).enabled() {
        return Ok(BTreeMap::new());
    }
    let Some(prepared) = quietly(|| prepare(facade, &room_id, seq, &agent_user_id))? else {
        return Ok(BTreeMap::new());
    };
    let say = |text: &str| chat::post_line(&room_id, &agent_user_id, prepared.thread_root, text);
    if !crate::mcp::enabled(&factory) {
        tracing::error!(
            "remote agent {} was not woken in room {room_id}: it replies over the MCP server, which is off",
            prepared.agent_id
        );
        return Ok(BTreeMap::new());
    }
    if quietly(|| chat::through_bridge(facade, &room_id, seq))? {
        say(chat::THROUGH_BRIDGE);
        return Ok(BTreeMap::new());
    }
    let sender_name = chat::display_name(facade, &prepared.sender);
    // the turn is for the sender: they must be allowed to use the agents
    if !moqui_core::user::user_has_permission(&prepared.sender, "AgentUse").unwrap_or(false) {
        say(&format!(
            "{sender_name} may not use the agents here (the AgentUse permission), so I was not asked."
        ));
        return Ok(BTreeMap::new());
    }
    // nor is an outside agent handed a room an external user is in, as the chat agent acts in none
    match quietly(|| chat::external_members(facade, &room_id)) {
        Ok(false) => {}
        Ok(true) => {
            say("This room has members from outside the organization, so I do not act here.");
            return Ok(BTreeMap::new());
        }
        Err(error) => {
            tracing::error!("remote agent {agent_user_id} was not woken in room {room_id}: its members: {error}");
            return Ok(BTreeMap::new());
        }
    }
    let kind = text_of(&prepared.endpoint, "kindEnumId")
        .as_deref()
        .and_then(Kind::parse);
    let (Some(kind), Some(url)) = (kind, text_of(&prepared.endpoint, "url")) else {
        tracing::error!(
            "the remote endpoint of agent {} has no kind or URL, so it was not woken",
            prepared.agent_id
        );
        return Ok(BTreeMap::new());
    };
    let secret = match prepared.endpoint.secret_text("token") {
        Ok(secret) => secret,
        Err(error) => {
            tracing::error!("remote agent {} was not woken: {error}", prepared.agent_id);
            return Ok(BTreeMap::new());
        }
    };
    let token = new_token()?;
    let now = now_millis();
    let expires = now + turn_minutes(&factory) * 60_000;
    let made = quietly(|| {
        in_tx(facade, || {
            // under the agent's lock, so two first messages at once make one turn
            facade
                .find(AGENT)?
                .eq("agentId", Value::string(&prepared.agent_id))
                .for_update(true)
                .disable_authz()
                .one()?;
            // one turn a message
            if facade
                .find(TURN)?
                .eq("agentId", Value::string(&prepared.agent_id))
                .eq("chatRoomId", Value::string(&room_id))
                .eq("eventSeq", Value::I64(seq))
                .disable_authz()
                .count()?
                > 0
            {
                return Ok(None);
            }
            // a turn still open and unanswered for this sender and thread (its wake waiting or delivered, nothing
            // replied yet) takes this message too, kept on it: the member reads the room's newer messages itself. Once
            // it replied, or its wake failed (which closes it), the message is a new turn; an older open turn runs on
            // to its replies or its end, so the member can still post what it was working on
            let mut open = facade
                .find(TURN)?
                .eq("agentId", Value::string(&prepared.agent_id))
                .eq("chatRoomId", Value::string(&room_id))
                .eq("senderUserId", Value::string(&prepared.sender))
                .eq("repliedCount", Value::I64(0))
                .condition(moqui_db::sql::Condition::is_null("closedDate"))
                .condition(moqui_db::sql::Condition::greater("expireDate", stamp(now)));
            open = match prepared.thread_root {
                Some(root) => open.eq("threadRootEventSeq", Value::I64(root)),
                None => open.condition(moqui_db::sql::Condition::is_null("threadRootEventSeq")),
            };
            if let Some(mut unanswered) = open
                .order_by("createdDate", true)
                .limit(1)
                .disable_authz()
                .list()?
                .values()
                .first()
                .cloned()
            {
                let mut folded = text_of(&unanswered, "foldedEventSeqs").unwrap_or_default();
                if !folded.is_empty() {
                    folded.push(',');
                }
                folded.push_str(&seq.to_string());
                unanswered.set("foldedEventSeqs", Value::string(folded));
                unanswered.update(facade)?;
                tracing::info!(
                    "chat message {room_id}::{seq} goes to the unanswered turn {} of agent {}: no second wake",
                    text_of(&unanswered, "turnId").unwrap_or_default(),
                    prepared.agent_id
                );
                return Ok(None);
            }
            let mut row = facade.make_value(TURN)?;
            row.set_sequenced_id_primary(facade)?;
            for (field, value) in [
                ("agentId", Value::string(&prepared.agent_id)),
                ("chatRoomId", Value::string(&room_id)),
                ("eventSeq", Value::I64(seq)),
                (
                    "threadRootEventSeq",
                    prepared.thread_root.map_or(Value::Null, Value::I64),
                ),
                ("senderUserId", Value::string(&prepared.sender)),
                ("tokenHash", Value::string(token_hash(&token))),
                ("createdDate", stamp(now)),
                ("expireDate", stamp(expires)),
                ("repliedCount", Value::I64(0)),
            ] {
                row.set(field, value);
            }
            row.create(facade)?;
            Ok(text_of(&row, "turnId"))
        })
    })?;
    let Some(turn_id) = made else {
        return Ok(BTreeMap::new());
    };
    let mut text = prepared.message.body_text.trim().to_string();
    if text.is_empty() {
        text = "(a message with no text)".to_string();
    }
    if text.chars().count() > WAKE_TEXT_CHARS {
        text = format!("{}…", text.chars().take(WAKE_TEXT_CHARS).collect::<String>());
    }
    let wake = Wake {
        turn_id: turn_id.clone(),
        token,
        expires_at: expires,
        replies: turn_replies(&factory),
        room_id: room_id.clone(),
        room_name: prepared.room_name.clone(),
        direct: prepared.direct,
        event_seq: seq,
        thread_root: prepared.thread_root,
        sender_name,
        text,
        mcp_url: format!(
            "{}/mcp",
            crate::mcp::base_url(&factory, &crate::mcp::Origin::default()).trim_end_matches('/')
        ),
    };
    // the body and the headers by the endpoint's kind
    let payload = match kind {
        Kind::Webhook => webhook_body(&wake),
        Kind::Routine => routine_body(&wake),
    };
    let outgoing = match kind {
        Kind::Webhook => crate::a2a::push::Outgoing {
            url: &url,
            token: secret.as_deref(),
            authentication: None,
            headers: &[],
            payload: &payload,
            remote_turn_id: &turn_id,
        },
        Kind::Routine => crate::a2a::push::Outgoing {
            url: &url,
            token: None,
            authentication: secret.as_deref().map(|secret| ("Bearer", secret)),
            headers: &ROUTINE_HEADERS,
            payload: &payload,
            remote_turn_id: &turn_id,
        },
    };
    let config_id = match quietly(|| crate::a2a::push::enqueue(&factory, facade, &outgoing)) {
        Ok(config_id) => config_id,
        Err(error) => {
            tracing::error!(
                "remote agent {} was not woken for {room_id}::{seq}: {error}",
                prepared.agent_id
            );
            if let Err(error) = quietly(|| wake_failed(facade, &turn_id)) {
                tracing::error!("turn {turn_id}, whose wake was not queued, could not be closed: {error}");
            }
            return Ok(BTreeMap::new());
        }
    };
    // now, on this worker; a failure is retried by the push thread
    if let Err(error) = quietly(|| crate::a2a::push::send_now(&factory, facade, &config_id)) {
        tracing::error!("the wake of turn {turn_id} could not be sent now: {error}");
    }
    Ok(BTreeMap::from([("turnId".to_string(), Value::string(turn_id))]))
}

/// A live turn of a remote member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub turn_id: String,
    pub agent_id: String,
    pub room_id: String,
    pub thread_root: Option<i64>,
    pub replied: i64,
    /// The message that woke it, and its sender.
    pub event_seq: i64,
    pub sender: String,
}

/// The turn of `token` when `user_id` may act in it: not expired or closed, and `user_id` the chat user of its agent,
/// a remote member still. `Err` is the refusal, worded for the caller, the same for a token that is not one.
///
/// # Errors
///
/// Why the token does not open a turn of the caller's.
pub fn open_turn(facade: &EntityFacade, token: &str, user_id: &str) -> Result<Turn, String> {
    let refused = || "the turn is not one of yours, or it ended".to_string();
    let token = token.trim();
    if !token.starts_with(TOKEN_PREFIX) || token.len() > 200 {
        return Err(refused());
    }
    let row = quietly(|| {
        facade
            .find(TURN)?
            .eq("tokenHash", Value::string(token_hash(token)))
            .disable_authz()
            .one()
    })
    .map_err(|error| {
        tracing::error!("a remote member's turn could not be read: {error}");
        "the turn could not be read".to_string()
    })?
    .ok_or_else(refused)?;
    let agent_id = text_of(&row, "agentId").unwrap_or_default();
    let member = quietly(|| agent_of_member(facade, user_id)).ok().flatten();
    if member.as_deref() != Some(agent_id.as_str()) {
        return Err(refused());
    }
    if row.get("closedDate").is_some_and(|value| !is_empty(value)) {
        return Err(
            "the turn is closed: its replies were used, a newer turn of its thread took its place, or its wake failed"
                .to_string(),
        );
    }
    if row
        .get("expireDate")
        .and_then(millis_of)
        .is_none_or(|at| at <= now_millis())
    {
        return Err("the turn expired; you are woken again for the next message for you".to_string());
    }
    Ok(turn_of_row(&row))
}

/// `chat_reply`: post `text` as the caller, a remote member, in its turn's room (the turn's thread, or another thread
/// of the room by `threadRootEventSeq`), counted toward the turn's replies; the last closes the turn. Plain text,
/// escaped as `send#TextMessage` escapes it, which posts it (refusing an encrypted room and a room with outside
/// members). Out the text the caller reads.
///
/// # Errors
///
/// The refusal, worded for the caller: a turn that is not theirs or ended, no text, no replies left, a thread that is
/// not a message of the room, a post the room refused.
pub fn reply(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    user_id: &str,
    args: &Json,
) -> Result<String, String> {
    let token = args.get("turn").and_then(Json::as_str).unwrap_or_default();
    let text = args.get("text").and_then(Json::as_str).unwrap_or_default().trim();
    if text.is_empty() {
        return Err("chat_reply needs text".to_string());
    }
    if text.chars().count() > REPLY_MAX_CHARS {
        return Err(format!("a reply is at most {REPLY_MAX_CHARS} characters"));
    }
    let turn = open_turn(facade, token, user_id)?;
    let thread_root = match args.get("threadRootEventSeq") {
        None | Some(Json::Null) => turn.thread_root,
        Some(seq) => {
            let seq = seq
                .as_i64()
                .or_else(|| seq.as_str().and_then(|text| text.trim().parse().ok()))
                .ok_or("threadRootEventSeq is a message's eventSeq")?;
            let found = quietly(|| {
                facade
                    .find(EVENT)?
                    .eq("chatRoomId", Value::string(&turn.room_id))
                    .eq("eventSeq", Value::I64(seq))
                    .eq("eventTypeEnumId", Value::string("CetMessage"))
                    .disable_authz()
                    .count()
            })
            .unwrap_or(0);
            if found == 0 {
                return Err(format!("there is no message {seq} in the turn's room"));
            }
            Some(seq)
        }
    };
    // count it first, conditionally, so two replies at once take two of the turn's places
    let cap = turn_replies(factory);
    if turn.replied >= cap {
        return Err("the turn has no replies left".to_string());
    }
    let closes = turn.replied + 1 >= cap;
    let counted = quietly(|| {
        in_tx(facade, || {
            let mut fields = vec![("repliedCount".to_string(), Value::I64(turn.replied + 1))];
            if closes {
                fields.push(("closedDate".to_string(), stamp(now_millis())));
            }
            facade
                .find(TURN)?
                .eq("turnId", Value::string(&turn.turn_id))
                .eq("repliedCount", Value::I64(turn.replied))
                .condition(moqui_db::sql::Condition::is_null("closedDate"))
                .disable_authz()
                .update_all(fields)
        })
    })
    .map_err(|error| {
        tracing::error!("turn {} could not be counted: {error}", turn.turn_id);
        "the reply could not be counted".to_string()
    })?;
    if counted == 0 {
        // read again: closed meanwhile (its last reply, its wake failed), or another reply took this place
        let closed = quietly(|| {
            facade
                .find(TURN)?
                .eq("turnId", Value::string(&turn.turn_id))
                .disable_authz()
                .one()
        })
        .ok()
        .flatten()
        .is_some_and(|row| row.get("closedDate").is_some_and(|value| !is_empty(value)));
        return Err(if closed {
            "the turn is closed".to_string()
        } else {
            "another reply of the turn was posted meanwhile: call again".to_string()
        });
    }
    let posted = chat::chat_call(
        "send#TextMessage",
        &json!({"chatRoomId": turn.room_id, "text": text, "threadRootEventSeq": thread_root}),
    );
    match posted {
        Ok(out) => {
            let seq = out.get("eventSeq").map(to_plain_string).unwrap_or_default();
            let left = cap - turn.replied - 1;
            let mut answer = if left > 0 {
                format!("Posted as message {seq}. This turn takes {left} more replies.")
            } else {
                format!("Posted as message {seq}. That was the turn's last reply; it is closed.")
            };
            // what the sender wrote in the thread since the wake (messages folded into this turn among them)
            let newer = quietly(|| newer_from_sender(facade, &turn)).unwrap_or(0);
            if newer > 0 {
                answer.push_str(&format!(
                    " The sender wrote {newer} newer message{} in the thread since your wake: read {} with \
                     chat_get_timeline.",
                    if newer == 1 { "" } else { "s" },
                    if newer == 1 { "it" } else { "them" }
                ));
            }
            Ok(answer)
        }
        Err(error) => {
            if let Err(error) = quietly(|| give_back(facade, &turn, closes)) {
                tracing::error!("turn {} could not give back a reply's place: {error}", turn.turn_id);
            }
            Err(format!("the reply was not posted: {error}"))
        }
    }
}

/// Give back the place a reply took in `turn` (as it was read before the reply) when nothing was posted: the count
/// back only while it is still this reply's (`replied + 1`: a reply counted meanwhile keeps its own), and the turn
/// opened again only when this reply closed it and no newer turn of its sender's thread was made since. Out whether it
/// was given back.
///
/// # Errors
///
/// The rows cannot be read or written.
pub(crate) fn give_back(facade: &EntityFacade, turn: &Turn, closed_here: bool) -> Result<bool, Error> {
    in_tx(facade, || {
        let mut fields = vec![("repliedCount".to_string(), Value::I64(turn.replied))];
        if closed_here {
            let mut newer = facade
                .find(TURN)?
                .eq("agentId", Value::string(&turn.agent_id))
                .eq("chatRoomId", Value::string(&turn.room_id))
                .eq("senderUserId", Value::string(&turn.sender))
                .condition(moqui_db::sql::Condition::greater(
                    "eventSeq",
                    Value::I64(turn.event_seq),
                ));
            newer = match turn.thread_root {
                Some(root) => newer.eq("threadRootEventSeq", Value::I64(root)),
                None => newer.condition(moqui_db::sql::Condition::is_null("threadRootEventSeq")),
            };
            if newer.disable_authz().count()? == 0 {
                fields.push(("closedDate".to_string(), Value::Null));
            }
        }
        Ok(facade
            .find(TURN)?
            .eq("turnId", Value::string(&turn.turn_id))
            .eq("repliedCount", Value::I64(turn.replied + 1))
            .disable_authz()
            .update_all(fields)?
            > 0)
    })
}

/// The messages the sender of `turn` wrote in its thread (a direct room's timeline) after the message that woke it.
fn newer_from_sender(facade: &EntityFacade, turn: &Turn) -> Result<i64, Error> {
    let mut find = facade
        .find(EVENT)?
        .eq("chatRoomId", Value::string(&turn.room_id))
        .eq("senderUserId", Value::string(&turn.sender))
        .eq("eventTypeEnumId", Value::string("CetMessage"))
        .condition(moqui_db::sql::Condition::greater(
            "eventSeq",
            Value::I64(turn.event_seq),
        ));
    find = match turn.thread_root {
        Some(root) => find.eq("threadRootEventSeq", Value::I64(root)),
        None => find.condition(moqui_db::sql::Condition::is_null("threadRootEventSeq")),
    };
    find.disable_authz().count()
}

/// `store#AgentRemoteEndpoint` (AgentAdmin): make agent `agentId` a remote member, or change or end it. The endpoint
/// is the agent's (`remoteEndpointId`, a new one by the agent's id): `kindEnumId`, `url` (checked as an A2A push URL
/// is), `token` (set only when given, never returned; another URL clears a stored one not given again with it,
/// `tokenCleared`), `description` and `disabled`; a field left out keeps its value. `remove` Y disables the endpoint and
/// forgets its token, keeping it named by the agent so its user stays kept to its (no) open turns' rooms. A change of
/// the kind, URL, token or disabled, or a removal, fails the agent's wakes still waiting in the outbox. The agent must
/// have a chat user (`chatUserId`).
fn store_remote_endpoint(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        add_error("this needs the AgentAdmin permission");
        return Ok(BTreeMap::new());
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    let Some(agent_id) = param(parameters, "agentId") else {
        add_error("agentId is required");
        return Ok(BTreeMap::new());
    };
    let Some(mut agent) = facade
        .find(AGENT)?
        .eq("agentId", Value::string(&agent_id))
        .for_update(true)
        .one()?
    else {
        add_error(format!("there is no agent {agent_id}"));
        return Ok(BTreeMap::new());
    };
    let endpoint_id = text_of(&agent, "remoteEndpointId").unwrap_or_else(|| agent_id.clone());
    let existing = facade
        .find(ENDPOINT)?
        .eq("remoteEndpointId", Value::string(&endpoint_id))
        .for_update(true)
        .one()?;
    // removed: the endpoint stays named by the agent, disabled and with no token, so its user is still known as a
    // remote member's and its chat reads stay kept to open turns (it has none); revoke its login key or OAuth grant too
    if param(parameters, "remove").as_deref() == Some("Y") {
        if let Some(mut row) = existing {
            row.set("disabled", Value::string("Y"));
            row.set("token", Value::Null);
            row.update(facade)?;
        }
        fail_pending_wakes(facade, &agent_id, "the remote member's endpoint was removed")?;
        return Ok(BTreeMap::from([("agentId".to_string(), Value::string(&agent_id))]));
    }
    if text_of(&agent, "chatUserId").is_none() {
        add_error("a remote member is an agent's chat user: set the agent's Chat member (chatUserId) first");
        return Ok(BTreeMap::new());
    }
    let mut row = match existing.clone() {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(ENDPOINT)?;
            row.set("remoteEndpointId", Value::string(&endpoint_id));
            row
        }
    };
    for field in ["kindEnumId", "url", "description", "disabled", "allowWrites"] {
        if parameters.contains_key(field) {
            row.set(field, param(parameters, field).map_or(Value::Null, Value::string));
        }
    }
    if text_of(&row, "kindEnumId").as_deref().and_then(Kind::parse).is_none() {
        add_error("kindEnumId is ArekWebhook or ArekRoutine");
        return Ok(BTreeMap::new());
    }
    let Some(url) = text_of(&row, "url") else {
        add_error("url is required");
        return Ok(BTreeMap::new());
    };
    if let Err(error) = crate::a2a::push::check_url(&factory, &url) {
        add_error(format!("url: {}", error.message));
        return Ok(BTreeMap::new());
    }
    if text_of(&row, "allowWrites").is_some_and(|allow| allow != "Y" && allow != "N") {
        add_error("allowWrites is Y or N");
        return Ok(BTreeMap::new());
    }
    if let Some(disabled) = text_of(&row, "disabled") {
        if disabled != "Y" && disabled != "N" {
            add_error("disabled is Y or N");
            return Ok(BTreeMap::new());
        }
    }
    // any other URL keeps no stored token not given again with it: a token is for the endpoint it was made at
    let moved = existing
        .as_ref()
        .is_some_and(|stored| text_of(stored, "url").as_deref() != Some(url.as_str()));
    let mut cleared = false;
    match param(parameters, "token") {
        Some(token) => row.set("token", Value::string(token)),
        None if moved && text_of(&row, "token").is_some() => {
            row.set("token", Value::Null);
            cleared = true;
        }
        None => {}
    }
    if existing.is_some() {
        row.update(facade)?;
    } else {
        row.create(facade)?;
    }
    if text_of(&agent, "remoteEndpointId").as_deref() != Some(endpoint_id.as_str()) {
        agent.set("remoteEndpointId", Value::string(&endpoint_id));
        agent.update(facade)?;
    }
    // what waits was made for the endpoint as it was: a change of where or how it goes, or its disabling, fails it
    let changed = existing.as_ref().is_some_and(|stored| {
        ["kindEnumId", "url", "disabled"]
            .iter()
            .any(|field| text_of(stored, field) != text_of(&row, field))
            || param(parameters, "token")
                .is_some_and(|token| text_of(stored, "token").as_deref() != Some(token.as_str()))
            || cleared
    });
    if changed {
        fail_pending_wakes(facade, &agent_id, "the remote member's endpoint was changed")?;
    }
    Ok(BTreeMap::from([
        ("agentId".to_string(), Value::string(&agent_id)),
        ("endpointId".to_string(), Value::string(&endpoint_id)),
        ("tokenCleared".to_string(), Value::Bool(cleared)),
    ]))
}

#[cfg(test)]
#[path = "remote_member_tests.rs"]
mod tests;
