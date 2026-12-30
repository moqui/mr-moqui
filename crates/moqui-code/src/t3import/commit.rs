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

//! Commit checked threads (plan 21 §12 steps 6, 9 and 13). Each thread commits with its receipt in one transaction.
//! Source timestamps become history; destination sequences follow source order. Text that looks like a secret is
//! withheld before it can reach an agent (plan 32 §5). Native sessions stay detached: the receipt records the native
//! ID, and a resume must bind it later.

use std::collections::BTreeMap;

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::state::SourceThread;
use super::transcript::Transcript;
use super::{Refusal, RECEIPT};
use crate::delegate::grant::Principal;
use crate::shell::{CONVERSATION, CONVERSATION_USER, SURFACE};
use crate::support::{in_tx, json_text, stamp, text_of};

pub const WITHHELD: &str = "[withheld on import: this text looks like a secret]";
const TITLE_MAX: usize = 255;

/// Where the import goes.
#[derive(Debug, Clone)]
pub struct Target<'a> {
    /// A stable key of the source installation.
    pub environment_key: &'a str,
    pub owner: &'a str,
    pub provider_instance_id: &'a str,
    /// Source project ID to destination project ID.
    pub project_map: &'a BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Committed(String),
    Reused(String),
    Skipped(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// `(kind, source ID, outcome)` in source order.
    pub items: Vec<(String, String, Outcome)>,
    pub messages: usize,
    pub withheld: usize,
}

impl Report {
    #[must_use]
    pub fn count(&self, pick: fn(&Outcome) -> bool) -> usize {
        self.items.iter().filter(|(_, _, o)| pick(o)).count()
    }
}

struct Item<'a> {
    kind: &'a str,
    source_id: &'a str,
    project: Option<String>,
    title: &'a str,
    archived: bool,
    created_ms: i64,
    messages: Vec<(&'a str, &'a str, Option<i64>)>,
    detail: serde_json::Value,
}

fn authorize(principal: &Principal, owner: &str) -> Result<(), Refusal> {
    match principal {
        Principal::UserInterface { user_id } if user_id == owner => Ok(()),
        Principal::UserInterface { .. } => Err(Refusal::Forbidden),
        _ => Err(Refusal::UserOnly),
    }
}

fn millis(iso: &str) -> Option<i64> {
    iso.parse::<jiff::Timestamp>().ok().map(jiff::Timestamp::as_millisecond)
}

fn title_of(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    let title: String = line.chars().take(TITLE_MAX).collect();
    if title.is_empty() {
        "Imported thread".into()
    } else {
        title
    }
}

fn receipt_of(
    facade: &EntityFacade,
    target: &Target<'_>,
    kind: &str,
    source_id: &str,
) -> Result<Option<moqui_core::entity::EntityValue>, Error> {
    facade
        .find(RECEIPT)?
        .eq("sourceEnvironmentKey", Value::string(target.environment_key))
        .eq("sourceKind", Value::string(kind))
        .eq("sourceId", Value::string(source_id))
        .for_update(true)
        .disable_authz()
        .one()
}

fn commit_one(
    facade: &EntityFacade,
    target: &Target<'_>,
    item: &Item<'_>,
    report: &mut Report,
    now: i64,
) -> Result<Outcome, Error> {
    in_tx(facade, RECEIPT, || {
        if let Some(row) = receipt_of(facade, target, item.kind, item.source_id)? {
            return Ok(match text_of(&row, "destinationId") {
                Some(id) => Outcome::Reused(id),
                None => Outcome::Skipped("skipped_before"),
            });
        }
        let mut thread = facade.make_value(CONVERSATION)?;
        thread.set_sequenced_id_primary(facade)?;
        let thread_id = text_of(&thread, "conversationId").unwrap_or_default();
        thread.set("userId", Value::string(target.owner));
        thread.set("title", Value::string(title_of(item.title)));
        thread.set("titleSourceEnumId", Value::string("AgtsUser"));
        thread.set("engineEnumId", Value::string("AgengHarness"));
        thread.set("providerInstanceId", Value::string(target.provider_instance_id));
        if let Some(project) = &item.project {
            thread.set("projectId", Value::string(project));
        }
        thread.set("surfaceEnumId", Value::string(SURFACE));
        thread.set(
            "statusId",
            Value::string(if item.archived { "AgcArchived" } else { "AgcActive" }),
        );
        thread.set("creationSourceEnumId", Value::string("AgcsImport"));
        thread.set("lastMessageSeq", Value::I64(0));
        thread.set("createdDate", stamp(item.created_ms));
        thread.create(facade)?;
        let mut member = facade.make_value(CONVERSATION_USER)?;
        member.set("conversationId", Value::string(&thread_id));
        member.set("userId", Value::string(target.owner));
        member.set("lastVisitedDate", stamp(now));
        member.set("readThroughSeq", Value::I64(0));
        member.create(facade)?;
        for (role, text, at) in &item.messages {
            let rules = crate::memory::lint(text);
            let (body, withheld) = if rules.is_empty() {
                (*text, false)
            } else {
                (WITHHELD, true)
            };
            let user = (*role == "user").then_some(target.owner);
            let id =
                crate::run::mirror::new_message(facade, &thread_id, None, role, user, at.unwrap_or(item.created_ms))?;
            crate::run::mirror::new_part(facade, &id, 1, "AgpkText", body, None)?;
            if withheld {
                let mut message = facade
                    .find(crate::run::MESSAGE)?
                    .eq("agentMessageId", Value::string(&id))
                    .disable_authz()
                    .one()?
                    .ok_or_else(|| Error::new("the imported message is gone"))?;
                message.set("metadataJson", Value::string(json_text(&json!({ "withheld": rules }))));
                message.update(facade)?;
                report.withheld += 1;
            }
            report.messages += 1;
        }
        let mut receipt = facade.make_value(RECEIPT)?;
        receipt.set("sourceEnvironmentKey", Value::string(target.environment_key));
        receipt.set("sourceKind", Value::string(item.kind));
        receipt.set("sourceId", Value::string(item.source_id));
        receipt.set("destinationId", Value::string(&thread_id));
        receipt.set("ownerUserId", Value::string(target.owner));
        receipt.set("statusId", Value::string("committed"));
        receipt.set("importedDate", stamp(now));
        receipt.set("detailJson", Value::string(json_text(&item.detail)));
        receipt.create(facade)?;
        Ok(Outcome::Committed(thread_id))
    })
}

