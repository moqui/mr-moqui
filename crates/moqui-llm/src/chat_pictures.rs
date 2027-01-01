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

//! The pictures of a chat message that asks an agent ([`crate::chat`]; docs/ai/Assist.md "Chat agent members"): its own,
//! and those of the one message it refers to, which is the message it quotes, or the one a thread is on when the sender's
//! first message to the agent there is a reply in that thread. Never another picture of the room.
//!
//! The room's rules hold: the sender is in the room now, and no picture is taken of an encrypted, a disappearing or a
//! view-once message, of a removed one, of one past the room's retention, or of an outside sender's unless the room hands
//! agents those (`agentsReadExternal`). At most the composer's count and size of files (`assist@max-attachments`,
//! `@max-attachment-bytes`). What is left out is said to the model, which can tell the room.
//!
//! Each is stored as an attached image is ([`crate::images::store`]), as the sender's in their conversation, so later
//! calls send the same bytes, and it goes with the chat file it was made of. The text in a picture, its file's name and who
//! sent it are other people's words: the model reads them as untrusted.
//!
//! A model that reads no images is given none, and the room is told so once ([`tell_blind`]).

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::images::store::{self, Place};
use crate::prompt::{one_line, untrusted};
use crate::run::{self, quietly};
use crate::{int_of, text_of};

const EVENT: &str = "moqui.chat.ChatEvent";
const FILE: &str = "moqui.chat.ChatAttachment";
const ARTIFACT: &str = "moqui.agent.AgentArtifact";
const DAY: i64 = 86_400_000;
/// The characters of the message referred to that go with its pictures.
const QUOTED_CHARS: usize = 1000;
/// The sender's own reference of the line that says the model sees no images: a second send of it adds nothing.
const BLIND_REF: &str = "assist.no-vision";

/// The message that asks.
pub(crate) struct Asked<'a> {
    pub room_id: &'a str,
    pub seq: i64,
    pub sender: &'a str,
    pub agent_id: &'a str,
    pub conversation_id: Option<&'a str>,
}

/// What its pictures came to.
#[derive(Debug, Default)]
pub(crate) struct Given {
    /// The data of the message's `file` parts.
    pub parts: Vec<Json>,
    /// What the model reads of them, after the message.
    pub note: String,
    /// The model reads no images, and there were some.
    pub blind: bool,
}

/// One message whose pictures are asked about.
struct Source {
    row: EntityValue,
    files: Vec<EntityValue>,
    quoted: bool,
}

/// The pictures of the message `asked`, stored for its run; a failure is logged and the message goes without them.
pub(crate) fn of_message(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, asked: &Asked<'_>) -> Given {
    quietly(|| gather(factory, facade, asked)).unwrap_or_else(|error| {
        tracing::error!(
            "the pictures of chat message {}::{} were not read: {error}",
            asked.room_id,
            asked.seq
        );
        Given::default()
    })
}

