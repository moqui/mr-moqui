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

//! Guest share (plan 08 §10, P8s): the owner shares one thread with one browser. The guest reads a filtered
//! projection and may leave one draft message; only the owner turns a draft into a run.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{thread_owner, Refusal, GUEST_MESSAGE, MESSAGE, PART, SHARE};
use crate::automation::{random_hex, same, sha256_hex};
use crate::support::{in_tx, json_of, json_text, millis_of, stamp, text_of};

/// How long an unredeemed link lives.
pub const INVITE_TTL_MS: i64 = 7 * 24 * 3_600_000;
/// How long a redeemed share stays bound to its browser.
pub const SESSION_TTL_MS: i64 = 24 * 3_600_000;
pub const DRAFT_MAX: usize = 20_000;
/// What a guest sees in place of output it may not read.
pub const PLACEHOLDER: &str = "hidden";

fn sharing_enabled(facade: &EntityFacade) -> bool {
    crate::settings::server_value(facade, "guestSharingEnabled").as_bool() == Some(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    pub share_id: String,
    /// `<shareId>.<secret>`; shown once.
    pub token: String,
}

/// Share a thread. Only its owner may, and only when `guestSharingEnabled`. A new share ends the thread's earlier one.
///
/// # Errors
///
/// A database error.
pub fn create(
    facade: &EntityFacade,
    owner: &str,
    conversation_id: &str,
    now: i64,
) -> Result<Result<Created, Refusal>, Error> {
    if !sharing_enabled(facade) {
        return Ok(Err(Refusal::Disabled));
    }
    if thread_owner(facade, conversation_id)?.as_deref() != Some(owner) {
        return Ok(Err(Refusal::Forbidden));
    }
    in_tx(facade, SHARE, || {
        let live = facade
            .find(SHARE)?
            .eq("conversationId", Value::string(conversation_id))
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values();
        for mut row in live.into_iter().filter(|r| millis_of(r, "endedDate").is_none()) {
            row.set("endedDate", stamp(now));
            row.set("endReason", Value::string("replaced"));
            row.update(facade)?;
        }
        let id = format!("gs{}", random_hex(8)?);
        let secret = random_hex(16)?;
        let mut row = facade.make_value(SHARE)?;
        row.set("shareId", Value::string(&id));
        row.set("conversationId", Value::string(conversation_id));
        row.set("ownerUserId", Value::string(owner));
        row.set("tokenHash", Value::string(sha256_hex(secret.as_bytes())));
        row.set("createdDate", stamp(now));
        row.set("expireDate", stamp(now + INVITE_TTL_MS));
        row.create(facade)?;
        Ok(Ok(Created {
            token: format!("{id}.{secret}"),
            share_id: id,
        }))
    })
}

fn share(facade: &EntityFacade, id: &str, lock: bool) -> Result<Option<EntityValue>, Error> {
    facade
        .find(SHARE)?
        .eq("shareId", Value::string(id))
        .for_update(lock)
        .disable_authz()
        .one()
}

fn live(row: &EntityValue, now: i64) -> Result<(), Refusal> {
    if millis_of(row, "endedDate").is_some() {
        return Err(Refusal::Revoked);
    }
    if millis_of(row, "expireDate").is_none_or(|e| e <= now) {
        return Err(Refusal::Expired);
    }
    Ok(())
}

/// Redeem a link in one browser. The same browser may open it again; any other browser gets `Spent`.
///
/// # Errors
///
/// A database error.
pub fn redeem(
    facade: &EntityFacade,
    token: &str,
    browser_key: &str,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    let Some((id, secret)) = token.split_once('.') else {
        return Ok(Err(Refusal::NotFound));
    };
    if !sharing_enabled(facade) {
        return Ok(Err(Refusal::Disabled));
    }
    in_tx(facade, SHARE, || {
        let Some(mut row) = share(facade, id, true)? else {
            return Ok(Err(Refusal::NotFound));
        };
        let stored = text_of(&row, "tokenHash").unwrap_or_default();
        if !same(stored.as_bytes(), sha256_hex(secret.as_bytes()).as_bytes()) {
            return Ok(Err(Refusal::NotFound));
        }
        if let Err(refusal) = live(&row, now) {
            return Ok(Err(refusal));
        }
        let browser = sha256_hex(browser_key.as_bytes());
        if let Some(bound) = text_of(&row, "browserKeyHash") {
            return Ok(if same(bound.as_bytes(), browser.as_bytes()) {
                Ok(id.to_string())
            } else {
                Err(Refusal::Spent)
            });
        }
        row.set("redeemedDate", stamp(now));
        row.set("browserKeyHash", Value::string(browser));
        row.set("expireDate", stamp(now + SESSION_TTL_MS));
        row.update(facade)?;
        Ok(Ok(id.to_string()))
    })
}

/// The share a guest browser holds, live and bound to that browser.
fn guest_share(
    facade: &EntityFacade,
    share_id: &str,
    browser_key: &str,
    now: i64,
) -> Result<Result<EntityValue, Refusal>, Error> {
    let Some(row) = share(facade, share_id, false)? else {
        return Ok(Err(Refusal::NotFound));
    };
    let bound = text_of(&row, "browserKeyHash").unwrap_or_default();
    if !same(bound.as_bytes(), sha256_hex(browser_key.as_bytes()).as_bytes()) {
        return Ok(Err(Refusal::Forbidden));
    }
    Ok(live(&row, now).map(|()| row))
}

/// A part the guest may not read: tool calls and results, reasoning, and anything the run marked run-only.
fn hidden(message: &EntityValue, part: &EntityValue) -> bool {
    let kind = text_of(part, "partKindEnumId").unwrap_or_default();
    let run_only = |row: &EntityValue| json_of(row, "metadataJson")["runOnly"].as_bool() == Some(true);
    !matches!(kind.as_str(), "AgpkText" | "AgpkFile") || run_only(message) || run_only(part)
}

fn messages(facade: &EntityFacade, conversation_id: &str) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(MESSAGE)?
        .eq("conversationId", Value::string(conversation_id))
        .order_by("messageSeq", false)
        .disable_authz()
        .list()?
        .into_values())
}