/// Record a skip once, so the report on a retry names the same item and reason.
fn skip(
    facade: &EntityFacade,
    target: &Target<'_>,
    kind: &str,
    source_id: &str,
    reason: &'static str,
    now: i64,
) -> Result<Outcome, Error> {
    in_tx(facade, RECEIPT, || {
        if receipt_of(facade, target, kind, source_id)?.is_none() {
            let mut receipt = facade.make_value(RECEIPT)?;
            receipt.set("sourceEnvironmentKey", Value::string(target.environment_key));
            receipt.set("sourceKind", Value::string(kind));
            receipt.set("sourceId", Value::string(source_id));
            receipt.set("ownerUserId", Value::string(target.owner));
            receipt.set("statusId", Value::string("skipped"));
            receipt.set("reason", Value::string(reason));
            receipt.set("importedDate", stamp(now));
            receipt.create(facade)?;
        }
        Ok(Outcome::Skipped(reason))
    })
}

fn project_for(facade: &EntityFacade, target: &Target<'_>, source: &str, now: i64) -> Result<Option<String>, Error> {
    let Some(dest) = target.project_map.get(source) else {
        return Ok(None);
    };
    Ok(crate::automation::may_work_in(facade, target.owner, dest, now)?.then(|| dest.clone()))
}

/// Import threads read from a T3 state snapshot. A thread whose project has no mapping the owner may work in is
/// skipped with `unmapped_project`.
///
/// # Errors
///
/// A database error.
pub fn import_threads(
    facade: &EntityFacade,
    principal: &Principal,
    target: &Target<'_>,
    threads: &[SourceThread],
    now: i64,
) -> Result<Result<Report, Refusal>, Error> {
    if let Err(refusal) = authorize(principal, target.owner) {
        return Ok(Err(refusal));
    }
    let mut report = Report::default();
    for thread in threads {
        let outcome = match project_for(facade, target, &thread.project_id, now)? {
            None => skip(facade, target, thread.kind, &thread.source_id, "unmapped_project", now)?,
            Some(project) => {
                let item = Item {
                    kind: thread.kind,
                    source_id: &thread.source_id,
                    project: Some(project),
                    title: &thread.title,
                    archived: thread.archived,
                    created_ms: millis(&thread.created_at).unwrap_or(now),
                    messages: thread
                        .messages
                        .iter()
                        .filter(|m| matches!(m.role.as_str(), "user" | "assistant"))
                        .map(|m| (m.role.as_str(), m.text.as_str(), millis(&m.created_at)))
                        .collect(),
                    detail: json!({ "sourceProjectId": thread.project_id, "messages": thread.messages.len() }),
                };
                commit_one(facade, target, &item, &mut report, now)?
            }
        };
        report
            .items
            .push((thread.kind.to_string(), thread.source_id.clone(), outcome));
    }
    Ok(Ok(report))
}

/// Import converted harness transcripts into `project` (or no project). The native session stays detached.
///
/// # Errors
///
/// A database error.
pub fn import_transcripts(
    facade: &EntityFacade,
    principal: &Principal,
    target: &Target<'_>,
    project: Option<&str>,
    transcripts: &[Transcript],
    now: i64,
) -> Result<Result<Report, Refusal>, Error> {
    if let Err(refusal) = authorize(principal, target.owner) {
        return Ok(Err(refusal));
    }
    if let Some(project) = project {
        if !crate::automation::may_work_in(facade, target.owner, project, now)? {
            return Ok(Err(Refusal::Forbidden));
        }
    }
    let mut report = Report::default();
    for t in transcripts {
        let item = Item {
            kind: t.source.kind(),
            source_id: &t.session_id,
            project: project.map(str::to_string),
            title: &t.title,
            archived: false,
            created_ms: t
                .messages
                .first()
                .and_then(|m| m.created_at.as_deref())
                .and_then(millis)
                .unwrap_or(now),
            messages: t
                .messages
                .iter()
                .map(|m| (m.role, m.text.as_str(), m.created_at.as_deref().and_then(millis)))
                .collect(),
            detail: json!({
                "nativeSessionId": t.session_id,
                "model": t.model,
                "detached": true,
                "malformedRecords": t.malformed.total(),
            }),
        };
        let outcome = commit_one(facade, target, &item, &mut report, now)?;
        report
            .items
            .push((t.source.kind().to_string(), t.session_id.clone(), outcome));
    }
    Ok(Ok(report))
}