fn gather(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, asked: &Asked<'_>) -> Result<Given, Error> {
    let room_id = asked.room_id;
    let one = |entity: &str, field: &str, id: Value| {
        facade
            .find(entity)?
            .eq("chatRoomId", Value::string(room_id))
            .eq(field, id)
            .disable_authz()
            .one()
    };
    let Some(room) = facade
        .find("moqui.chat.ChatRoom")?
        .eq("chatRoomId", Value::string(room_id))
        .disable_authz()
        .one()?
    else {
        return Ok(Given::default());
    };
    let Some(message) = one(EVENT, "eventSeq", Value::I64(asked.seq))? else {
        return Ok(Given::default());
    };
    if text_of(&room, "encrypted").as_deref() == Some("Y")
        || crate::chat::member_role(facade, room_id, asked.sender)?.is_none()
        || text_of(&message, "senderUserId").as_deref() != Some(asked.sender)
    {
        return Ok(Given::default());
    }
    let eligible_request = kept_back(&room, &message).is_none();
    // the message it quotes; else, for the first message of the conversation, the one its thread is on
    let referred = int_of(&message, "replyToEventSeq")
        .or_else(|| int_of(&message, "threadRootEventSeq").filter(|_| asked.conversation_id.is_none()));
    let mut sources = vec![(message, false)];
    if let Some(seq) = referred.filter(|seq| *seq != asked.seq) {
        sources.extend(one(EVENT, "eventSeq", Value::I64(seq))?.map(|row| (row, true)));
    }
    let mut given = Given::default();
    let mut notes: Vec<String> = Vec::new();
    let mut found: Vec<Source> = Vec::new();
    let documents = eligible_request
        && crate::chat::kept_from(facade, room_id)?.is_none()
        && agent_in_room(facade, room_id, asked.agent_id)?;
    for (row, quoted) in sources {
        let mut files = pictures_of(facade, room_id, &row)?;
        if !documents {
            files.retain(picture);
        }
        if files.is_empty() {
            continue;
        }
        match kept_back(&room, &row) {
            None => found.push(Source { row, files, quoted }),
            Some("") => {}
            Some(why) => notes.push(format!(
                "[{} came with a picture that you are not given: {why}. Say so if the answer needs it.]",
                if quoted {
                    "The message this one replies to"
                } else {
                    "This message"
                }
            )),
        }
    }
    let count = found
        .iter()
        .flat_map(|source| source.files.iter())
        .filter(|file| picture(file))
        .count();
    if count > 0 && !sees(factory, facade, asked.agent_id) {
        given.blind = true;
        notes.push(format!(
            "[It came with {count} {}, which you do not see: the model you work with reads no images. The room was told \
             once; say so in a few words only when the answer depends on them.]",
            if count == 1 { "picture" } else { "pictures" }
        ));
        for source in &mut found {
            source.files.retain(|f| !picture(f));
        }
        found.retain(|s| !s.files.is_empty());
    }
    let limits = crate::facade(factory).conf().assist.clone();
    let most = usize::try_from(limits.max_attachments).unwrap_or(usize::MAX);
    let place = Place {
        user_id: asked.sender,
        conversation_id: asked.conversation_id,
        run_id: None,
    };
    let mut left_out = 0;
    for source in &found {
        let mut names = Vec::new();
        for (at, file) in source.files.iter().enumerate() {
            let own_name = text_of(file, "fileName").unwrap_or_else(|| "picture".to_string());
            if given.parts.len() >= most {
                left_out += 1;
                continue;
            }
            if !picture(file) {
                let selection = json!({"kind":"chat", "roomId":room_id, "eventSeq":int_of(&source.row,"eventSeq"),
                    "askedEventSeq":asked.seq, "agentId":asked.agent_id, "chatAttachmentId":text_of(file,"chatAttachmentId")});
                if let Some(document) = document_file(factory, file) {
                    match crate::assist::documents::link(facade, asked.sender, &selection, &document.version) {
                        Ok(part) => given.parts.push(part),
                        Err(error) => tracing::error!("chat document could not be linked: {error}"),
                    }
                } else {
                    notes.push("[A file was unavailable or over the attachment limits.]".to_owned());
                }
                continue;
            }
            names.push(one_line(&own_name, 80));
            // another person's file is named by its place, and its own name stands with their words
            let name = if source.quoted {
                format!("picture {} of the message replied to", at + 1)
            } else {
                own_name
            };
            match take(factory, facade, &place, file, &name, limits.max_attachment_bytes) {
                Ok(part) => given.parts.push(part),
                Err(why) => notes.push(format!(
                    "[{}: not given to you, {why}]",
                    one_line(&name, 80).replace(['[', ']'], " ")
                )),
            }
        }
        if source.quoted && !names.is_empty() {
            notes.insert(0, referred_to(facade, &source.row, &names));
        }
    }
    if left_out > 0 {
        notes.push(format!(
            "[{left_out} more not given to you: a message brings at most {most} attachments. Say so.]"
        ));
    }
    given.note = notes.join("\n");
    Ok(given)
}