fn parts(facade: &EntityFacade, message_id: &str) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(PART)?
        .eq("agentMessageId", Value::string(message_id))
        .order_by("partSeq", false)
        .disable_authz()
        .list()?
        .into_values())
}

/// The thread as the guest sees it. Denied parts keep their place as a placeholder, so the guest sees that work
/// happened but not what it was.
///
/// # Errors
///
/// A database error.
pub fn projection(
    facade: &EntityFacade,
    share_id: &str,
    browser_key: &str,
    now: i64,
) -> Result<Result<Vec<serde_json::Value>, Refusal>, Error> {
    let row = match guest_share(facade, share_id, browser_key, now)? {
        Ok(row) => row,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let mut out = Vec::new();
    for message in messages(facade, &text_of(&row, "conversationId").unwrap_or_default())? {
        let id = text_of(&message, "agentMessageId").unwrap_or_default();
        let mut shown = Vec::new();
        for part in parts(facade, &id)? {
            if hidden(&message, &part) {
                shown.push(json!({ "kind": PLACEHOLDER }));
            } else if text_of(&part, "partKindEnumId").as_deref() == Some("AgpkFile") {
                shown.push(json!({
                    "kind": "file",
                    "fileName": text_of(&part, "fileName"),
                    "partSeq": text_of(&part, "partSeq"),
                }));
            } else {
                shown.push(json!({ "kind": "text", "text": text_of(&part, "textValue") }));
            }
        }
        out.push(json!({ "messageId": id, "role": text_of(&message, "role"), "parts": shown }));
    }
    Ok(Ok(out))
}

/// The stored location of an attachment the guest may read; `NotFound` for any part outside the share or hidden.
///
/// # Errors
///
/// A database error.
pub fn attachment(
    facade: &EntityFacade,
    share_id: &str,
    browser_key: &str,
    message_id: &str,
    part_seq: &str,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    let row = match guest_share(facade, share_id, browser_key, now)? {
        Ok(row) => row,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let message = facade
        .find(MESSAGE)?
        .eq("agentMessageId", Value::string(message_id))
        .disable_authz()
        .one()?;
    let Some(message) = message.filter(|m| text_of(m, "conversationId") == text_of(&row, "conversationId")) else {
        return Ok(Err(Refusal::NotFound));
    };
    let part = parts(facade, message_id)?
        .into_iter()
        .find(|p| text_of(p, "partSeq").as_deref() == Some(part_seq));
    Ok(part
        .filter(|p| text_of(p, "partKindEnumId").as_deref() == Some("AgpkFile") && !hidden(&message, p))
        .and_then(|p| text_of(&p, "fileLocation"))
        .ok_or(Refusal::NotFound))
}

/// May this guest browser receive the stream of `conversation_id`? Only the shared thread, while the share lives.
///
/// # Errors
///
/// A database error.
pub fn stream_scope(
    facade: &EntityFacade,
    share_id: &str,
    browser_key: &str,
    conversation_id: &str,
    now: i64,
) -> Result<bool, Error> {
    Ok(guest_share(facade, share_id, browser_key, now)?
        .is_ok_and(|row| text_of(&row, "conversationId").as_deref() == Some(conversation_id)))
}

/// Leave a draft for the owner. One pending draft at a time.
///
/// # Errors
///
/// A database error.
pub fn submit(
    facade: &EntityFacade,
    share_id: &str,
    browser_key: &str,
    text: &str,
    attachments: &[String],
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    if text.trim().is_empty() || text.len() > DRAFT_MAX {
        return Ok(Err(Refusal::Invalid("text")));
    }
    if let Err(refusal) = guest_share(facade, share_id, browser_key, now)? {
        return Ok(Err(refusal));
    }
    in_tx(facade, GUEST_MESSAGE, || {
        let open = facade
            .find(GUEST_MESSAGE)?
            .eq("shareId", Value::string(share_id))
            .eq("statusId", Value::string("pending"))
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values();
        if !open.is_empty() {
            return Ok(Err(Refusal::Conflict));
        }
        let id = format!("gm{}", random_hex(8)?);
        let mut row = facade.make_value(GUEST_MESSAGE)?;
        row.set("guestMessageId", Value::string(&id));
        row.set("shareId", Value::string(share_id));
        row.set("messageText", Value::string(text));
        row.set("attachmentsJson", Value::string(json_text(&json!(attachments))));
        row.set("statusId", Value::string("pending"));
        row.set("receivedDate", stamp(now));
        row.create(facade)?;
        Ok(Ok(id))
    })
}

/// The draft and its share, for the owner.
fn owned_draft(
    facade: &EntityFacade,
    owner: &str,
    guest_message_id: &str,
    lock: bool,
) -> Result<Result<(EntityValue, EntityValue), Refusal>, Error> {
    let Some(draft) = facade
        .find(GUEST_MESSAGE)?
        .eq("guestMessageId", Value::string(guest_message_id))
        .for_update(lock)
        .disable_authz()
        .one()?
    else {
        return Ok(Err(Refusal::NotFound));
    };
    let Some(row) = share(facade, &text_of(&draft, "shareId").unwrap_or_default(), false)? else {
        return Ok(Err(Refusal::NotFound));
    };
    if text_of(&row, "ownerUserId").as_deref() != Some(owner) {
        return Ok(Err(Refusal::Forbidden));
    }
    Ok(Ok((draft, row)))
}

/// Send a draft as the owner's message. The command ID is fixed by the draft, so a repeated Send starts one run.
///
/// # Errors
///
/// A database error.
pub fn send(
    facade: &EntityFacade,
    owner: &str,
    guest_message_id: &str,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    let (draft, row) = match owned_draft(facade, owner, guest_message_id, false)? {
        Ok(found) => found,
        Err(refusal) => return Ok(Err(refusal)),
    };
    match text_of(&draft, "statusId").as_deref() {
        Some("pending") => {}
        Some("sent") => return Ok(text_of(&draft, "runId").ok_or(Refusal::Decided)),
        _ => return Ok(Err(Refusal::Decided)),
    }
    let command = json!({
        "type": "message.dispatch",
        "commandId": format!("gm-{guest_message_id}"),
        "threadId": text_of(&row, "conversationId"),
        "text": text_of(&draft, "messageText"),
        "dispatchMode": "queue_after_active",
    });
    let receipt = match crate::command::dispatch(facade, owner, &command, false) {
        Ok(receipt) => receipt,
        Err(_) => return Ok(Err(Refusal::Conflict)),
    };
    let run_id = receipt.result["runId"].as_str().unwrap_or_default().to_string();
    in_tx(facade, GUEST_MESSAGE, || {
        let Ok((mut draft, _)) = owned_draft(facade, owner, guest_message_id, true)? else {
            return Ok(Err(Refusal::NotFound));
        };
        if text_of(&draft, "statusId").as_deref() == Some("pending") {
            draft.set("statusId", Value::string("sent"));
            draft.set("decidedDate", stamp(now));
            draft.set("runId", Value::string(&run_id));
            draft.update(facade)?;
        }
        Ok(Ok(run_id.clone()))
    })
}

/// Dismiss a draft. It starts no run.
///
/// # Errors
///
/// A database error.
pub fn dismiss(
    facade: &EntityFacade,
    owner: &str,
    guest_message_id: &str,
    now: i64,
) -> Result<Result<(), Refusal>, Error> {
    in_tx(facade, GUEST_MESSAGE, || {
        let (mut draft, _) = match owned_draft(facade, owner, guest_message_id, true)? {
            Ok(found) => found,
            Err(refusal) => return Ok(Err(refusal)),
        };
        match text_of(&draft, "statusId").as_deref() {
            Some("pending") => {}
            Some("dismissed") => return Ok(Ok(())),
            _ => return Ok(Err(Refusal::Decided)),
        }
        draft.set("statusId", Value::string("dismissed"));
        draft.set("decidedDate", stamp(now));
        draft.update(facade)?;
        Ok(Ok(()))
    })
}

/// End a share. The guest's reads and streams stop at once.
///
/// # Errors
///
/// A database error.
pub fn end(facade: &EntityFacade, owner: &str, share_id: &str, now: i64) -> Result<Result<(), Refusal>, Error> {
    in_tx(facade, SHARE, || {
        let Some(mut row) = share(facade, share_id, true)? else {
            return Ok(Err(Refusal::NotFound));
        };
        if text_of(&row, "ownerUserId").as_deref() != Some(owner) {
            return Ok(Err(Refusal::Forbidden));
        }
        if millis_of(&row, "endedDate").is_none() {
            row.set("endedDate", stamp(now));
            row.set("endReason", Value::string("ended"));
            row.update(facade)?;
        }
        Ok(Ok(()))
    })
}
