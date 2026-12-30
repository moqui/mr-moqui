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

//! The history's own calls (plans/archive/LLM-A2A-Assist2.md AS24): `renameConversation`, `attachConversation` and
//! `exportConversation`, each on the caller's own conversation only (another's is 404, as `Caller::conversation`).

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::object::Value;
use serde_json::json;

use super::{Answer, Caller, DrawerError, Params};
use crate::run::{self, in_tx, quietly};
use crate::{millis_of, text_of};

/// The longest title a rename keeps, and the longest record id an attach takes.
const MAX_TITLE_CHARS: usize = 200;
const MAX_RECORD_ID_CHARS: usize = 255;

/// Set fields of the user's conversation `conversation_id` in one transaction.
fn update(facade: &EntityFacade, conversation_id: &str, fields: &[(&str, Value)]) -> Result<(), DrawerError> {
    quietly(|| {
        in_tx(facade, || {
            let Some(mut row) = facade
                .find(run::CONVERSATION)?
                .eq("conversationId", Value::string(conversation_id))
                .for_update(true)
                .disable_authz()
                .one()?
            else {
                return Ok(());
            };
            for (name, value) in fields {
                row.set(*name, value.clone());
            }
            row.update(facade)
        })
    })?;
    Ok(())
}

/// `POST renameConversation`: the user's conversation (`conversationId`) gets `title` (one line, at most 200
/// characters); its first message no longer names it, since `note_text` fills only an empty title.
/// `{"conversationId", "title"}`.
pub(super) fn rename(caller: &Caller, params: &Params) -> Answer {
    let conversation_id = params.required("conversationId")?;
    caller.conversation(&conversation_id)?;
    let title = crate::prompt::one_line(&params.required("title")?, MAX_TITLE_CHARS);
    if title.trim().is_empty() {
        return Err(DrawerError::invalid("a title needs some text"));
    }
    update(&caller.facade, &conversation_id, &[("title", Value::string(&title))])?;
    Ok(json!({"conversationId": conversation_id, "title": title}))
}

/// `POST attachConversation`: the user's conversation (`conversationId`) bound to a record (`recordEntityName`, an
/// entity, and `recordId`), as the drawer's page names it, so `GET conversations` with `filter=record` finds it; with
/// `attach` false the binding is taken off. Only the user's own list reads it, so nothing of the record is shown here.
/// `{"conversationId", "recordEntityName", "recordId"}`.
pub(super) fn attach(caller: &Caller, params: &Params) -> Answer {
    let conversation_id = params.required("conversationId")?;
    caller.conversation(&conversation_id)?;
    if !params.flag("attach").unwrap_or(true) {
        update(
            &caller.facade,
            &conversation_id,
            &[("recordEntityName", Value::Null), ("recordId", Value::Null)],
        )?;
        return Ok(json!({"conversationId": conversation_id, "recordEntityName": null, "recordId": null}));
    }
    let entity_name = params.required("recordEntityName")?;
    let record_id = params.required("recordId")?;
    if caller.facade.make_value(&entity_name).is_err() {
        return Err(DrawerError::invalid(format!("{entity_name} is not an entity")));
    }
    if record_id.chars().count() > MAX_RECORD_ID_CHARS {
        return Err(DrawerError::invalid(format!(
            "a record id is at most {MAX_RECORD_ID_CHARS} characters"
        )));
    }
    update(
        &caller.facade,
        &conversation_id,
        &[
            ("recordEntityName", Value::string(&entity_name)),
            ("recordId", Value::string(&record_id)),
        ],
    )?;
    Ok(json!({"conversationId": conversation_id, "recordEntityName": entity_name, "recordId": record_id}))
}

