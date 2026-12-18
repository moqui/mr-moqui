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

//! Secret requests (plan 08 §9, P8s): a run asks for a secret, and only the run's own user answers it in the UI. The
//! answer is Save (the broker keeps the value and gives an opaque item), Decline, or a reference to a source the user
//! owns. The run gets a one-use reference; only its hash is stored. No value ever enters the database or a change.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{Refusal, RUN, SECRET_REQUEST, SECRET_SOURCE};
use crate::automation::{random_hex, sha256_hex};
use crate::change::{append, ChangeSpec};
use crate::delegate::grant::Principal;
use crate::support::{in_tx, json_text, millis_of, stamp, text_of};

/// How long a request waits for the user.
pub const REQUEST_TTL_MS: i64 = 15 * 60_000;
/// How long the run may use a reference after the answer.
pub const REF_TTL_MS: i64 = 10 * 60_000;
pub const MAX_FIELDS: usize = 8;

/// What the run asks for.
#[derive(Debug, Clone)]
pub struct Ask<'a> {
    pub run_id: &'a str,
    pub client_request_id: &'a str,
    pub label: &'a str,
    pub reason: &'a str,
    pub fields: &'a [&'a str],
    /// `ref` only. The legacy `file` delivery wrote the value to disk and is refused.
    pub delivery: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub request_id: String,
    pub status: String,
    pub expire_ms: i64,
    pub replayed: bool,
}

/// The user's answer.
#[derive(Debug, Clone)]
pub enum Answer<'a> {
    /// The broker stored the value and returned its opaque item ID.
    Save {
        vault_item_ref: &'a str,
    },
    Decline,
    Reference {
        secret_source_id: &'a str,
    },
}

/// The result of an answer. `secret_ref` goes to the waiting tool call once and never to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    pub status: String,
    pub secret_ref: Option<String>,
}

impl Answered {
    /// What the UI and the change feed see: status only.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        json!({ "status": self.status })
    }
}

/// The tool result the run sees.
#[must_use]
pub fn tool_result(answered: &Answered) -> serde_json::Value {
    match &answered.secret_ref {
        Some(secret_ref) => json!({ "status": answered.status, "secretRef": secret_ref }),
        None => json!({ "status": answered.status }),
    }
}

fn run_row(facade: &EntityFacade, run_id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(RUN)?
        .eq("agentRunId", Value::string(run_id))
        .disable_authz()
        .one()
}

fn pending(row: &EntityValue, replayed: bool) -> Pending {
    Pending {
        request_id: text_of(row, "requestId").unwrap_or_default(),
        status: text_of(row, "statusId").unwrap_or_default(),
        expire_ms: millis_of(row, "expireDate").unwrap_or_default(),
        replayed,
    }
}

fn changed(facade: &EntityFacade, kind: &str, row: &EntityValue, user: &str) -> Result<(), Error> {
    append(
        facade,
        &ChangeSpec {
            change_type: kind.into(),
            conversation_id: text_of(row, "conversationId"),
            project_id: None,
            user_id: Some(user.into()),
            payload: json!({
                "requestId": text_of(row, "requestId"),
                "runId": text_of(row, "runId"),
                "status": text_of(row, "statusId"),
                "label": text_of(row, "label"),
            }),
        },
    )
    .map(|_| ())
}

/// Ask the run's user for a secret. The same `client_request_id` on the same run answers the first request.
///
/// # Errors
///
/// A database error.
pub fn request(facade: &EntityFacade, ask: &Ask<'_>, now: i64) -> Result<Result<Pending, Refusal>, Error> {
    if ask.delivery != "ref" {
        return Ok(Err(Refusal::Unsupported));
    }
    if ask.client_request_id.is_empty() || ask.client_request_id.len() > 40 {
        return Ok(Err(Refusal::Invalid("clientRequestId")));
    }
    if ask.fields.is_empty() || ask.fields.len() > MAX_FIELDS || ask.label.trim().is_empty() {
        return Ok(Err(Refusal::Invalid("fields")));
    }
    let Some(run) = run_row(facade, ask.run_id)? else {
        return Ok(Err(Refusal::NotFound));
    };
    let user = text_of(&run, "userId").unwrap_or_default();
    in_tx(facade, SECRET_REQUEST, || {
        let earlier = facade
            .find(SECRET_REQUEST)?
            .eq("runId", Value::string(ask.run_id))
            .eq("clientRequestId", Value::string(ask.client_request_id))
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values();
        if let Some(row) = earlier.first() {
            if text_of(row, "statusId").as_deref() == Some("pending")
                && millis_of(row, "expireDate").is_none_or(|e| e <= now)
            {
                return Ok(Err(Refusal::Expired));
            }
            return Ok(Ok(pending(row, true)));
        }
        let id = format!("sq{}", random_hex(8)?);
        let mut row = facade.make_value(SECRET_REQUEST)?;
        row.set("requestId", Value::string(&id));
        row.set(
            "conversationId",
            Value::string(text_of(&run, "conversationId").unwrap_or_default()),
        );
        row.set("runId", Value::string(ask.run_id));
        row.set("clientRequestId", Value::string(ask.client_request_id));
        row.set("fieldsJson", Value::string(json_text(&json!(ask.fields))));
        row.set("deliveryEnumId", Value::string("ref"));
        row.set("statusId", Value::string("pending"));
        row.set("label", Value::string(ask.label));
        row.set("reason", Value::string(ask.reason));
        row.set("createdDate", stamp(now));
        row.set("expireDate", stamp(now + REQUEST_TTL_MS));
        row.create(facade)?;
        changed(facade, "secret.requested", &row, &user)?;
        Ok(Ok(pending(&row, false)))
    })
}