/// The files attached to a message, in their order; a sticker is none.
fn pictures_of(facade: &EntityFacade, room_id: &str, message: &EntityValue) -> Result<Vec<EntityValue>, Error> {
    let Some(seq) = int_of(message, "eventSeq") else {
        return Ok(Vec::new());
    };
    let files = facade
        .find(FILE)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(seq))
        .condition(moqui_db::sql::Condition::is_null("stickerOf"))
        .order_by("attachmentSeq", false)
        .disable_authz()
        .list()?;
    Ok(files.iter().cloned().collect())
}

fn picture(file: &EntityValue) -> bool {
    text_of(file, "renditionLocation").is_some()
        || text_of(file, "contentType").is_some_and(|s| s.to_ascii_lowercase().starts_with("image/"))
}

fn document_file(factory: &Arc<ExecutionContextFactory>, file: &EntityValue) -> Option<moqui_core::document::Source> {
    let mime = text_of(file, "contentType")?;
    let name = text_of(file, "fileName")?;
    if picture(file) {
        return None;
    }
    let bytes = crate::assist::files::document_bytes(factory.resource(), &text_of(file, "location")?, &mime).ok()?;
    let version = moqui_core::resource::blob::blob_id(&bytes);
    Some(moqui_core::document::Source {
        name,
        mime,
        version,
        bytes,
        film: None,
    })
}

fn agent_in_room(facade: &EntityFacade, room_id: &str, agent_id: &str) -> Result<bool, Error> {
    let Some(agent) = run::AgentDef::load(facade, agent_id)? else {
        return Ok(false);
    };
    if agent.disabled || !agent.serves(crate::prompt::Surface::Chat) {
        return Ok(false);
    }
    let Some(user) = agent.row.as_ref().and_then(|row| text_of(row, "chatUserId")) else {
        return Ok(false);
    };
    Ok(crate::chat::member_role(facade, room_id, &user)?.as_deref() == Some("CmrAgent"))
}

/// Chat links can only be minted by gather. Recheck both members, the request and
/// the original message, even for a reference already used on an earlier turn.
pub(crate) fn resolve_document(
    facade: &EntityFacade,
    user: &str,
    source: &Json,
    run: &crate::run::context::RunRef,
) -> Result<moqui_core::document::Source, &'static str> {
    let factory = crate::tools::apps::factory().map_err(|_| "unavailable")?;
    quietly(|| -> Option<_> {
        let room_id = source["roomId"].as_str()?;
        let conversation = facade
            .find(run::CONVERSATION)
            .ok()?
            .eq("conversationId", Value::string(&run.conversation_id))
            .disable_authz()
            .one()
            .ok()??;
        let agent = source["agentId"].as_str()?;
        if text_of(&conversation, "chatRoomId").as_deref() != Some(room_id)
            || text_of(&conversation, "agentId").as_deref() != Some(agent)
            || text_of(&conversation, "userId").as_deref() != Some(user)
            || crate::chat::member_role(facade, room_id, user).ok()?? == "CmrAgent"
            || !agent_in_room(facade, room_id, agent).ok()?
            || crate::chat::kept_from(facade, room_id).ok()?.is_some()
        {
            return None;
        }
        let room = facade
            .find("moqui.chat.ChatRoom")
            .ok()?
            .eq("chatRoomId", Value::string(room_id))
            .disable_authz()
            .one()
            .ok()??;
        if text_of(&room, "encrypted").as_deref() == Some("Y") {
            return None;
        }
        let event = |seq| {
            facade
                .find(EVENT)
                .ok()?
                .eq("chatRoomId", Value::string(room_id))
                .eq("eventSeq", Value::I64(seq))
                .disable_authz()
                .one()
                .ok()?
        };
        let seq = source["eventSeq"].as_i64()?;
        let asked = source["askedEventSeq"].as_i64()?;
        let request = event(asked)?;
        if text_of(&request, "senderUserId").as_deref() != Some(user) || kept_back(&room, &request).is_some() {
            return None;
        }
        let message = if asked == seq {
            request
        } else {
            if int_of(&request, "replyToEventSeq").or_else(|| int_of(&request, "threadRootEventSeq")) != Some(seq) {
                return None;
            }
            event(seq)?
        };
        if kept_back(&room, &message).is_some() {
            return None;
        }
        let file = pictures_of(facade, room_id, &message)
            .ok()?
            .into_iter()
            .find(|file| text_of(file, "chatAttachmentId").as_deref() == source["chatAttachmentId"].as_str())?;
        document_file(&factory, &file)
    })
    .ok_or("unavailable")
}

