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

//! Chat agent members (plans/archive/LLM-A2A-Assist.md 4.13). An agent is a room member: its `AgentDefinition.chatUserId` is a
//! service user with role `CmrAgent` and the `agentRef` `org.moqui.agent.AgentServices.handle#ChatMessage`, so
//! `send#Message` hands it each message of the room through `deliver#AgentMessage`.
//!
//! [`handle_chat_message`] reads the message from the room (never from its parameters, so the sender is the one who
//! posted it), and answers a message that mentions the agent, any message of a direct room with it, and a sender's next
//! message in a thread where the agent already works for them. It maps `(chatRoomId, thread root, sender)` to a
//! conversation and starts a run of the agent **as the sender** on the chat surface (a sender without `AgentUse` gets a
//! short reply instead, and so does a message in a room an external user or a guarded account is in; nor does either
//! decide a card); the thread's earlier messages go with the first message, as untrusted text. Messages of other
//! agent members never start a run, so two agents do not talk to each other, nor does one that came through a bridge
//! ([`through_bridge`]). The message's pictures go with it ([`crate::chat_pictures`]).
//!
//! The run's events come back through the observer worker ([`observe`], [`crate::run::observe`]): while it works
//! the agent shows as typing every 3 seconds, with what it does as the status ("Using search…"); an approval or a
//! question is a card message (`content.assist`, `send#AssistCard`), changed in place as it is decided
//! (`update#AssistCard`, pushed as an update); the answer goes into the thread of the triggering message (in a direct
//! room, the timeline) as the agent, with the run named so a client shows "View run". Steps stay out of the room. An
//! MCP client's press on a presenter it directs (the `present` tool) has its approval card in the call's room as well,
//! posted by the presenter's chat user; nothing else of that run is, and only its requester decides it. A remote member's
//! write in its turn ([`crate::remote_member`]) has its card in the turn's room, posted by the member, and is decided
//! as a chat run's card; the member never decides it.
//!
//! Who decides a room's approval card (answered question 12): any human user who may post in the room, through the
//! card's button ([`decide_chat_card`], `chatAssistCard` in webroot.xml), with the decision rules of
//! [`crate::approval::Decider`] otherwise: only a browser session by its cookie with the session token, never a
//! header login, an agent's own context or internal code; an agent member, or the chat or run-as user of any agent,
//! never decides. A member who is not the requester approves only a write they may make themselves (the screen path or
//! the service for that member, SEC-AI-01); another system's tool or a change set only its requester approves. The
//! write still runs as the requester, and the approval keeps both (`userId`, `decidedByUserId`). Edit in screen (a hand-off to the deciding user's own page)
//! and a question's answer stay the requester's. This reconciles plan section 1 ("the approval card … appears in the
//! room for the sender only"): the card is a room message every member sees, which names the requester; it is the
//! decision that question 12 opens to the room.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use serde_json::{json, Value as Json};

use crate::approval::{self, ApprovalView, Channel, Decider, Decision, TargetKind};
use crate::prompt::Surface;
use crate::run::observe::RunEvents;
use crate::run::{self, quietly, RunRow, RunState};
use crate::tools::PauseKind;
use crate::{chat_pictures, int_of, text_of};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;
use moqui_core::service::chat_command::NODE_USER_ID;
use moqui_core::user::KeptFrom;

const CHAT: &str = "org.moqui.chat.ChatServices";
const EVENT: &str = "moqui.chat.ChatEvent";
const MEMBER: &str = "moqui.chat.ChatRoomMember";
const ROOM: &str = "moqui.chat.ChatRoom";
const AGENT: &str = "moqui.agent.AgentDefinition";

/// The agent's typing status is sent this often while it works.
const TYPING_EVERY: Duration = Duration::from_secs(3);
/// A run of `assist` in a user's room with the node says it is working after this long (plans/archive/Chat-Mesh.md
/// §4.5).
const WORKING_AFTER: Duration = Duration::from_secs(15);
/// The earlier messages of a thread the first message of a conversation takes, and their characters in all.
const THREAD_MESSAGES: usize = 10;
const THREAD_CHARS: usize = 2000;

/// Capabilities the tests add to the chat and trigger runs of an agent (their test tools): `(agentId, capability)`.
#[cfg(test)]
pub(crate) static TEST_CAPS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// The test capabilities of `agent_id`'s runs.
#[cfg(test)]
pub(crate) fn test_caps(agent_id: &str) -> Vec<String> {
    moqui_lib::sync::lock(&TEST_CAPS)
        .iter()
        .filter(|(agent, _)| agent == agent_id)
        .map(|(_, cap)| cap.clone())
        .collect()
}

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, handle_chat_message)?;
    rust_service!(map, decide_chat_card)?;
    rust_service!(map, decide_mesh_approval)?;
    Ok(())
}

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

fn param(parameters: &Parameters, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
}

fn factory() -> Option<Arc<ExecutionContextFactory>> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
}

fn out(entries: impl IntoIterator<Item = (&'static str, Value)>) -> BTreeMap<String, Value> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

/// Call a chat service with `parameters`; its error messages are taken back out and returned as the error.
pub(crate) fn chat_call(verb_noun: &str, parameters: &Json) -> Result<BTreeMap<String, Value>, Error> {
    let name = format!("{CHAT}.{verb_noun}");
    // /chatAssistCard runs outside an app screen. Check the authenticated decider's access
    // to the approval's room. The service still determines membership and moderation.
    let decider_access = verb_noun == "get#RoomAccess"
        && moqui_core::user::current_user_id()?.is_some_and(|id| parameters["userId"].as_str() == Some(id.as_str()));
    let parameters: BTreeMap<String, Value> = match moqui_lib::json::from_json(parameters) {
        Value::Map(map) => map.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    // Only the engine's posts and card updates act for the agent. A remote member's
    // send#TextMessage still needs its own grant.
    let options = moqui_core::service::call::CallOptions {
        disable_authz: (decider_access
            || matches!(
                verb_noun,
                "send#Message" | "signal#Typing" | "send#AssistCard" | "update#AssistCard"
            ))
            && ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false),
        ..Default::default()
    };
    let result = moqui_core::service::call::sync_with(&name, &parameters, &options);
    let errors: Vec<String> = mark
        .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
        .unwrap_or_default();
    match result {
        Err(error) => Err(Error::new(format!("{name}: {}", error.message()))),
        Ok(_) if !errors.is_empty() => Err(Error::new(format!("{name}: {}", errors.join("; ")))),
        Ok(results) => Ok(results),
    }
}

/// A room message as stored.
#[derive(Clone, Debug)]
pub(crate) struct RoomMessage {
    pub(crate) sender: String,
    pub(crate) body_text: String,
    pub(crate) content: Json,
    pub(crate) thread_root: Option<i64>,
    /// When it was sent, epoch milliseconds.
    pub(crate) sent: Option<i64>,
}

pub(crate) fn room_message(facade: &EntityFacade, room_id: &str, seq: i64) -> Result<Option<RoomMessage>, Error> {
    let Some(row) = facade
        .find(EVENT)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(seq))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    if text_of(&row, "eventTypeEnumId").as_deref() != Some("CetMessage") || text_of(&row, "redactedDate").is_some() {
        return Ok(None);
    }
    Ok(Some(RoomMessage {
        sender: text_of(&row, "senderUserId").unwrap_or_default(),
        body_text: text_of(&row, "bodyText").unwrap_or_default(),
        content: text_of(&row, "contentJson")
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| json!({})),
        thread_root: int_of(&row, "threadRootEventSeq"),
        sent: row.get("sentDate").and_then(crate::millis_of),
    }))
}

/// Whether message `seq` came in through a bridge (a mesh radio's line, posted as the user it is linked to): it starts
/// no agent, as only the network's word names its sender. `assist` from an unlocked admin session is the way to ask one
/// from a radio.
pub(crate) fn through_bridge(facade: &EntityFacade, room_id: &str, seq: i64) -> Result<bool, Error> {
    Ok(!facade
        .find("moqui.chat.ChatEventExternal")?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(seq))
        .eq("originEnumId", Value::string("CeoInbound"))
        .limit(1)
        .disable_authz()
        .list()?
        .is_empty())
}

/// What the room reads instead of an agent's answer to a message that came [`through_bridge`].
pub(crate) const THROUGH_BRIDGE: &str = "I do not act on a message that came by radio or from another network. \
    Write to me in Chat, or use assist from an unlocked admin session.";

/// A message older than this is answered only when it is its sender's newest in the room.
const STALE_MILLIS: i64 = 5 * 60_000;