/// Answer a request. Only the run's own user, in the UI, may answer: a run or an API key gets `UserOnly`, and a peer
/// gets `Forbidden`.
///
/// # Errors
///
/// A database error.
pub fn answer(
    facade: &EntityFacade,
    principal: &Principal,
    request_id: &str,
    answer: &Answer<'_>,
    now: i64,
) -> Result<Result<Answered, Refusal>, Error> {
    let Principal::UserInterface { user_id } = principal else {
        return Ok(Err(Refusal::UserOnly));
    };
    in_tx(facade, SECRET_REQUEST, || {
        let Some(mut row) = facade
            .find(SECRET_REQUEST)?
            .eq("requestId", Value::string(request_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(Refusal::NotFound));
        };
        let run = run_row(facade, &text_of(&row, "runId").unwrap_or_default())?;
        if run.and_then(|r| text_of(&r, "userId")).as_deref() != Some(user_id.as_str()) {
            return Ok(Err(Refusal::Forbidden));
        }
        if text_of(&row, "statusId").as_deref() != Some("pending") {
            return Ok(Err(Refusal::Decided));
        }
        if millis_of(&row, "expireDate").is_none_or(|e| e <= now) {
            return Ok(Err(Refusal::Expired));
        }
        let (status, item) = match answer {
            Answer::Decline => ("declined", None),
            Answer::Save { vault_item_ref } => {
                if vault_item_ref.trim().is_empty() {
                    return Ok(Err(Refusal::Invalid("vaultItemRef")));
                }
                ("saved", Some((*vault_item_ref).to_string()))
            }
            Answer::Reference { secret_source_id } => {
                let source = facade
                    .find(SECRET_SOURCE)?
                    .eq("secretSourceId", Value::string(*secret_source_id))
                    .disable_authz()
                    .one()?;
                let Some(source) = source.filter(|s| text_of(s, "ownerUserId").as_deref() == Some(user_id.as_str()))
                else {
                    return Ok(Err(Refusal::Forbidden));
                };
                let item = text_of(&source, "vaultItemRef").unwrap_or_else(|| format!("source:{secret_source_id}"));
                ("referenced", Some(item))
            }
        };
        row.set("statusId", Value::string(status));
        row.set("answeredDate", stamp(now));
        row.set("answeredByUserId", Value::string(user_id));
        let secret_ref = match item {
            Some(item) => {
                let secret_ref = format!("sr_{}", random_hex(24)?);
                row.set("vaultItemRef", Value::string(item));
                row.set("secretRefHash", Value::string(sha256_hex(secret_ref.as_bytes())));
                row.set("refExpireDate", stamp(now + REF_TTL_MS));
                Some(secret_ref)
            }
            None => None,
        };
        row.update(facade)?;
        changed(facade, "secret.answered", &row, user_id)?;
        Ok(Ok(Answered {
            status: status.into(),
            secret_ref,
        }))
    })
}

/// Use a reference once, from the run it was made for. The same `receipt` answers again (a retried call); a new
/// operation gets `Spent`. Returns the broker's opaque item ID.
///
/// # Errors
///
/// A database error.
pub fn consume(
    facade: &EntityFacade,
    run_id: &str,
    secret_ref: &str,
    operation: &str,
    receipt: &str,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    in_tx(facade, SECRET_REQUEST, || {
        let rows = facade
            .find(SECRET_REQUEST)?
            .eq("secretRefHash", Value::string(sha256_hex(secret_ref.as_bytes())))
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values();
        let Some(mut row) = rows.into_iter().next() else {
            return Ok(Err(Refusal::NotFound));
        };
        if text_of(&row, "runId").as_deref() != Some(run_id) {
            return Ok(Err(Refusal::Forbidden));
        }
        if text_of(&row, "statusId").as_deref() == Some("cancelled") {
            return Ok(Err(Refusal::Revoked));
        }
        let item = text_of(&row, "vaultItemRef").unwrap_or_default();
        if millis_of(&row, "consumedDate").is_some() {
            let same = text_of(&row, "consumerOperation").as_deref() == Some(operation)
                && text_of(&row, "consumeReceipt").as_deref() == Some(receipt);
            return Ok(if same { Ok(item) } else { Err(Refusal::Spent) });
        }
        if millis_of(&row, "refExpireDate").is_none_or(|e| e <= now) {
            return Ok(Err(Refusal::Expired));
        }
        row.set("consumedDate", stamp(now));
        row.set("consumerOperation", Value::string(operation));
        row.set("consumeReceipt", Value::string(receipt));
        row.update(facade)?;
        Ok(Ok(item))
    })
}

/// Cancel every open request and unused reference of a run (the run ended or was revoked). Returns the count.
///
/// # Errors
///
/// A database error.
pub fn revoke_run(facade: &EntityFacade, run_id: &str, now: i64) -> Result<usize, Error> {
    in_tx(facade, SECRET_REQUEST, || {
        let rows = facade
            .find(SECRET_REQUEST)?
            .eq("runId", Value::string(run_id))
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values();
        let mut count = 0;
        for mut row in rows {
            let open = match text_of(&row, "statusId").as_deref() {
                Some("pending") => true,
                Some("saved" | "referenced") => millis_of(&row, "consumedDate").is_none(),
                _ => false,
            };
            if open {
                row.set("statusId", Value::string("cancelled"));
                row.set("answeredDate", stamp(now));
                row.update(facade)?;
                count += 1;
            }
        }
        Ok(count)
    })
}
