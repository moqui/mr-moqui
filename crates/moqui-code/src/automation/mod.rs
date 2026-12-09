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

//! Automation and attention (IP-4.1, K6c; plan 08 §9 and §1, plan 07 §3.1).
//!
//! - [`schedule`]: scheduled tasks on `AgentTrigger` (interval, fixed time, once, webhook), the human-signed schedule
//!   authority, and the claim of each due slot as one `AgentScheduleOccurrence`.
//! - [`webhook`]: hook enrollment, token and signature checks before parse, input projection, replay keys and
//!   coalescing windows.
//! - [`notify`]: inbox entries from committed events, and one push alert per user and event.
//! - [`replay`]: offline `agent-message` and `agent-command` replay through the command boundary and its receipts.
//!
//! The occurrence row is the launch boundary. The launch effect carries the occurrence key, so a retried effect finds
//! the same thread and the same message command.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::support::{millis_of, text_of};

pub mod notify;
pub mod replay;
pub mod schedule;
pub mod webhook;

pub(crate) const TRIGGER: &str = "moqui.agent.AgentTrigger";
pub(crate) const OCCURRENCE: &str = "moqui.agent.code.AgentScheduleOccurrence";
pub(crate) const HOOK: &str = "moqui.agent.code.AgentWebhook";
pub(crate) const DELIVERY: &str = "moqui.agent.code.AgentWebhookDelivery";
pub(crate) const DEDUPE: &str = "moqui.agent.code.AgentWebhookDedupe";
pub(crate) const INBOX: &str = "moqui.agent.code.AgentInboxEntry";
pub(crate) const PUSH: &str = "moqui.agent.code.AgentPushSend";
pub(crate) const PROJECT_MEMBER: &str = "moqui.agent.code.AgentProjectMember";

/// The shortest interval a new schedule may have (T3 rejects sub-minute schedules).
pub const MIN_INTERVAL_S: i64 = 60;
/// Queued occurrences one trigger may hold (plan 34: cap pending occurrences). More are skipped as `pending_cap`.
pub const MAX_PENDING: usize = 3;
/// The largest webhook body (plan 08 §9).
pub const MAX_BODY: usize = 1024 * 1024;

/// Why an automation request was refused. Each code is stable for clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotFound,
    NotOwner,
    NoProject,
    Invalid(&'static str),
    IntervalTooShort,
    UserOnly,
    AuthorityMismatch,
    WebhookManual,
    TooLarge,
    BadToken,
    Disabled,
    SignatureMissing,
    BadSignature,
    BadBody,
    Held,
    RateLimited,
    Forbidden,
}

impl Refusal {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::NotOwner => "not_owner",
            Self::NoProject => "no_project",
            Self::Invalid(_) => "invalid",
            Self::IntervalTooShort => "interval_too_short",
            Self::UserOnly => "user_only",
            Self::AuthorityMismatch => "authority_mismatch",
            Self::WebhookManual => "webhook_manual",
            Self::TooLarge => "too_large",
            Self::BadToken => "bad_token",
            Self::Disabled => "disabled",
            Self::SignatureMissing => "signature_missing",
            Self::BadSignature => "bad_signature",
            Self::BadBody => "bad_body",
            Self::Held => "held",
            Self::RateLimited => "rate_limited",
            Self::Forbidden => "forbidden",
        }
    }
}

/// Whether `user` may start work in `project`: an owner or member row (not viewer) that has not ended.
pub(crate) fn may_work_in(facade: &EntityFacade, user: &str, project: &str, now: i64) -> Result<bool, Error> {
    let member = facade
        .find(PROJECT_MEMBER)?
        .eq("projectId", Value::string(project))
        .eq("userId", Value::string(user))
        .disable_authz()
        .one()?;
    Ok(member.is_some_and(|m| {
        text_of(&m, "roleEnumId").as_deref() != Some("AgpmViewer") && millis_of(&m, "thruDate").is_none_or(|t| t > now)
    }))
}

pub(crate) fn lock_trigger(facade: &EntityFacade, trigger_id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(TRIGGER)?
        .eq("triggerId", Value::string(trigger_id))
        .for_update(true)
        .disable_authz()
        .one()
}

pub(crate) fn random_hex(bytes: usize) -> Result<String, Error> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|err| Error::new(format!("no random bytes: {err}")))?;
    Ok(moqui_lib::codec::hex_encode(&buf))
}

pub(crate) fn sha256_hex(text: &[u8]) -> String {
    use sha2::Digest;
    moqui_lib::codec::hex_encode(&sha2::Sha256::digest(text))
}

/// Equal-time comparison for tokens and signatures.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