/// Whether the agent may answer message `seq` now: not one sent before the agent joined the room or before the
/// conversation it would go on began, not one at or before the last message that conversation answered, and, when
/// older than a few minutes, only the sender's newest message of the room. So handing the agent an old message (its
/// entry point takes any) starts no fresh run on it.
pub(crate) fn answerable(
    facade: &EntityFacade,
    room_id: &str,
    seq: i64,
    message: &RoomMessage,
    agent_user_id: &str,
    conversation_id: Option<&str>,
) -> Result<bool, Error> {
    let Some(sent) = message.sent else {
        return Ok(false);
    };
    let joined = facade
        .find(MEMBER)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("userId", Value::string(agent_user_id))
        .disable_authz()
        .one()?
        .and_then(|row| row.get("joinedDate").and_then(crate::millis_of));
    if joined.is_some_and(|joined| sent < joined) {
        return Ok(false);
    }
    if let Some(conversation_id) = conversation_id {
        let conversation = facade
            .find(run::CONVERSATION)?
            .eq("conversationId", Value::string(conversation_id))
            .disable_authz()
            .one()?;
        if conversation
            .and_then(|row| row.get("createdDate").and_then(crate::millis_of))
            .is_some_and(|created| sent < created)
        {
            return Ok(false);
        }
        // the messages its runs answered: chat:<room>:<seq>:<agent user>
        let answered = facade
            .find(run::RUN)?
            .eq("conversationId", Value::string(conversation_id))
            .disable_authz()
            .list()?
            .values()
            .iter()
            .filter_map(|row| text_of(row, "clientRequestId"))
            .filter_map(|id| {
                let rest = id.strip_prefix(&format!("chat:{room_id}:"))?;
                let (answered, agent) = rest.split_once(':')?;
                (agent == agent_user_id).then(|| answered.parse::<i64>().ok()).flatten()
            })
            .max();
        if answered.is_some_and(|answered| seq <= answered) {
            return Ok(false);
        }
    }
    if run::now_millis() - sent > STALE_MILLIS {
        let newer = facade
            .find(EVENT)?
            .eq("chatRoomId", Value::string(room_id))
            .eq("senderUserId", Value::string(&message.sender))
            .eq("eventTypeEnumId", Value::string("CetMessage"))
            .condition(moqui_db::sql::Condition::greater("eventSeq", Value::I64(seq)))
            .disable_authz()
            .count()?;
        if newer > 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`answerable`] of message `seq` of the room as stored (for the tests).
#[cfg(test)]
pub(crate) fn may_answer(
    facade: &EntityFacade,
    room_id: &str,
    seq: i64,
    agent_user_id: &str,
    conversation_id: Option<&str>,
) -> Result<bool, Error> {
    match room_message(facade, room_id, seq)? {
        Some(message) => answerable(facade, room_id, seq, &message, agent_user_id, conversation_id),
        None => Ok(false),
    }
}

/// The role of a user's current membership of a room (`None` when not a member, or left a room that is not direct).
pub(crate) fn member_role(facade: &EntityFacade, room_id: &str, user_id: &str) -> Result<Option<String>, Error> {
    Ok(facade
        .find(MEMBER)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("userId", Value::string(user_id))
        .disable_authz()
        .one()?
        .filter(|row| text_of(row, "leftDate").is_none())
        .and_then(|row| text_of(&row, "roleEnumId")))
}

/// What an agent says where it does not act.
pub(crate) fn why_silent(why: KeptFrom) -> &'static str {
    match why {
        KeptFrom::Outside => "This room has members from outside the organization, so I do not act here.",
        KeptFrom::Guarded => "Someone in this room has an account without AI, so I do not act here.",
    }
}

/// Why agents keep out of the room, `None` when they need not ([`moqui_core::service::chat_rooms_without_agents`], the one
/// rule): people from outside the organization are in it or get what is said there, whom the agent's replies would reach, or a
/// guarded account is in it, whose words would reach the agent's model.
pub(crate) fn kept_from(facade: &EntityFacade, room_id: &str) -> Result<Option<KeptFrom>, Error> {
    Ok(moqui_core::service::chat_rooms_without_agents(facade, &[room_id.to_string()])?.remove(room_id))
}

/// Whether `user_id` is the chat user of an agent (a member of rooms, a remote member's MCP caller too): it never
/// decides an approval, not even of a run that is its own (a remote member's write).
///
/// # Errors
///
/// The rows cannot be read.
pub(crate) fn is_chat_user(facade: &EntityFacade, user_id: &str) -> Result<bool, Error> {
    Ok(facade
        .find(AGENT)?
        .eq("chatUserId", Value::string(user_id))
        .disable_authz()
        .count()?
        > 0)
}