/// Why no agent gets the pictures of a message under the room's rules: for the model, or empty when it is told nothing.
fn kept_back(room: &EntityValue, message: &EntityValue) -> Option<&'static str> {
    let is = |row: &EntityValue, field: &str| text_of(row, field).as_deref() == Some("Y");
    if text_of(message, "eventTypeEnumId").as_deref() != Some("CetMessage")
        || text_of(message, "redactedDate").is_some()
        || is(message, "encrypted")
    {
        return Some("");
    }
    if is(message, "viewOnce") {
        return Some("it is to be viewed once");
    }
    if message
        .get("expireDate")
        .is_some_and(|date| !moqui_lib::object::is_empty(date))
    {
        return Some("the message disappears");
    }
    // a message past the room's retention is as good as gone, though the daily clean has not come to it
    let kept_for = int_of(room, "retentionDays").filter(|days| *days > 0);
    let sent = message.get("sentDate").and_then(crate::millis_of);
    if kept_for.is_some_and(|days| sent.is_none_or(|sent| sent < run::now_millis() - days * DAY)) {
        return Some("");
    }
    if text_of(message, "senderUserId").is_none() && !is(room, "agentsReadExternal") {
        return Some("it is from someone outside, and this room keeps those from agents");
    }
    None
}

/// Whether the agent's model is sent images; one that cannot be told is taken as seeing, and the call's own line says
/// what became of them.
fn sees(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, agent_id: &str) -> bool {
    let Ok(Some(agent)) = run::AgentDef::load(facade, agent_id) else {
        return true;
    };
    let registry = crate::facade(factory).registry(facade);
    run::model::of_agent(&registry, &agent, None).map_or(true, |target| target.sees_images())
}

/// Store the picture in `file` for the run; its part's data, or why not, for the model.
fn take(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    place: &Place<'_>,
    file: &EntityValue,
    name: &str,
    max_bytes: u64,
) -> Result<Json, String> {
    let file_id = text_of(file, "chatAttachmentId").unwrap_or_default();
    let unread = |error: &dyn std::fmt::Display| {
        tracing::error!("the picture {file_id} of a chat message was not given to the agent: {error}");
        "it could not be read".to_string()
    };
    let too_large = || format!("it is larger than {} MB", (max_bytes / 1_048_576).max(1));
    // a HEIC's JPEG, as the room shows it
    let rendition = text_of(file, "renditionLocation");
    let size = int_of(file, "fileSize").and_then(|size| u64::try_from(size).ok());
    if rendition.is_none() && size.is_some_and(|size| size > max_bytes) {
        return Err(too_large());
    }
    let location = rendition.or_else(|| text_of(file, "location")).unwrap_or_default();
    let bytes = quietly(|| factory.resource().location_bytes(&location))
        .map_err(|error| unread(&error))?
        .ok_or_else(|| unread(&"its file is missing"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_large());
    }
    let image = store::store_of_chat(factory.resource(), facade, place, &file_id, name, &bytes)
        .map_err(|error| unread(&error))?;
    Ok(json!({
        "attachmentId": image.artifact_id,
        "ref": image.reference(),
        "fileName": image.name,
        "mediaType": image.media_type,
        "size": image.size,
        "readable": false,
        "image": image,
    }))
}