/// A stored time as `2026-12-02 10:15 UTC`, else empty.
fn when(row: &EntityValue, field: &str) -> String {
    row.get(field)
        .and_then(millis_of)
        .and_then(|millis| jiff::Timestamp::from_millisecond(millis).ok())
        .map(|stamp| stamp.strftime("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_default()
}

/// An approval's status for a reader: `AgaApproved` → `Approved`, `AgaHandedOff` → `Handed off`.
fn status_words(status: &str) -> String {
    let bare = status.strip_prefix("Aga").unwrap_or(status);
    let mut out = String::new();
    for (index, ch) in bare.chars().enumerate() {
        if index > 0 && ch.is_ascii_uppercase() {
            out.push(' ');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// The lines of an approval: what it was for and how it was decided; never its arguments (which may hold a secret).
fn approval_line(approval: &EntityValue) -> String {
    let target = text_of(approval, "targetName").unwrap_or_default();
    let kind = text_of(approval, "targetKind").unwrap_or_default();
    let status = status_words(&text_of(approval, "statusId").unwrap_or_default());
    let mut line = format!("> **Approval** · {kind} `{target}`: {status}");
    if let Some(user) = text_of(approval, "decidedByUserId") {
        line.push_str(&format!(" by {user}"));
    }
    let decided = when(approval, "decisionDate");
    if !decided.is_empty() {
        line.push_str(&format!(", {decided}"));
    }
    if let Some(feedback) = text_of(approval, "reason") {
        line.push_str(&format!(": {}", crate::prompt::one_line(&feedback, 500)));
    }
    line
}

/// The Markdown transcript of a conversation: its title, then each message's text in order (the user's turns and the
/// agent's answers and the names of attached files, no reasoning, tool calls or tool results) with what was said aloud
/// between them, each run's approvals after its last message.
pub(crate) fn transcript(facade: &EntityFacade, conversation: &EntityValue) -> Result<String, DrawerError> {
    let conversation_id = text_of(conversation, "conversationId").unwrap_or_default();
    let messages = quietly(|| {
        facade
            .find(run::MESSAGE)?
            .eq("conversationId", Value::string(&conversation_id))
            .order_by("messageSeq", false)
            .disable_authz()
            .list()
    })?;
    let messages: Vec<EntityValue> = messages.values().to_vec();
    let run_ids: Vec<Value> = messages
        .iter()
        .filter_map(|row| text_of(row, "agentRunId"))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(Value::string)
        .collect();
    let approvals = if run_ids.is_empty() {
        Vec::new()
    } else {
        quietly(|| {
            facade
                .find(crate::approval::APPROVAL)?
                .condition(moqui_db::sql::Condition::is_in("agentRunId", run_ids))
                .order_by("requestedDate", false)
                .disable_authz()
                .list()
        })?
        .values()
        .to_vec()
    };
    let mut out = vec![format!(
        "# {}",
        text_of(conversation, "title").unwrap_or_else(|| "Conversation".to_string())
    )];
    // the agent as the user knows it: their own name for Assist on the drawer and the terminal (crate::name)
    let surface = text_of(conversation, "surfaceEnumId")
        .and_then(|surface| crate::prompt::Surface::parse(&surface))
        .unwrap_or_default();
    let agent_name = crate::name::assistant_name(
        &text_of(conversation, "agentId").unwrap_or_default(),
        &text_of(conversation, "userId").unwrap_or_default(),
        surface,
    );
    let mut aloud = super::spoken::shown(facade, &conversation_id).into_iter().peekable();
    let said = |line: serde_json::Value| {
        let who = if line["by"] == "user" {
            "You"
        } else {
            agent_name.as_str()
        };
        format!("**{who}**, aloud\n\n{}", line["text"].as_str().unwrap_or_default())
    };
    for (index, message) in messages.iter().enumerate() {
        let seq = crate::int_of(message, "messageSeq").unwrap_or(0);
        while let Some(line) = aloud.next_if(|line| line["afterSeq"].as_i64().unwrap_or(0) < seq) {
            out.push(said(line));
        }
        let message_id = text_of(message, "agentMessageId").unwrap_or_default();
        let parts = quietly(|| {
            facade
                .find(run::PART)?
                .eq("agentMessageId", Value::string(&message_id))
                .order_by("partSeq", false)
                .disable_authz()
                .list()
        })?;
        let mut text: Vec<String> = parts
            .values()
            .iter()
            .filter(|part| text_of(part, "partKindEnumId").as_deref() == Some("AgpkText"))
            .filter_map(|part| text_of(part, "textValue"))
            .filter(|text| !text.trim().is_empty())
            .collect();
        // an attached file, an image too, is named: the transcript is text
        let files = parts
            .values()
            .iter()
            .filter(|part| text_of(part, "partKindEnumId").as_deref() == Some("AgpkFile"))
            .filter_map(|part| text_of(part, "fileName"))
            .map(|name| format!("> **Attached** · {}", crate::prompt::one_line(&name, 200)));
        text.extend(files);
        let note = text_of(message, "role").as_deref() == Some(run::mode_note::ROLE);
        if note && text_of(message, "metadataJson").is_some_and(|text| crate::agent_watch::tell::wakes(&text)) {
            out.push("> **A change it watches for** started this turn".to_string());
        }
        if !text.is_empty() && !note {
            let who = if text_of(message, "role").as_deref() == Some("user") {
                "You"
            } else {
                agent_name.as_str()
            };
            let date = when(message, "createdDate");
            let head = if date.is_empty() {
                format!("**{who}**")
            } else {
                format!("**{who}** · {date}")
            };
            out.push(format!("{head}\n\n{}", text.join("\n\n")));
        }
        // a run's approvals after its last message
        let run_id = text_of(message, "agentRunId");
        let last_of_run = run_id.is_some()
            && messages
                .get(index + 1)
                .is_none_or(|next| text_of(next, "agentRunId") != run_id);
        if last_of_run {
            for approval in approvals.iter().filter(|row| text_of(row, "agentRunId") == run_id) {
                out.push(approval_line(approval));
            }
        }
    }
    out.extend(aloud.map(said));
    Ok(out.join("\n\n") + "\n")
}

/// `POST exportConversation`: the user's conversation (`conversationId`) as Markdown ([`transcript`]), for the drawer
/// to download. `{"conversationId", "fileName", "markdown"}`.
pub(super) fn export(caller: &Caller, params: &Params) -> Answer {
    let conversation_id = params.required("conversationId")?;
    let conversation = caller.conversation(&conversation_id)?;
    let markdown = transcript(&caller.facade, &conversation)?;
    let stem: String = text_of(&conversation, "title")
        .unwrap_or_else(|| conversation_id.clone())
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|piece| !piece.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let stem: String = stem.chars().take(60).collect();
    let file_name = format!(
        "{}.md",
        if stem.is_empty() {
            "conversation".to_string()
        } else {
            stem
        }
    );
    Ok(json!({"conversationId": conversation_id, "fileName": file_name, "markdown": markdown}))
}

#[cfg(test)]
mod tests {
    use super::status_words;

    #[test]
    fn an_approval_status_reads_as_words() {
        assert_eq!(status_words("AgaApproved"), "Approved");
        assert_eq!(status_words("AgaHandedOff"), "Handed off");
        assert_eq!(status_words("AgaUnknownOutcome"), "Unknown outcome");
    }
}