/// Whether `user_id` is an agent: the chat or run-as user of an agent. A room's `CmrAgent` membership alone proves
/// nothing (only an agent's chat user may hold it, `add#Member` checks, but a row may predate that check).
pub(crate) fn is_agent_user(facade: &EntityFacade, user_id: &str) -> Result<bool, Error> {
    for field in ["chatUserId", "runAsUserId"] {
        if facade
            .find(AGENT)?
            .eq(field, Value::string(user_id))
            .disable_authz()
            .count()?
            > 0
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The agent whose chat member `agent_user_id` is, when it is not disabled.
fn agent_of_chat_user(facade: &EntityFacade, agent_user_id: &str) -> Result<Option<String>, Error> {
    Ok(facade
        .find(AGENT)?
        .eq("chatUserId", Value::string(agent_user_id))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter(|row| crate::flag_of(row, "disabled") != Some(true))
        .find_map(|row| text_of(row, "agentId")))
}

pub(crate) fn display_name(facade: &EntityFacade, user_id: &str) -> String {
    facade
        .find("moqui.security.UserAccount")
        .and_then(|find| find.eq("userId", Value::string(user_id)).disable_authz().one())
        .ok()
        .flatten()
        .and_then(|row| text_of(&row, "userFullName").or_else(|| text_of(&row, "username")))
        .unwrap_or_else(|| user_id.to_string())
}

/// The name of the chat room of a conversation, for the chat addendum's `${roomName}`; `None` for one of no room.
pub fn room_name(facade: &EntityFacade, conversation_id: &str) -> Option<String> {
    let room_id = quietly(|| {
        facade.find(run::CONVERSATION).and_then(|find| {
            find.eq("conversationId", Value::string(conversation_id))
                .disable_authz()
                .one()
        })
    })
    .ok()
    .flatten()
    .and_then(|row| text_of(&row, "chatRoomId"))?;
    let room = quietly(|| {
        facade
            .find(ROOM)
            .and_then(|find| find.eq("chatRoomId", Value::string(&room_id)).disable_authz().one())
    })
    .ok()
    .flatten()?;
    Some(text_of(&room, "roomName").unwrap_or_else(|| "a direct conversation".to_string()))
}

/// The earlier messages of a thread (its root and the replies before `before`), oldest first, as untrusted text with
/// each sender's name; the agent's own and disappearing ones are left out. Empty when there are none.
fn thread_context(
    facade: &EntityFacade,
    room_id: &str,
    root: i64,
    before: i64,
    agent_user_id: &str,
) -> Result<String, Error> {
    let rows = facade
        .find(EVENT)?
        .eq("chatRoomId", Value::string(room_id))
        .condition(moqui_db::sql::Condition::or(vec![
            moqui_db::sql::Condition::equals("eventSeq", Value::I64(root)),
            moqui_db::sql::Condition::equals("threadRootEventSeq", Value::I64(root)),
        ]))
        .condition(moqui_db::sql::Condition::less("eventSeq", Value::I64(before)))
        .eq("eventTypeEnumId", Value::string("CetMessage"))
        // a disappearing message is never handed to an agent (plans/archive/Comms-Messaging.md §18.3 phase 16)
        .condition(moqui_db::sql::Condition::is_null("expireDate"))
        .order_by("eventSeq", true)
        .limit(i64::try_from(THREAD_MESSAGES).unwrap_or(10))
        .disable_authz()
        .list()?;
    let mut lines: Vec<String> = Vec::new();
    let mut names: BTreeMap<String, Option<String>> = BTreeMap::new();
    for row in rows.values().iter().rev() {
        let sender = text_of(row, "senderUserId").unwrap_or_default();
        if sender == agent_user_id || text_of(row, "redactedDate").is_some() {
            continue;
        }
        let text = text_of(row, "bodyText").unwrap_or_default();
        if text.is_empty() {
            continue;
        }
        // an external actor of a chat bridge has no user: its name on its network
        let name = if sender.is_empty() {
            text_of(row, "senderActorId")
                .and_then(|actor| {
                    names
                        .entry(actor)
                        .or_insert_with_key(|actor| external_actor_name(facade, room_id, actor))
                        .clone()
                })
                .unwrap_or_else(|| "someone outside".to_string())
        } else {
            display_name(facade, &sender)
        };
        lines.push(format!("{name}: {text}"));
    }
    let mut joined = lines.join("\n");
    if joined.chars().count() > THREAD_CHARS {
        let skip = joined.chars().count() - THREAD_CHARS;
        joined = format!("…{}", joined.chars().skip(skip).collect::<String>());
    }
    Ok(joined)
}

/// The name of an external chat actor in a room: in a conversation with another XMPP server as its user named the contact,
/// else its display name (`ChatActor` to `ChatExternalUser`), or its id on its network.
fn external_actor_name(facade: &EntityFacade, room_id: &str, actor_id: &str) -> Option<String> {
    if let Some(name) = moqui_core::service::chat_contact_name(facade, room_id, actor_id) {
        return Some(name);
    }
    let actor = facade
        .find("moqui.chat.ChatActor")
        .ok()?
        .eq("chatActorId", Value::string(actor_id))
        .disable_authz()
        .one()
        .ok()??;
    let external = text_of(&actor, "chatExternalUserId")?;
    let row = facade
        .find("moqui.chat.ChatExternalUser")
        .ok()?
        .eq("chatExternalUserId", Value::string(external))
        .disable_authz()
        .one()
        .ok()??;
    text_of(&row, "displayName").or_else(|| text_of(&row, "externalUserId"))
}

/// The conversation of `(room, thread root, sender)` that a new run of the agent goes on with, if there is one: not one that
/// keeps to another provider than the agent's model is at now ([`run::wall::has_left`]), where each run would fail and the
/// room has no way to start another.
pub(crate) fn conversation_of(
    facade: &EntityFacade,
    room_id: &str,
    thread_root: Option<i64>,
    sender: &str,
    agent_id: &str,
) -> Result<Option<String>, Error> {
    let last = last_conversation_of(facade, room_id, thread_root, sender, agent_id)?;
    Ok(match last {
        Some(id) if has_left(facade, &id, agent_id)? => None,
        last => last,
    })
}

fn has_left(facade: &EntityFacade, conversation_id: &str, agent_id: &str) -> Result<bool, Error> {
    factory().map_or(Ok(false), |factory| {
        run::wall::has_left(&factory, facade, conversation_id, agent_id)
    })
}

/// The last conversation of `(room, thread root, sender)` with the agent.
fn last_conversation_of(
    facade: &EntityFacade,
    room_id: &str,
    thread_root: Option<i64>,
    sender: &str,
    agent_id: &str,
) -> Result<Option<String>, Error> {
    let mut find = facade
        .find(run::CONVERSATION)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("userId", Value::string(sender))
        .eq("agentId", Value::string(agent_id));
    find = match thread_root {
        Some(root) => find.eq("threadRootEventSeq", Value::I64(root)),
        None => find.condition(moqui_db::sql::Condition::is_null("threadRootEventSeq")),
    };
    Ok(find
        .order_by("createdDate", true)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .and_then(|row| text_of(row, "conversationId")))
}

/// Escape text for the safe HTML of a chat body: paragraphs at blank lines, line breaks kept.
pub(crate) fn html_of(text: &str) -> String {
    let escape = |line: &str| {
        line.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    text.trim()
        .split("\n\n")
        .filter(|paragraph| !paragraph.trim().is_empty())
        .map(|paragraph| {
            let lines: Vec<String> = paragraph.trim().lines().map(escape).collect();
            format!("<p>{}</p>", lines.join("<br>"))
        })
        .collect::<Vec<_>>()
        .join("")
}

/// [`post_reply`] with no card, for the presenter's narration.
pub(crate) fn post_line(room_id: &str, agent_user_id: &str, thread_root: Option<i64>, text: &str) {
    post_reply(room_id, agent_user_id, thread_root, text, None);
}

/// Post a plain reply of the agent in a thread (failure tolerant: logged).
fn post_reply(room_id: &str, agent_user_id: &str, thread_root: Option<i64>, text: &str, assist: Option<Json>) {
    let mut parameters = json!({"chatRoomId": room_id, "senderUserId": agent_user_id, "body": html_of(text),
        "threadRootEventSeq": thread_root});
    let verb = match assist {
        Some(assist) => {
            parameters["assist"] = assist;
            parameters["bodyText"] = json!(text);
            "send#AssistCard"
        }
        None => "send#Message",
    };
    if let Err(error) = quietly(|| chat_call(verb, &parameters)) {
        tracing::error!("agent {agent_user_id} could not post in chat room {room_id}: {error}");
    }
}

/// `handle#ChatMessage`: the agent member `agentUserId` got message `eventSeq` of room `chatRoomId`: a run of the
/// agent as the message's sender when the message is for it. Out: `runId` and `conversationId` of the run it started
/// (or gave the message to), nothing when the message was not for the agent.
fn handle_chat_message(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (Some(room_id), Some(agent_user_id), Some(factory)) = (
        param(parameters, "chatRoomId"),
        param(parameters, "agentUserId"),
        factory(),
    ) else {
        add_error("handle#ChatMessage needs chatRoomId and agentUserId");
        return Ok(BTreeMap::new());
    };
    let Some(seq) = param(parameters, "eventSeq").and_then(|text| text.parse::<i64>().ok()) else {
        add_error("handle#ChatMessage needs the eventSeq of the message");
        return Ok(BTreeMap::new());
    };
    if !crate::facade(&factory).enabled() {
        return Ok(BTreeMap::new());
    }
    let prepared = quietly(|| prepare(facade, &room_id, seq, &agent_user_id))?;
    let Some(prepared) = prepared else {
        return Ok(BTreeMap::new());
    };
    if quietly(|| through_bridge(facade, &room_id, seq))? {
        post_reply(&room_id, &agent_user_id, prepared.thread_root, THROUGH_BRIDGE, None);
        return Ok(BTreeMap::new());
    }
    // the run is the sender's: they must be allowed to use the agents
    let may_use = moqui_core::user::user_has_permission(&prepared.sender, "AgentUse").unwrap_or(false);
    if !may_use {
        post_reply(
            &room_id,
            &agent_user_id,
            prepared.thread_root,
            &format!(
                "{} may not use the agents here (the AgentUse permission), so I did not act.",
                prepared.sender_name
            ),
            None,
        );
        return Ok(BTreeMap::new());
    }
    // nor does an agent act in a room it keeps out of: one with an external user (a client contact), whom its replies, cards
    // and the data its tools read with the sender's authority would reach, or one with a guarded account
    let kept = match quietly(|| kept_from(facade, &room_id)) {
        Ok(kept) => kept,
        Err(error) => {
            tracing::error!(
                "agent {agent_user_id} did not answer in room {room_id}: its members could not be read: {error}"
            );
            return Ok(BTreeMap::new());
        }
    };
    if kept == Some(KeptFrom::Guarded) {
        post_reply(
            &room_id,
            &agent_user_id,
            prepared.thread_root,
            why_silent(KeptFrom::Guarded),
            None,
        );
        return Ok(BTreeMap::new());
    }
    // a mention of a presenter's chat user in its call's room is a request to the presenter
    // (plans/archive/Assist-Presenter.md §2.6): queued as its sender's, or answered with why not; its run holds only
    // the request and the session's state, never the room's history, so the rule of outside members below is not its
    let room_request = crate::presenter::RoomRequest {
        room_id: room_id.clone(),
        agent_user_id: agent_user_id.clone(),
        sender: prepared.sender.clone(),
        text: prepared.text.clone(),
        event_seq: seq,
        thread_root: prepared.thread_root,
    };
    match crate::presenter::route(&factory, &room_request) {
        crate::presenter::Routed::NotPresenter => {}
        crate::presenter::Routed::Queued => return Ok(BTreeMap::new()),
        crate::presenter::Routed::Reply(line) => {
            post_reply(&room_id, &agent_user_id, prepared.thread_root, &line, None);
            return Ok(BTreeMap::new());
        }
    }
    // to a sender it is not offered to it is as a member that is no agent: nothing is said, before the run would refuse
    let offered = quietly(|| run::AgentDef::load(facade, &prepared.agent_id))?
        .is_some_and(|agent| agent.offered_to(&prepared.sender));
    if !offered {
        tracing::info!(
            "agent {} is not offered to user {} (usePermissionId), so room {room_id} gets no answer",
            prepared.agent_id,
            prepared.sender
        );
        return Ok(BTreeMap::new());
    }
    if let Some(why) = kept {
        post_reply(&room_id, &agent_user_id, prepared.thread_root, why_silent(why), None);
        return Ok(BTreeMap::new());
    }
    // its pictures, under the room's rules ([`crate::chat_pictures`])
    let given = chat_pictures::of_message(
        &factory,
        facade,
        &chat_pictures::Asked {
            room_id: &room_id,
            seq,
            sender: &prepared.sender,
            agent_id: &prepared.agent_id,
            conversation_id: prepared.conversation_id.as_deref(),
        },
    );
    if given.blind {
        chat_pictures::tell_blind(&room_id, &agent_user_id, prepared.thread_root);
    }
    // asked in the chat of a call: what is shared there, and whether it may be looked at
    let look = crate::call_look::offer_in_room(facade, &room_id, &prepared.sender);
    let mut text = prepared.text.clone();
    if !given.note.is_empty() {
        text = format!("{text}\n\n{}", given.note);
    }
    let request = run::StartRequest {
        user_id: prepared.sender.clone(),
        agent_id: prepared.agent_id.clone(),
        conversation_id: prepared.conversation_id.clone(),
        surface: Surface::Chat,
        text,
        tail: look.line,
        attachments: given.parts.clone(),
        client_request_id: Some(format!("chat:{room_id}:{seq}:{agent_user_id}")),
        client_message_id: Some(format!("chat:{room_id}:{seq}:{agent_user_id}")),
        // the text is the room's stored message
        answers_all: true,
        #[cfg(test)]
        extra_caps: [look.caps, test_caps(&prepared.agent_id)].concat(),
        #[cfg(not(test))]
        extra_caps: look.caps,
        defer_submit: true,
        ..run::StartRequest::default()
    };
    let started = match run::start_run(&factory, &request) {
        Ok(started) => started,
        Err(error) => {
            tracing::error!(
                "agent {} could not answer chat message {room_id}::{seq}: {error}",
                prepared.agent_id
            );
            chat_pictures::forget(&factory, facade, &given.parts);
            post_reply(
                &room_id,
                &agent_user_id,
                prepared.thread_root,
                &format!(
                    "I could not start on that: {}",
                    crate::tools::format::cut(&error.to_string(), 300)
                ),
                None,
            );
            return Ok(BTreeMap::new());
        }
    };
    if started.existing {
        chat_pictures::forget(&factory, facade, &given.parts);
    } else {
        chat_pictures::bind(facade, &given.parts, &started);
    }
    if prepared.conversation_id.is_none() && !started.existing && !started.queued {
        tie_conversation(facade, &started, &room_id, prepared.thread_root, &prepared.body_text);
        if prepared.left {
            post_reply(&room_id, &agent_user_id, prepared.thread_root, NEW_CONVERSATION, None);
        }
    }
    run::submit_started(&factory, &started)?;
    Ok(out([
        ("runId", Value::string(&started.run_id)),
        ("conversationId", Value::string(&started.conversation_id)),
    ]))
}

/// What the room reads when the agent could not go on with the conversation before.
const NEW_CONVERSATION: &str =
    "I started a new conversation: I run on another model now, and the one before keeps to the \
    provider that an answer in it was sent to. I do not have what we said there.";

/// Tie a new run's conversation to the room and thread its answer goes to, titled by the message (logged when it
/// cannot be).
pub(crate) fn tie_conversation(
    facade: &EntityFacade,
    started: &run::Started,
    room_id: &str,
    thread_root: Option<i64>,
    text: &str,
) {
    let attached = quietly(|| {
        run::in_tx(facade, || {
            let Some(mut row) = facade
                .find(run::CONVERSATION)?
                .eq("conversationId", Value::string(&started.conversation_id))
                .for_update(true)
                .disable_authz()
                .one()?
            else {
                return Ok(());
            };
            row.set("chatRoomId", Value::string(room_id));
            row.set("threadRootEventSeq", thread_root.map_or(Value::Null, Value::I64));
            if text_of(&row, "title").is_none() {
                row.set("title", Value::string(crate::tools::format::cut(text, 80)));
            }
            row.update(facade)
        })
    });
    if let Err(error) = attached {
        tracing::error!(
            "the conversation {} could not be tied to chat room {room_id}: {error}",
            started.conversation_id
        );
    }
}

struct Prepared {
    sender: String,
    sender_name: String,
    agent_id: String,
    conversation_id: Option<String>,
    /// There was one, and the agent cannot go on with it: it starts anew and says so.
    left: bool,
    thread_root: Option<i64>,
    text: String,
    body_text: String,
}

/// Whether the message is for the agent, and what its run is: `None` when it is not (no mention in a group room and no
/// conversation of the sender in its thread, a message of an agent, a member that is no agent).
fn prepare(facade: &EntityFacade, room_id: &str, seq: i64, agent_user_id: &str) -> Result<Option<Prepared>, Error> {
    let Some(message) = room_message(facade, room_id, seq)? else {
        return Ok(None);
    };
    if message.sender.is_empty() || message.sender == agent_user_id {
        return Ok(None);
    }
    if member_role(facade, room_id, agent_user_id)?.as_deref() != Some("CmrAgent") {
        tracing::info!("chat user {agent_user_id} is no agent member of room {room_id}, so it does not answer");
        return Ok(None);
    }
    // agents never start each other's runs
    if member_role(facade, room_id, &message.sender)?.as_deref() == Some("CmrAgent")
        || is_agent_user(facade, &message.sender)?
    {
        return Ok(None);
    }
    let Some(agent_id) = agent_of_chat_user(facade, agent_user_id)? else {
        tracing::info!(
            "no agent has chat user {agent_user_id} (AgentDefinition.chatUserId), so room {room_id} gets no answer"
        );
        return Ok(None);
    };
    let room = facade
        .find(ROOM)?
        .eq("chatRoomId", Value::string(room_id))
        .disable_authz()
        .one()?;
    let direct = room
        .as_ref()
        .and_then(|room| text_of(room, "roomTypeEnumId"))
        .as_deref()
        == Some("CrtDirect");
    // the reply's thread: a direct room's timeline, else the message's thread, or a new one on the message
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
    let conversation_id = last_conversation_of(facade, room_id, thread_root, &message.sender, &agent_id)?;
    if !mentioned && !direct && conversation_id.is_none() {
        return Ok(None);
    }
    if !answerable(
        facade,
        room_id,
        seq,
        &message,
        agent_user_id,
        conversation_id.as_deref(),
    )? {
        tracing::info!(
            "chat message {room_id}::{seq} is older than what agent {agent_id} may answer now, so it is left"
        );
        return Ok(None);
    }
    let left = match &conversation_id {
        Some(id) => has_left(facade, id, &agent_id)?,
        None => false,
    };
    let conversation_id = conversation_id.filter(|_| !left);
    let mut text = message.body_text.clone();
    if text.trim().is_empty() {
        text = "(a message with no text)".to_string();
    }
    // the first message of a conversation in a thread brings the thread so far, as untrusted text
    if conversation_id.is_none() {
        if let Some(root) = message.thread_root {
            let context = thread_context(facade, room_id, root, seq, agent_user_id)?;
            if !context.is_empty() {
                text = format!(
                    "Earlier in this thread:\n{}\n\n{text}",
                    crate::prompt::untrusted("chat", &context)
                );
            }
        }
    }
    Ok(Some(Prepared {
        sender_name: display_name(facade, &message.sender),
        sender: message.sender,
        agent_id,
        conversation_id,
        left,
        thread_root,
        text,
        body_text: message.body_text,
    }))
}

// ---- the room side of a run's events ----

/// Where a chat run's output goes.
#[derive(Clone, Debug)]
struct Room {
    room_id: String,
    thread_root: Option<i64>,
    /// Who posts the run's output: the agent's chat user, or the node in a user's room with it.
    agent_user_id: String,
    /// A user's room with the node (chat commands' `assist`): a run that takes long says it is working.
    node: bool,
    /// An MCP call of a remote member in its turn ([`crate::remote_member`]): its card is decided as a chat run's.
    turn: bool,
}

/// Whether `room_id` is a user's room with the node (plans/archive/Chat-Mesh.md §4.5), where a run of `assist` answers
/// as the node: core's one check of it (a direct room of exactly the user and the node).
pub(crate) fn is_node_room(facade: &EntityFacade, room_id: &str) -> Result<bool, Error> {
    moqui_core::service::chat_command::is_node_room(facade, room_id)
}

fn room_of(facade: &EntityFacade, run: &RunRow) -> Result<Option<Room>, Error> {
    if !matches!(run.surface, Surface::Chat | Surface::Presenter | Surface::Mcp) {
        return Ok(None);
    }
    let Some(conversation) = facade
        .find(run::CONVERSATION)?
        .eq("conversationId", Value::string(&run.conversation_id))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    let Some(room_id) = text_of(&conversation, "chatRoomId") else {
        return Ok(None);
    };
    if run.surface == Surface::Mcp {
        // a remote member's write in its turn: its card is posted by the member, the call's own user, in the turn's room
        if text_of(&conversation, "remoteTurnId").is_some() {
            return Ok(Some(Room {
                room_id,
                thread_root: int_of(&conversation, "threadRootEventSeq"),
                agent_user_id: run.user_id.clone(),
                node: false,
                turn: true,
            }));
        }
        // an MCP client's press on a presenter it directs (the present tool): its card is posted by the presenter's
        // chat user, in the call's room, beside the client's link
        return Ok(
            crate::presenter::card_sender(facade, &room_id).map(|agent_user_id| Room {
                room_id,
                thread_root: int_of(&conversation, "threadRootEventSeq"),
                agent_user_id,
                node: false,
                turn: false,
            }),
        );
    }
    if is_node_room(facade, &room_id)? {
        return Ok(Some(Room {
            room_id,
            thread_root: None,
            agent_user_id: NODE_USER_ID.to_string(),
            node: true,
            turn: false,
        }));
    }
    let agent_user_id = facade
        .find(AGENT)?
        .eq("agentId", Value::string(&run.agent_id))
        .disable_authz()
        .one()?
        .and_then(|row| text_of(&row, "chatUserId"));
    let Some(agent_user_id) = agent_user_id else {
        return Ok(None);
    };
    Ok(Some(Room {
        room_id,
        thread_root: int_of(&conversation, "threadRootEventSeq"),
        agent_user_id,
        node: false,
        turn: false,
    }))
}

/// Whether what `run` says goes to a chat room.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn answers_in_room(facade: &EntityFacade, run: &RunRow) -> Result<bool, Error> {
    Ok(room_of(facade, run)?.is_some())
}

/// The card message of an approval or a question (`content.assist.itemId`), the newest first.
fn card_of(facade: &EntityFacade, room: &Room, item_id: &str) -> Result<Option<i64>, Error> {
    Ok(facade
        .find(EVENT)?
        .eq("chatRoomId", Value::string(&room.room_id))
        .eq("senderUserId", Value::string(&room.agent_user_id))
        .condition(moqui_db::sql::Condition::like(
            "contentJson",
            Value::string(format!("%\"itemId\":\"{item_id}\"%")),
        ))
        .order_by("eventSeq", true)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .and_then(|row| int_of(row, "eventSeq")))
}

/// The runs whose agent shows as typing, by run.
#[derive(Default)]
struct Typing {
    runs: Mutex<HashMap<String, TypingRun>>,
}

struct TypingRun {
    /// The run waits for its workers, which go on: shown while it does.
    waits: bool,
    room_id: String,
    agent_user_id: String,
    status: String,
    sent: Option<Instant>,
    /// In a user's room with the node: when it began, and whether it said it is working.
    node: Option<(Instant, bool)>,
}

fn typing(factory: &ExecutionContextFactory) -> Arc<Typing> {
    factory.extension(|_| Typing::default())
}

fn signal_typing(room_id: &str, agent_user_id: &str, on: bool, status: &str) {
    let mut parameters = json!({"chatRoomId": room_id, "userId": agent_user_id, "typing": on});
    if on && !status.is_empty() {
        parameters["statusText"] = json!(status);
    }
    if let Err(error) = quietly(|| chat_call("signal#Typing", &parameters)) {
        tracing::warn!("the typing status of agent {agent_user_id} in room {room_id} was not sent: {error}");
    }
}

fn start_typing(factory: &ExecutionContextFactory, run_id: &str, room: &Room, status: &str) {
    let typing = typing(factory);
    let mut runs = moqui_lib::sync::lock(&typing.runs);
    let entry = runs.entry(run_id.to_string()).or_insert_with(|| TypingRun {
        waits: false,
        room_id: room.room_id.clone(),
        agent_user_id: room.agent_user_id.clone(),
        status: String::new(),
        sent: None,
        node: room.node.then(|| (Instant::now(), false)),
    });
    entry.waits = status == WORKERS;
    if !status.is_empty() && entry.status != status {
        entry.status = status.to_string();
        // a new status goes at once
        entry.sent = None;
    }
}

fn stop_typing(factory: &ExecutionContextFactory, run_id: &str) {
    let stopped = moqui_lib::sync::lock(&typing(factory).runs).remove(run_id);
    if let Some(stopped) = stopped {
        if stopped.sent.is_some() {
            signal_typing(&stopped.room_id, &stopped.agent_user_id, false, "");
        }
    }
}

/// What is due at the observer worker's tick.
#[derive(Default)]
pub(crate) struct Due {
    /// Each working run's typing status that has not been sent for 3 seconds: `(room, agent user, status)`.
    typing: Vec<(String, String, String)>,
    /// Those of them that wait for their workers, by run.
    waiting: Vec<(String, (String, String, String))>,
    /// The runs of `assist` in a user's room with the node working for [`WORKING_AFTER`] that have not said so:
    /// `(room, node)`.
    working: Vec<(String, String)>,
}

impl Due {
    pub(crate) fn is_empty(&self) -> bool {
        self.typing.is_empty() && self.waiting.is_empty() && self.working.is_empty()
    }
}

/// What is due at the observer worker's tick ([`Due`]), marked sent.
pub(crate) fn typing_due(factory: &ExecutionContextFactory) -> Due {
    let typing = typing(factory);
    let mut runs = moqui_lib::sync::lock(&typing.runs);
    let mut due = Due::default();
    for (run_id, run) in runs.iter_mut() {
        if run.sent.is_none_or(|sent| sent.elapsed() >= TYPING_EVERY) {
            run.sent = Some(Instant::now());
            let status = (run.room_id.clone(), run.agent_user_id.clone(), run.status.clone());
            if run.waits {
                due.waiting.push((run_id.clone(), status));
            } else {
                due.typing.push(status);
            }
        }
        if let Some((began, said)) = &mut run.node {
            if !*said && began.elapsed() >= WORKING_AFTER {
                *said = true;
                due.working.push((run.room_id.clone(), run.agent_user_id.clone()));
            }
        }
    }
    due
}

/// Send what [`typing_due`] gave, in the execution context in place: the typing statuses, and a node's one line that
/// it is working (a network with no typing indicator, a mesh, shows nothing else).
pub(crate) fn send_typing(factory: &ExecutionContextFactory, due: &Due) {
    // a run that waits may go on at another node, which then says so itself
    let still = due.waiting.iter().filter(|(run_id, _)| {
        let waits = factory
            .entity()
            .and_then(|facade| quietly(|| run::load_run(&facade, run_id)).ok().flatten())
            .is_some_and(|run| waits_for_workers(&run));
        if !waits {
            moqui_lib::sync::lock(&typing(factory).runs).remove(run_id);
        }
        waits
    });
    for (room_id, agent_user_id, status) in due.typing.iter().chain(still.map(|(_, status)| status)) {
        signal_typing(room_id, agent_user_id, true, status);
    }
    for (room_id, node_user_id) in &due.working {
        post_reply(room_id, node_user_id, None, "Working on it; the answer follows.", None);
    }
}

/// What a run that waits for its workers shows as the agent's status.
const WORKERS: &str = "Waiting for its workers…";

fn waits_for_workers(run: &RunRow) -> bool {
    run.state.is_paused() && run.pause_kind == Some(PauseKind::Worker)
}

/// What a tool call shows as the agent's status.
fn status_of(tool: &str) -> String {
    match tool {
        "search" => "Searching…".to_string(),
        "screen" => "Looking at a screen…".to_string(),
        "browser" => "Working the browser…".to_string(),
        "data" => "Reading data…".to_string(),
        "call_screen" => "Looking at the shared screen…".to_string(),
        "skill" => "Reading a guide…".to_string(),
        "" => "Working…".to_string(),
        other => format!("Using {other}…"),
    }
}

/// The room side of a chat run's committed events: typing, the cards and the answer.
pub(crate) fn observe(factory: &ExecutionContextFactory, batch: &RunEvents) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let run = match run::load_run(&facade, &batch.run_id) {
        Ok(Some(run)) if matches!(run.surface, Surface::Chat | Surface::Presenter | Surface::Mcp) => run,
        Ok(_) => return,
        Err(error) => {
            tracing::error!("chat: agent run {} could not be read: {error}", batch.run_id);
            return;
        }
    };
    if let Some(manager_id) = run.parent_run_id.as_ref().filter(|_| run.surface != Surface::Mcp) {
        // a worker answers its manager alone: the room hears that it waits for its user, and that it goes on
        let state = |event_type: &str| matches!(event_type, "run.state" | "run.done");
        if batch.events.iter().any(|(_, event_type, _)| state(event_type)) {
            let shown = run::load_run(&facade, manager_id).and_then(|manager| {
                let Some(manager) = manager else { return Ok(()) };
                let Some(room) = room_of(&facade, &manager)? else {
                    return Ok(());
                };
                show_waiting(factory, &facade, &manager, &room)
            });
            if let Err(error) = shown {
                tracing::error!("chat: the room of agent run {manager_id} was not told of its worker: {error}");
            }
        }
        return;
    }
    let room = match room_of(&facade, &run) {
        Ok(Some(room)) => room,
        Ok(None) => return,
        Err(error) => {
            tracing::error!("chat: the room of agent run {} could not be read: {error}", run.run_id);
            return;
        }
    };
    for (_, event_type, payload) in &batch.events {
        // an MCP call's run in a room has only its approval cards there: no typing, questions or answer
        let mcp = run.surface == Surface::Mcp;
        if mcp
            && !matches!(
                event_type.as_str(),
                "approval.requested" | "approval.decided" | "run.done"
            )
        {
            continue;
        }
        let handled = match event_type.as_str() {
            "run.state" => {
                match payload
                    .get("state")
                    .and_then(Json::as_str)
                    .and_then(RunState::from_wire)
                {
                    Some(RunState::Working) => start_typing(factory, &run.run_id, &room, &status_of("")),
                    // what it said before it waits is an answer, and no end of the run
                    Some(state) if state.is_paused() && payload["pauseKind"] == PauseKind::Worker.enum_id() => {
                        if let Err(error) = post_said(&facade, &run, &room) {
                            tracing::error!("chat: what agent run {} said was not posted: {error}", run.run_id);
                        }
                        if let Err(error) = show_waiting(factory, &facade, &run, &room) {
                            tracing::error!("chat: what agent run {} waits for was not shown: {error}", run.run_id);
                        }
                    }
                    // so is what it said before it waits for a change, which may be hours
                    Some(state) if state.is_paused() && payload["pauseKind"] == PauseKind::Watch.enum_id() => {
                        stop_typing(factory, &run.run_id);
                        if let Err(error) = post_said(&facade, &run, &room) {
                            tracing::error!("chat: what agent run {} said was not posted: {error}", run.run_id);
                        }
                    }
                    Some(state) if state.is_paused() || state.is_terminal() => stop_typing(factory, &run.run_id),
                    _ => {}
                }
                Ok(())
            }
            "tool.call" => {
                let tool = payload
                    .get("name")
                    .or_else(|| payload.get("tool"))
                    .and_then(Json::as_str)
                    .unwrap_or_default();
                start_typing(factory, &run.run_id, &room, &status_of(tool));
                Ok(())
            }
            "approval.requested" => post_approval(&facade, &run, &room, payload),
            "approval.decided" => update_approval(&facade, &room, payload),
            "question.asked" => post_question(&facade, &run, &room, payload),
            "worker.sent" => show_waiting(factory, &facade, &run, &room),
            "run.done" => {
                stop_typing(factory, &run.run_id);
                settle_cards(&facade, &run, &room);
                if let Err(error) = show_waiting(factory, &facade, &run, &room) {
                    tracing::warn!(
                        "chat: the cards of agent run {}'s workers were not updated: {error}",
                        run.run_id
                    );
                }
                if !mcp {
                    post_answer(&facade, &run, &room, payload);
                }
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(error) = handled {
            tracing::error!(
                "chat: the {event_type} of agent run {} did not reach room {}: {error}",
                run.run_id,
                room.room_id
            );
        }
    }
}

/// What a room is told of the call of a screen's tool: how many values it gives and how many people outside see its
/// document, and nothing of what is in them, as the room's members may not read that document.
pub(crate) fn in_numbers(card: &Json) -> Json {
    let count = |list: &Json| list.as_array().map_or(0, Vec::len);
    let given = card["changes"].as_array().into_iter().flatten();
    let given = given
        .filter(|row| row["origin"].as_str().unwrap_or_default().is_empty())
        .count();
    let outside = count(&card["document"]["outside"]);
    let row = |label: &str, number: usize| json!({"label": label, "current": "", "proposed": number.to_string()});
    let mut rows = vec![row("Values it gives", given)];
    if outside > 0 {
        rows.push(row("People outside who see the document", outside));
    }
    Json::Array(rows)
}

/// The rows a room shows of a card's changes: a form's fields that stay as the page had them are only counted, as a room's
/// card folds nothing.
fn room_rows(card: &Json) -> Json {
    let changes = card["changes"].as_array().cloned().unwrap_or_default();
    let (kept, mut rows): (Vec<Json>, Vec<Json>) = changes.into_iter().partition(|row| row["origin"] == "asItWas");
    if !kept.is_empty() {
        rows.push(json!({"label": "Fields that stay as they were", "current": "", "proposed": kept.len().to_string()}));
    }
    Json::Array(rows)
}

fn post_approval(facade: &EntityFacade, run: &RunRow, room: &Room, card: &Json) -> Result<(), Error> {
    let approval_id = card.get("approvalId").and_then(Json::as_str).unwrap_or_default();
    if approval_id.is_empty() || card_of(facade, room, approval_id)?.is_some() {
        return Ok(());
    }
    let summary = card
        .get("summary")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    let requester = display_name(facade, &run.user_id);
    let kind = card["targetKind"].as_str().and_then(TargetKind::parse);
    let in_short = kind.is_some_and(TargetKind::is_shown_in_short);
    let rows = if kind == Some(TargetKind::ScreenTool) {
        in_numbers(card)
    } else {
        room_rows(card)
    };
    let assist = json!({"kind": "approval", "runId": run.run_id, "conversationId": run.conversation_id,
        "itemId": approval_id, "requesterUserId": run.user_id, "requesterName": requester,
        "title": "Approval needed", "summary": summary, "rows": rows,
        "hidden": card.get("hidden"), "classification": card.get("classification"), "risk": card.get("risk"),
        "expiresAt": card.get("expiresAt"), "state": "pending", "moderatorsDecide": room.turn,
        // its card here is short of what is approved: the requester opens it in Assist
        "inAssist": in_short});
    // the room's line and the mesh's say how much is hidden, which the card has a line for; first, as a radio's is cut
    let summary = crate::approval::said_first(card);
    let text = format!("Approval needed for {requester}: {summary}");
    chat_call(
        "send#AssistCard",
        &json!({"chatRoomId": room.room_id, "senderUserId": room.agent_user_id, "body": html_of(&text), "bodyText": text,
            "threadRootEventSeq": room.thread_root, "assist": assist}),
    )
    .map(|_| ())?;
    // a run an unlocked mesh admin session started: the address is asked `confirm <n>: <summary>` too, a second way to
    // decide (plans/archive/Chat-Mesh.md §4.5); silence leaves the card for the web
    if !in_short {
        moqui_core::service::mesh_admin::approval_requested(facade, &room.room_id, &run.run_id, approval_id, &summary);
    }
    Ok(())
}

/// What the workers of `run` wait for its user with now, as cards in the room: one for each, in fixed words with the
/// task's title, that opens the run's conversation in Assist, where the user sees what it is and decides. Never what a
/// worker asks or found, which may be what it keeps from the room's agent. A card whose wait is over says so; and while
/// the run waits for its workers and nobody is asked, the agent shows as waiting.
fn show_waiting(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    run: &RunRow,
    room: &Room,
) -> Result<(), Error> {
    if !run.caps.has(crate::tools::caps::WORKERS) || run::tasks::of_run(facade, &run.run_id)?.is_empty() {
        return Ok(());
    }
    let waiting = run::tasks::waiting(facade, vec![Value::string(&run.run_id)])?
        .remove(&run.run_id)
        .unwrap_or_default();
    let shown = facade
        .find(EVENT)?
        .eq("chatRoomId", Value::string(&room.room_id))
        .eq("senderUserId", Value::string(&room.agent_user_id))
        .condition(moqui_db::sql::Condition::like(
            "contentJson",
            Value::string(format!("%\"waitsFor\":\"{}\"%", run.run_id)),
        ))
        .disable_authz()
        .list()?;
    let mut had = Vec::new();
    for row in shown.values() {
        let content: Json = text_of(row, "contentJson")
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let item = content["assist"]["itemId"].as_str().unwrap_or_default().to_string();
        if content["assist"]["state"] == "pending" && !waiting.iter().any(|one| one.item == item) {
            chat_call(
                "update#AssistCard",
                &json!({"chatRoomId": room.room_id, "eventSeq": int_of(row, "eventSeq"), "fields": {"state": "answered"}}),
            )?;
        }
        had.push(item);
    }
    let requester = display_name(facade, &run.user_id);
    for one in waiting.iter().filter(|one| !had.contains(&one.item)) {
        // the message says it, above its card
        let says = format!("A worker waits for {requester} to decide: {}", one.task.title);
        let assist = json!({"kind": "waiting", "runId": run.run_id, "conversationId": run.conversation_id,
            "itemId": one.item, "taskId": one.task.task_id, "waitsFor": run.run_id, "requesterUserId": run.user_id, "requesterName": requester,
            "title": "Decision needed", "state": "pending"});
        chat_call(
            "send#AssistCard",
            &json!({"chatRoomId": room.room_id, "senderUserId": room.agent_user_id, "body": html_of(&says),
                "bodyText": says, "threadRootEventSeq": room.thread_root, "assist": assist}),
        )?;
    }
    if waits_for_workers(run) {
        if waiting.is_empty() {
            start_typing(factory, &run.run_id, room, WORKERS);
        } else {
            stop_typing(factory, &run.run_id);
        }
    }
    Ok(())
}

/// Why agents keep out of the room by now ([`kept_from`]): a run may have waited for hours since it was asked. As one with
/// outside members when that cannot be told.
fn kept_now(facade: &EntityFacade, room: &Room) -> Option<KeptFrom> {
    quietly(|| kept_from(facade, &room.room_id)).unwrap_or_else(|error| {
        tracing::error!(
            "the members of room {} could not be read, so an agent's answer is not posted: {error}",
            room.room_id
        );
        Some(KeptFrom::Outside)
    })
}

/// What `run` wrote last, posted as it pauses for its workers or for a change, when the room does not have it.
fn post_said(facade: &EntityFacade, run: &RunRow, room: &Room) -> Result<(), Error> {
    let last = facade
        .find(run::MESSAGE)?
        .eq("agentRunId", Value::string(&run.run_id))
        .eq("role", Value::string("assistant"))
        .order_by("messageSeq", true)
        .limit(1)
        .disable_authz()
        .list()?;
    let Some(message_id) = last.values().first().and_then(|row| text_of(row, "agentMessageId")) else {
        return Ok(());
    };
    let parts = facade
        .find(run::PART)?
        .eq("agentMessageId", Value::string(&message_id))
        .eq("partKindEnumId", Value::string("AgpkText"))
        .order_by("partSeq", false)
        .disable_authz()
        .list()?;
    let text: Vec<String> = parts
        .values()
        .iter()
        .filter_map(|part| text_of(part, "textValue"))
        .collect();
    let text = text.join("\n\n");
    if text.trim().is_empty() || card_of(facade, room, &message_id)?.is_some() || kept_now(facade, room).is_some() {
        return Ok(());
    }
    let assist = json!({"kind": "reply", "runId": run.run_id, "conversationId": run.conversation_id,
        "requesterUserId": run.user_id, "itemId": message_id, "state": "working"});
    post_reply(
        &room.room_id,
        &room.agent_user_id,
        room.thread_root,
        &text,
        Some(assist),
    );
    Ok(())
}

fn update_approval(facade: &EntityFacade, room: &Room, payload: &Json) -> Result<(), Error> {
    let approval_id = payload.get("approvalId").and_then(Json::as_str).unwrap_or_default();
    let Some(seq) = card_of(facade, room, approval_id)? else {
        return Ok(());
    };
    let view: Option<ApprovalView> = approval::load(facade, approval_id)?;
    let decided_by = view
        .as_ref()
        .and_then(|view| view.decision_user_id.clone())
        .map(|user_id| json!({"userId": user_id, "name": display_name(facade, &user_id)}));
    let status = payload.get("status").and_then(Json::as_str).unwrap_or_default();
    chat_call(
        "update#AssistCard",
        &json!({"chatRoomId": room.room_id, "eventSeq": seq, "fields": {"state": status,
            "decision": payload.get("decision"), "channel": payload.get("channel"), "decidedBy": decided_by,
            "feedback": payload.get("feedback")}}),
    )
    .map(|_| ())
}

fn post_question(facade: &EntityFacade, run: &RunRow, room: &Room, payload: &Json) -> Result<(), Error> {
    let question_id = payload.get("questionId").and_then(Json::as_str).unwrap_or_default();
    if question_id.is_empty() || card_of(facade, room, question_id)?.is_some() {
        return Ok(());
    }
    let text = payload
        .get("text")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    let requester = display_name(facade, &run.user_id);
    let assist = json!({"kind": "question", "runId": run.run_id, "conversationId": run.conversation_id,
        "itemId": question_id, "requesterUserId": run.user_id, "requesterName": requester, "title": "Question",
        "summary": text, "options": payload.get("options").cloned().unwrap_or(json!([])),
        "multi": payload.get("multi"), "hasFields": payload.get("fields").and_then(Json::as_array).is_some_and(|fields| !fields.is_empty()),
        // a form's fields (name, label, type, options), so the person who asked answers it in the room (plan AS11)
        "fields": payload.get("fields").cloned().unwrap_or(json!([])),
        "state": "pending"});
    chat_call(
        "send#AssistCard",
        &json!({"chatRoomId": room.room_id, "senderUserId": room.agent_user_id, "body": html_of(&format!("{requester}: {text}")),
            "bodyText": text, "threadRootEventSeq": room.thread_root, "assist": assist}),
    )
    .map(|_| ())
}

/// An answer to a question card in a room: a choice, a form's values by field name as JSON, or text.
#[derive(Clone, Debug, Default)]
pub(crate) struct Answer {
    pub choice: Option<String>,
    pub values_json: Option<String>,
    pub text: String,
}

/// The answer of `decider` (the person who asked only) to the question card `room_id::seq`: a form's values are
/// checked against its fields as the drawer's are (ask's check_answer), the run resumes, and the card is marked
/// answered with the choice or text, never a form's values, which are the asker's (plans/archive/LLM-A2A-Assist2.md AS11).
/// Out the run's state as A2A names it.
///
/// # Errors
///
/// The refusal, worded for the person: another person, values that do not fit, an answer of nothing, a run that does
/// not wait for it.
pub(crate) fn answer_question(
    factory: &std::sync::Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    decider: &Decider,
    room_id: &str,
    seq: i64,
    assist: &Json,
    answer: &Answer,
) -> Result<&'static str, String> {
    let run_id = assist
        .get("runId")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    let requester = assist.get("requesterUserId").and_then(Json::as_str).unwrap_or_default();
    if requester != decider.user_id() {
        return Err("only the person who asked the agent answers its question".to_string());
    }
    let mut data = serde_json::Map::new();
    if let Some(choice) = &answer.choice {
        data.insert("choice".to_string(), json!(choice));
    }
    let form = answer.values_json.is_some();
    if let Some(values) = &answer.values_json {
        match serde_json::from_str::<Json>(values) {
            Ok(values @ Json::Object(_)) => {
                data.insert("values".to_string(), values);
            }
            _ => return Err("a form's answer is its values by field name".to_string()),
        }
    }
    if data.is_empty() && answer.text.is_empty() {
        return Err("an answer needs a choice, the form's values or text".to_string());
    }
    let data = (!data.is_empty()).then_some(Json::Object(data));
    if form {
        let question_id = assist.get("itemId").and_then(Json::as_str).unwrap_or_default();
        crate::tools::ask::check_answer(facade, question_id, data.as_ref())?;
    }
    let state = run::submit_input(
        factory,
        &run_id,
        decider.user_id(),
        "answer",
        &answer.text,
        data.as_ref(),
    )
    .map_err(|error| error.to_string())?;
    let shown = if form {
        String::new()
    } else {
        answer.choice.clone().unwrap_or_else(|| answer.text.clone())
    };
    let answered = quietly(|| {
        chat_call(
            "update#AssistCard",
            &json!({"chatRoomId": room_id, "eventSeq": seq, "fields": {"state": "answered", "answer": shown}}),
        )
    });
    if let Err(error) = answered {
        tracing::warn!("the question card {room_id}::{seq} was not marked answered: {error}");
    }
    Ok(state.wire())
}

/// The run ended: each approval card of it shows how its approval ended (executed, failed, expired, …).
fn settle_cards(facade: &EntityFacade, run: &RunRow, room: &Room) {
    let approvals = facade
        .find("moqui.agent.AgentApproval")
        .and_then(|find| find.eq("agentRunId", Value::string(&run.run_id)).disable_authz().list());
    let approvals = match approvals {
        Ok(rows) => rows,
        Err(error) => {
            tracing::error!(
                "chat: the approvals of agent run {} could not be read: {error}",
                run.run_id
            );
            return;
        }
    };
    for row in approvals.values() {
        let view = ApprovalView::of(row);
        let updated = card_of(facade, room, &view.approval_id).and_then(|seq| match seq {
            Some(seq) => chat_call(
                "update#AssistCard",
                &json!({"chatRoomId": room.room_id, "eventSeq": seq, "fields": {"state": view.status.as_str()}}),
            )
            .map(|_| ()),
            None => Ok(()),
        });
        if let Err(error) = updated {
            tracing::warn!(
                "chat: the card of approval {} was not updated: {error}",
                view.approval_id
            );
        }
    }
}

/// The run's answer in the thread, or why it ended without one.
fn post_answer(facade: &EntityFacade, run: &RunRow, room: &Room, payload: &Json) {
    let state = payload
        .get("state")
        .and_then(Json::as_str)
        .and_then(RunState::from_wire);
    let text = match state {
        Some(RunState::Completed) => payload
            .get("result")
            .and_then(|result| result.get("text"))
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string(),
        Some(RunState::Canceled) => "I stopped.".to_string(),
        _ => {
            let why = quietly(|| {
                facade
                    .find(run::RUN)
                    .and_then(|find| find.eq("agentRunId", Value::string(&run.run_id)).disable_authz().one())
            })
            .ok()
            .flatten()
            .and_then(|row| text_of(&row, "errorText").or_else(|| text_of(&row, "statusReason")))
            .unwrap_or_else(|| "the run failed".to_string());
            format!("I could not finish that: {}", crate::tools::format::cut(&why, 300))
        }
    };
    let kept = if text.trim().is_empty() {
        None
    } else {
        kept_now(facade, room)
    };
    let text = kept.map_or(text, |why| why_silent(why).to_string());
    let message_id = payload["result"]["messageId"].as_str();
    // posted already, as the run paused with it
    let posted = message_id.is_some_and(|id| quietly(|| card_of(facade, room, id)).is_ok_and(|seq| seq.is_some()));
    if text.trim().is_empty() || posted {
        return;
    }
    let mut assist = json!({"kind": "reply", "runId": run.run_id, "conversationId": run.conversation_id,
        "requesterUserId": run.user_id, "state": state.map_or("done", RunState::wire)});
    // the room's pictures it was given, named under the answer for everyone there
    let pictures = chat_pictures::names_of_run(facade, &run.run_id);
    if !pictures.is_empty() {
        assist["pictures"] = json!(pictures);
    }
    post_reply(
        &room.room_id,
        &room.agent_user_id,
        room.thread_root,
        &text,
        Some(assist),
    );
}

// ---- decisions from the room ----

/// The approval `approval_id` when `user_id` may decide it from its chat room (answered question 12): the approval's
/// run is a chat run, or a remote member's MCP call in its turn (any other MCP run's card in a room is its requester's
/// alone), the user may post in its room, and the user is no agent (no agent member of the room, nor the chat or
/// run-as user of any agent, so never the remote member itself) and one the agents are not refused to (an external user, a guarded account). A remote member's
/// write, an outside agent's, is decided by a moderator or owner of the room only. `None` otherwise, so the caller
/// answers as for none.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn room_approval(
    facade: &EntityFacade,
    approval_id: &str,
    user_id: &str,
) -> Result<Option<ApprovalView>, Error> {
    let Some(view) = approval::load(facade, approval_id)? else {
        return Ok(None);
    };
    let Some(run) = run::load_run(facade, &view.run_id)? else {
        return Ok(None);
    };
    let Some(room) = room_of(facade, &run)? else {
        return Ok(None);
    };
    // an MCP client's write (a press on a presenter it directs) is its requester's to decide: the card tells the call,
    // and the requester may decide it there, which load_for_owner answers before this; a remote member's write in its
    // turn is the room's to decide, as its chat agent's would be
    if run.surface == Surface::Mcp && !room.turn && run.user_id != user_id {
        return Ok(None);
    }
    if is_agent_user(facade, user_id)? || member_role(facade, &room.room_id, user_id)?.as_deref() == Some("CmrAgent") {
        return Ok(None);
    }
    // an external user (a client contact) or a guarded account decides no agent's approval, as they use no agent
    if moqui_core::user::models_refused(user_id, moqui_core::user::ModelUse::Agent) {
        return Ok(None);
    }
    let access = chat_call(
        "get#RoomAccess",
        &json!({"chatRoomId": room.room_id, "userId": user_id}),
    )?;
    let flag = |key: &str| access.get(key).map(to_plain_string).as_deref() == Some("true");
    // an outside agent's write is a moderator's or owner's to decide (a direct room has none: a member is woken only in a
    // room where it holds the agent role, which a direct room does not give)
    if room.turn {
        return Ok(flag("canModerate").then_some(view));
    }
    Ok(flag("canPost").then_some(view))
}

/// `decide#ChatCard`: the current user's press of a button on an agent's card in a room (`content.assist`): approve or
/// reject an approval (any human who may post in the room, answered question 12; one who is not the requester approves
/// only a write they may make themselves, SEC-AI-01), or answer a question (the requester
/// only). Only from an interactive browser session, as every decision. Out: `status`.
fn decide_chat_card(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (Some(room_id), Some(factory)) = (param(parameters, "chatRoomId"), factory()) else {
        add_error("decide#ChatCard needs chatRoomId");
        return Ok(BTreeMap::new());
    };
    let Some(seq) = param(parameters, "eventSeq").and_then(|text| text.parse::<i64>().ok()) else {
        add_error("decide#ChatCard needs the eventSeq of the card");
        return Ok(BTreeMap::new());
    };
    let decider = match Decider::from_request(Some(Channel::Chat)) {
        Ok(decider) => decider,
        Err(why) => {
            add_error(why);
            return Ok(BTreeMap::new());
        }
    };
    let card = quietly(|| room_message(facade, &room_id, seq))?;
    let Some(assist) = card.as_ref().and_then(|card| card.content.get("assist").cloned()) else {
        add_error(format!("there is no agent card {seq} in the room"));
        return Ok(BTreeMap::new());
    };
    let item_id = assist
        .get("itemId")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    let decision = param(parameters, "decision").unwrap_or_default();
    match assist.get("kind").and_then(Json::as_str) {
        Some("approval") => {
            let decision = match decision.as_str() {
                "approve" => Decision::Approve { arguments: None },
                "reject" => Decision::Reject {
                    pasted: Vec::new(),
                    feedback: param(parameters, "feedback").unwrap_or_default(),
                },
                other => {
                    add_error(format!(
                        "{other} is not a decision of a room card; it is approve or reject"
                    ));
                    return Ok(BTreeMap::new());
                }
            };
            // the card must be the approval's own: of this room
            let view = quietly(|| approval::load(facade, &item_id))?;
            let of_room = match &view {
                Some(view) => quietly(|| {
                    run::load_run(facade, &view.run_id)
                        .and_then(|run| run.map_or(Ok(None), |run| room_of(facade, &run)))
                })?
                .is_some_and(|room| room.room_id == room_id),
                None => false,
            };
            if !of_room {
                add_error("there is no such approval");
                return Ok(BTreeMap::new());
            }
            match approval::decide(&factory, &item_id, &decider, &decision) {
                Ok(decided) => Ok(out([("status", Value::string(decided.status.as_str()))])),
                Err(error) => {
                    error.record();
                    Ok(BTreeMap::new())
                }
            }
        }
        Some("question") => {
            let answer = Answer {
                choice: param(parameters, "choice"),
                values_json: param(parameters, "valuesJson"),
                text: param(parameters, "text").unwrap_or_default(),
            };
            match answer_question(&factory, facade, &decider, &room_id, seq, &assist, &answer) {
                Ok(status) => Ok(out([("status", Value::string(status))])),
                Err(problem) => {
                    add_error(problem);
                    Ok(BTreeMap::new())
                }
            }
        }
        _ => {
            add_error("this card takes no decision");
            Ok(BTreeMap::new())
        }
    }
}

/// `decide#MeshApproval`: approval `approvalId` decided by its confirmation number from a registered mesh address
/// (plans/archive/Chat-Mesh.md §4.5, §4.6): `decision` approve or reject, by the holder of the unlocked admin session
/// `meshAdminSessionId` ([`Decider::mesh`], which lapses with the session), on their own approval. The node's handler
/// calls it with authorization off; not remote and granted to nobody. Out: `status`.
fn decide_mesh_approval(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (Some(approval_id), Some(session_id), Some(factory)) = (
        param(parameters, "approvalId"),
        param(parameters, "meshAdminSessionId"),
        factory(),
    ) else {
        add_error("decide#MeshApproval needs approvalId and meshAdminSessionId");
        return Ok(BTreeMap::new());
    };
    // the node's handler alone: never a request (Tools' Service Run by an administrator), never a command over a mesh
    if moqui_core::web::current_request().is_some() {
        add_error("an approval is decided over a mesh only by its confirmation number");
        return Ok(BTreeMap::new());
    }
    let decider = match Decider::mesh(facade, &session_id) {
        Ok(decider) => decider,
        Err(why) => {
            add_error(why);
            return Ok(BTreeMap::new());
        }
    };
    // only an approval of a run that a line of the session's own address started
    let now = jiff::Timestamp::now().as_millisecond();
    let address = quietly(|| moqui_core::service::mesh_admin::session_holder(facade, &session_id, now))?
        .map(|(_, address)| address)
        .unwrap_or_default();
    let run_id = quietly(|| approval::load(facade, &approval_id))?
        .map(|view| view.run_id)
        .unwrap_or_default();
    let noted =
        !run_id.is_empty() && quietly(|| moqui_core::service::mesh_admin::run_noted(facade, &run_id, &address))?;
    if !noted {
        add_error("there is no such approval");
        return Ok(BTreeMap::new());
    }
    let decision = match param(parameters, "decision").as_deref() {
        Some("approve") => Decision::Approve { arguments: None },
        Some("reject") => Decision::Reject {
            pasted: Vec::new(),
            feedback: "Not approved from the mesh.".to_string(),
        },
        _ => {
            add_error("decide#MeshApproval takes approve or reject");
            return Ok(BTreeMap::new());
        }
    };
    match approval::decide(&factory, &approval_id, &decider, &decision) {
        Ok(decided) => Ok(out([("status", Value::string(decided.status.as_str()))])),
        Err(error) => {
            error.record();
            Ok(BTreeMap::new())
        }
    }
}