/// The message referred to, whose pictures are another person's: who sent it, what it says and its files' names.
fn referred_to(facade: &EntityFacade, message: &EntityValue, names: &[String]) -> String {
    let from = text_of(message, "senderUserId").map_or_else(
        || "someone outside".to_string(),
        |user| crate::chat::display_name(facade, &user),
    );
    let said = text_of(message, "bodyText").unwrap_or_default();
    let said = crate::tools::format::cut(said.trim(), QUOTED_CHARS);
    format!(
        "The message it replies to, with its pictures: {}",
        untrusted(
            "chat",
            &format!("{}: {said} [files: {}]", one_line(&from, 60), names.join(", "))
        )
    )
}

/// Tie the pictures `parts` to the run their message started or went to: they go with its conversation, and its answer
/// names them ([`names_of_run`]).
pub(crate) fn bind(facade: &EntityFacade, parts: &[Json], started: &run::Started) {
    for id in parts.iter().filter_map(|part| part["attachmentId"].as_str()) {
        let bound = quietly(|| {
            run::in_tx(facade, || {
                facade
                    .find(ARTIFACT)?
                    .eq("agentArtifactId", Value::string(id))
                    .disable_authz()
                    .update_all([
                        ("conversationId".to_string(), Value::string(&started.conversation_id)),
                        ("agentRunId".to_string(), Value::string(&started.run_id)),
                    ])
            })
        });
        if let Err(error) = bound {
            tracing::error!("the picture {id} was not tied to agent run {}: {error}", started.run_id);
        }
    }
}

/// The pictures `parts` of a message that started nothing go.
pub(crate) fn forget(factory: &ExecutionContextFactory, facade: &EntityFacade, parts: &[Json]) {
    let ids: Vec<&str> = parts.iter().filter_map(|part| part["attachmentId"].as_str()).collect();
    store::forget(factory.resource(), facade, &ids);
}

/// Each is `{name}` with its `chatAttachmentId`, by which the name goes with the file (ChatServices remove#AttachmentFile),
/// or with `screen` for the screen that person shared.
pub(crate) fn names_of_run(facade: &EntityFacade, run_id: &str) -> Vec<Json> {
    let named = quietly(|| -> Result<Vec<Json>, Error> {
        let files: Vec<Value> = facade
            .find(ARTIFACT)?
            .eq("agentRunId", Value::string(run_id))
            .condition(moqui_db::sql::Condition::is_not_null("chatAttachmentId"))
            .order_by("agentArtifactId", false)
            .disable_authz()
            .list()?
            .iter()
            .filter_map(|row| text_of(row, "chatAttachmentId"))
            .map(Value::string)
            .collect();
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let rows = facade
            .find(FILE)?
            .condition(moqui_db::sql::Condition::is_in("chatAttachmentId", files))
            .order_by("chatAttachmentId", false)
            .disable_authz()
            .list()?;
        Ok(rows
            .iter()
            .map(|row| {
                let name = text_of(row, "fileName").unwrap_or_default();
                json!({"name": one_line(&name, 80), "chatAttachmentId": text_of(row, "chatAttachmentId")})
            })
            .collect())
    });
    let mut named = named.unwrap_or_else(|error| {
        tracing::error!("the pictures of agent run {run_id} were not read, so its answer names none: {error}");
        Vec::new()
    });
    named.extend(crate::call_look::names_of_run(facade, run_id));
    named
}

/// Say in the room that the agent's model reads no images: once in a room, whoever sends how many pictures.
pub(crate) fn tell_blind(room_id: &str, agent_user_id: &str, thread_root: Option<i64>) {
    let text = "I was sent a picture, but the model I work with does not see images, so I go by the text. An \
                administrator can choose one that sees, or turn on its vision, in System > LLM > Models.";
    let parameters = json!({"chatRoomId": room_id, "senderUserId": agent_user_id, "body": crate::chat::html_of(text),
        "threadRootEventSeq": thread_root, "clientRef": BLIND_REF});
    if let Err(error) = quietly(|| crate::chat::chat_call("send#Message", &parameters)) {
        tracing::error!("agent {agent_user_id} could not say in chat room {room_id} that it sees no images: {error}");
    }
}

#[cfg(test)]
#[path = "chat_pictures_tests.rs"]
mod tests;
