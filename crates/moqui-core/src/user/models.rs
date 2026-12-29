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

//! Whom no model works for, and around whom none listens (docs/ai/Guarded-Accounts.md): a user from outside
//! ([`EXTERNAL_USER`]) and a guarded account ([`GUARDED_ACCOUNT`], a child's in IronStone HOME). Every path to a model
//! asks one of these, so what an account may have of the models is decided here:
//!
//! - [`models_refused`]: a run, a text, an embedding, speech or a picture *for* the user;
//! - [`agents_kept_from`]: an agent, captions or a transcript *around* the user, whoever asked for it;
//! - [`outside_embedding_refused`]: the text of any record sent to an embedding model that is not this server's own;
//! - [`outside_answer_allowed`]: the one thing a model does for a user from outside, answers from published articles.
//!
//! Each reads the grants on the clock, through the entity cache, which a change of a grant or a membership clears here and on
//! the other nodes; so a mark counts from the next question on. What cannot be read counts as marked.

use moqui_lib::object::Value;

use super::authz::membership_open;
use super::login::{account_closed, now_millis, now_value};
use super::preference::{is_external_user, text, user_granted, EXTERNAL_USER, GROUP_MEMBER, GROUP_PERMISSION};
use crate::context::Error;
use crate::entity::EntityFacade;

/// The framework permission of an account that others look after, such as a child's: no model works for it, no agent acts in a
/// room it is in, a call it is in has no captions, transcript or voice agent, and while any open account holds it no text is
/// embedded by a model outside this server. Unlike [`super::EXTERNAL_USER`] it keeps nothing of the organization from its
/// holder: they see others' presence, record rooms and record folders as anyone does. It restricts, so it is never withheld
/// ([`super::withhold::NEVER_WITHHELD`]). The framework grants it to no group; an app grants it to its group of such accounts
/// (IronStone HOME: `HOME_CHILDREN`).
pub const GUARDED_ACCOUNT: &str = "GUARDED_ACCOUNT";

/// The framework permission of an account from outside that may ask questions a model answers from published articles
/// ([`outside_answer_allowed`]). It opens nothing else of the models, so [`models_refused`] does not ask for it, and it is not
/// one of the permissions of the agents, which such an account never holds. The framework grants it to no group.
pub const ASK_OUTSIDE: &str = "AgentAskOutside";

/// What a model is asked for, as [`models_refused`] is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelUse {
    /// An agent's run, its next step, or the decision of what an agent asked to do.
    Agent,
    /// A completion, a summary, a translation, a classification.
    Text,
    Embedding,
    SpeechToText,
    ReadAloud,
    /// An image or a video.
    Picture,
}

/// Whether the models are refused to `user_id` for `asked`: to an external user and to a guarded account, for every use.
pub fn models_refused(user_id: &str, asked: ModelUse) -> bool {
    let refused = is_external_user(user_id) || is_guarded_user(user_id);
    if refused {
        tracing::debug!("the models are refused to user {user_id} ({asked:?})");
    }
    refused
}

/// Whether `user_id` holds [`GUARDED_ACCOUNT`]. A failure to read the rows counts as guarded (logged).
pub fn is_guarded_user(user_id: &str) -> bool {
    if user_id.is_empty() {
        return false;
    }
    // on the clock, as is_external_user
    user_granted(user_id, GUARDED_ACCOUNT, &now_value()).unwrap_or_else(|err| {
        tracing::error!("Could not read whether user {user_id} is a guarded account, treating them as one: {err}");
        true
    })
}

/// Whether `user_id` may ask a question that a model answers from published articles (docs/ai/Outside-Answers.md): an account
/// from outside that holds [`ASK_OUTSIDE`] and is no guarded one. Unlike [`models_refused`] this allows, so what cannot be read
/// (logged) counts as not allowed: [`is_external_user`] would answer true then.
pub fn outside_answer_allowed(user_id: &str) -> bool {
    if user_id.is_empty() || is_guarded_user(user_id) {
        return false;
    }
    let now = now_value();
    let holds = |permission: &str| {
        user_granted(user_id, permission, &now).unwrap_or_else(|err| {
            tracing::error!("Could not read whether user {user_id} holds {permission}, so they may not ask: {err}");
            false
        })
    };
    holds(EXTERNAL_USER) && holds(ASK_OUTSIDE)
}

/// Why agents, captions and transcripts keep away from somebody ([`agents_kept_from`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeptFrom {
    /// They are from outside the organization, and would get what an agent says of it.
    Outside,
    /// Their account is a guarded one, and their words go to no model.
    Guarded,
}

/// Why agents, captions and transcripts keep away from `user_id`, whoever asks for them; `None` when they need not. The stricter
/// reason of somebody who is both: around a guarded account nothing of an agent goes on.
pub fn agents_kept_from(user_id: &str) -> Option<KeptFrom> {
    if no_models_around(user_id) {
        Some(KeptFrom::Guarded)
    } else if is_external_user(user_id) {
        Some(KeptFrom::Outside)
    } else {
        None
    }
}

/// Whether `user_id` is a guarded account whose words may reach no model through others either: an agent in a room, a call's
/// captions, speech to text of what they recorded.
pub fn no_models_around(user_id: &str) -> bool {
    is_guarded_user(user_id) && !agents_allowed_around(user_id)
}

/// Whether whoever looks after the guarded account `user_id` allows agents and captions around it. The one place that is to
/// read the account's policy (IronStone HOME, design-core-apps §11.2 `allowAgentsAround`). No account has a policy yet, and an
/// account with none, or with one that cannot be read, has no model around it.
fn agents_allowed_around(_user_id: &str) -> bool {
    false
}

/// Whether no text goes to an embedding model outside this server now: while any open account holds [`GUARDED_ACCOUNT`], since
/// a stored record does not say reliably who wrote what is in it. An account that is locked for a while after failed sign-ins is
/// still open; one closed for good or ended is not. Rows that cannot be read count as such an account (logged).
pub fn outside_embedding_refused(facade: &EntityFacade) -> bool {
    // a facade without the framework's entities has no accounts at all
    if !crate::entity::info::is_entity_defined(facade, GROUP_PERMISSION) {
        return false;
    }
    any_guarded_account(facade).unwrap_or_else(|err| {
        tracing::error!("Could not read whether there is a guarded account, so nothing is embedded outside: {err}");
        true
    })
}

fn any_guarded_account(facade: &EntityFacade) -> Result<bool, Error> {
    let now = now_value();
    let grants = facade
        .find(GROUP_PERMISSION)?
        .eq("userPermissionId", Value::string(GUARDED_ACCOUNT))
        .disable_authz()
        .list()?;
    for grant in grants.iter().filter(|row| membership_open(row, &now)) {
        let Some(group) = text(grant, "userGroupId") else {
            continue;
        };
        let members = facade
            .find(GROUP_MEMBER)?
            .eq("userGroupId", Value::string(group))
            .disable_authz()
            .list()?;
        for member in members.iter().filter(|row| membership_open(row, &now)) {
            let Some(user_id) = text(member, "userId") else {
                continue;
            };
            let account = facade
                .find("moqui.security.UserAccount")?
                .eq("userId", Value::string(user_id))
                .use_cache(true)
                .disable_authz()
                .one()?;
            if account.is_some_and(|account| !account_closed(&account, now_millis())) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;
