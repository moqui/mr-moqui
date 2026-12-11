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

//! Person-facing server services of the K6f gate (plan 08 §9–§11, P8s): secret requests, guest share, voice, usage
//! with continuation, and keybinding storage. Each service takes the caller's identity and rights as arguments.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::support::text_of;

pub mod guest;
pub mod keybindings;
pub mod secret;
pub mod usage;
pub mod voice;

pub(crate) const SECRET_REQUEST: &str = "moqui.agent.code.AgentSecretRequest";
pub(crate) const SECRET_SOURCE: &str = "moqui.agent.code.AgentSecretSource";
pub(crate) const SHARE: &str = "moqui.agent.code.AgentGuestShare";
pub(crate) const GUEST_MESSAGE: &str = "moqui.agent.code.AgentGuestMessage";
pub(crate) const VOICE_STREAM: &str = "moqui.agent.code.AgentVoiceStream";
pub(crate) const VOICE_MODEL: &str = "moqui.agent.code.AgentVoiceModel";
pub(crate) const USAGE_DAILY: &str = "moqui.agent.code.AgentHarnessUsageDaily";
pub(crate) const PROVIDER_ACCOUNT: &str = "moqui.agent.code.AgentProviderAccount";
pub(crate) const PREFERENCE: &str = "moqui.security.UserPreference";
pub(crate) const RUN: &str = "moqui.agent.AgentRun";
pub(crate) const MESSAGE: &str = "moqui.agent.AgentMessage";
pub(crate) const PART: &str = "moqui.agent.AgentMessagePart";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotFound,
    Forbidden,
    UserOnly,
    Disabled,
    Expired,
    Decided,
    Spent,
    Revoked,
    Conflict,
    NotYet,
    Unsupported,
    Invalid(&'static str),
}

impl Refusal {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Forbidden => "forbidden",
            Self::UserOnly => "user_only",
            Self::Disabled => "disabled",
            Self::Expired => "expired",
            Self::Decided => "decided",
            Self::Spent => "spent",
            Self::Revoked => "revoked",
            Self::Conflict => "conflict",
            Self::NotYet => "not_yet",
            Self::Unsupported => "unsupported",
            Self::Invalid(_) => "invalid",
        }
    }
}

/// The owner of a live thread.
pub(crate) fn thread_owner(facade: &EntityFacade, conversation_id: &str) -> Result<Option<String>, Error> {
    let row = facade
        .find(crate::shell::CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?;
    Ok(row
        .filter(|r| !matches!(text_of(r, "statusId").as_deref(), Some("AgcDeleted")))
        .and_then(|r| text_of(&r, "userId")))
}

/// A user's own preference value.
pub(crate) fn preference(facade: &EntityFacade, user: &str, key: &str) -> Result<Option<String>, Error> {
    let row = facade
        .find(PREFERENCE)?
        .eq("userId", Value::string(user))
        .eq("preferenceKey", Value::string(key))
        .disable_authz()
        .one()?;
    Ok(row.and_then(|r| text_of(&r, "preferenceValue")))
}

/// Store a user's own preference value (create or replace).
pub(crate) fn set_preference(facade: &EntityFacade, user: &str, key: &str, value: &str) -> Result<(), Error> {
    crate::support::in_tx(facade, PREFERENCE, || {
        let row = facade
            .find(PREFERENCE)?
            .eq("userId", Value::string(user))
            .eq("preferenceKey", Value::string(key))
            .for_update(true)
            .disable_authz()
            .one()?;
        match row {
            Some(mut row) => {
                row.set("preferenceValue", Value::string(value));
                row.update(facade)
            }
            None => {
                let mut row = facade.make_value(PREFERENCE)?;
                row.set("userId", Value::string(user));
                row.set("preferenceKey", Value::string(key));
                row.set("preferenceValue", Value::string(value));
                row.create(facade)
            }
        }
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
