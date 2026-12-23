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

//! What let an A2A caller in, asked again for work that goes on after its request: a stream, a push notification.

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::error::Error;
use serde_json::{json, Value as Json};

use crate::gateway::Credential;

/// A caller's access: the user and the credential of the request. The credential is none where it is not known (a push
/// config kept before it was): the account and its permissions are asked about then.
#[derive(Clone, Debug)]
pub(crate) struct Access {
    user_id: String,
    credential: Option<Credential>,
}

impl Access {
    pub(crate) fn new(user_id: &str, credential: Option<Credential>) -> Self {
        Self {
            user_id: user_id.to_string(),
            credential,
        }
    }

    /// The access of `user_id` with the credential [`Self::credential_json`] gave.
    pub(crate) fn of_json(user_id: &str, credential: Option<&Json>) -> Self {
        let text = |name: &str| {
            credential
                .and_then(|credential| credential.get(name))
                .and_then(Json::as_str)
                .map(str::to_string)
        };
        let credential = text("loginKey")
            .map(Credential::LoginKey)
            .or_else(|| text("appPasswordId").map(Credential::AppPassword));
        Self::new(user_id, credential)
    }

    /// The credential to keep: a login key's stored hash or an app password's id, never the secret itself.
    pub(crate) fn credential_json(&self) -> Option<Json> {
        self.credential.as_ref().map(|credential| match credential {
            Credential::LoginKey(hash) => json!({"loginKey": hash}),
            Credential::AppPassword(id) => json!({"appPasswordId": id}),
        })
    }

    /// Whether a request with this access would be let in now ([`super::authenticate`]): the server is on, the
    /// credential is still the user's, the account is open and holds both permissions, and the client is enabled.
    /// Nothing is logged in or written.
    ///
    /// # Errors
    ///
    /// Returns an error when it cannot be read.
    pub(crate) fn stands(&self, factory: &ExecutionContextFactory) -> Result<bool, Error> {
        if !super::enabled(factory) {
            return Ok(false);
        }
        let user_id = self.user_id.as_str();
        let holder = match &self.credential {
            Some(Credential::LoginKey(hash)) => moqui_core::user::login_key_user_by_hash(hash)?,
            Some(Credential::AppPassword(id)) => moqui_core::user::app_password_user(id)?,
            None => (!moqui_core::user::user_account_closed(user_id)?).then(|| user_id.to_string()),
        };
        if user_id.is_empty() || holder.as_deref() != Some(user_id) {
            return Ok(false);
        }
        for permission in super::PERMISSIONS {
            if !moqui_core::user::user_has_permission(user_id, permission)? {
                return Ok(false);
            }
        }
        match &self.credential {
            Some(credential) => {
                let facade = crate::run::facade_of(factory)?;
                Ok(super::client_agents(&facade, credential, user_id, "a2a", false)?.is_ok())
            }
            None => Ok(true),
        }
    }
}
