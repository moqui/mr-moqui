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

//! What a sign-in by the account's password stands on, for a connection that stays open after it (SSH, and the terminal's
//! sign-in dialog over it) and asks again: a digest of the stored password and when the account's access was last ended
//! (`UserAccount.accessEndedDate`, set by the revoke services that sign the account out everywhere, and by an emergency
//! key rotation that ends every session). An ordinary sign-out changes neither. The sign-in itself asks it once, after the
//! password compare, and what a session proved before its next step ([`super::pre_authc`]) stands on it too.

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::login::{self, text_field};
use super::{canonical, password};
use crate::context::Error;
use crate::entity::{EntityFacade, EntityValue};

/// The standing of an account's password at one moment.
#[derive(Clone, PartialEq, Eq)]
pub struct PasswordStanding {
    password: String,
    /// What the stored password was hashed by ([`hashed_by`]).
    hashed_by: String,
    set_at: Option<i64>,
    access_ended: Option<i64>,
}

impl std::fmt::Debug for PasswordStanding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordStanding").finish_non_exhaustive()
    }
}

impl PasswordStanding {
    /// `username`'s now, read before a sign-in checks the password so a change meanwhile is seen; `None` for no such
    /// account, or one with no password.
    ///
    /// # Errors
    ///
    /// The account cannot be read.
    pub fn of(username: &str) -> Result<Option<Self>, Error> {
        let _authz = login::without_authz();
        match canonical::find_account(&login::entity_facade()?, username, false)? {
            Some(account) => Self::of_account(&account),
            None => Ok(None),
        }
    }

    /// The one of `account`, its row as it was read; `None` for one with no password.
    ///
    /// # Errors
    ///
    /// The stored password cannot be digested.
    pub(super) fn of_account(account: &EntityValue) -> Result<Option<Self>, Error> {
        if text_field(account, "currentPassword").is_empty() {
            return Ok(None);
        }
        Self::with_or_without_password(account).map(Some)
    }

    /// [`Self::of_account`] for an account that may have no password: one signed in by a key or an identity provider,
    /// whose password must change first.
    pub(super) fn with_or_without_password(account: &EntityValue) -> Result<Self, Error> {
        let stored = text_field(account, "currentPassword");
        Ok(Self {
            password: password::hash_login_key(&stored)?,
            hashed_by: hashed_by(&stored, &text_field(account, "passwordHashType")),
            set_at: millis(account, "passwordSetDate"),
            access_ended: millis(account, "accessEndedDate"),
        })
    }

    /// To keep in the session.
    pub(super) fn to_json(&self) -> Json {
        json!({
            "password": self.password,
            "hashedBy": self.hashed_by,
            "setAt": self.set_at,
            "accessEnded": self.access_ended,
        })
    }

    /// The one [`Self::to_json`] wrote.
    pub(super) fn from_json(kept: &Json) -> Option<Self> {
        let text = |name: &str| kept.get(name).and_then(Json::as_str).map(str::to_string);
        Some(Self {
            password: text("password")?,
            hashed_by: text("hashedBy")?,
            set_at: kept.get("setAt").and_then(Json::as_i64),
            access_ended: kept.get("accessEnded").and_then(Json::as_i64),
        })
    }

    /// Whether a sign-in of `username` that stood on this one stands now: the account's access was not ended since, and
    /// its password is the same, or is the same one a sign-in hashed again at the conf's cost.
    ///
    /// # Errors
    ///
    /// The account cannot be read.
    pub fn holds(&self, username: &str) -> Result<bool, Error> {
        Ok(Self::of(username)?.is_some_and(|now| self.is_still(&now)))
    }

    /// [`Self::holds`] for the account of `user_id`, by its key: for a sign-in that has compared the password and is
    /// about to be made.
    ///
    /// # Errors
    ///
    /// The account cannot be read.
    pub(super) fn holds_for(&self, facade: &EntityFacade, user_id: &str) -> Result<bool, Error> {
        let Some(account) = account_now(facade, user_id)? else {
            return Ok(false);
        };
        Ok(Self::of_account(&account)?.is_some_and(|now| self.is_still(&now)))
    }

    pub(super) fn is_still(&self, now: &Self) -> bool {
        self.access_ended == now.access_ended
            && (self.password == now.password || (self.set_at == now.set_at && self.hashed_by != now.hashed_by))
    }
}

/// The account of `user_id` as the database has it now, whatever this transaction has read of it.
pub(super) fn account_now(facade: &EntityFacade, user_id: &str) -> Result<Option<EntityValue>, Error> {
    crate::entity::cache::forget_frame_reads(facade, login::USER_ACCOUNT);
    Ok(facade
        .find(login::USER_ACCOUNT)?
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .one()?)
}

/// An argon2 string's variant, version and cost, else the hash type: a sign-in hashes a password again only where these
/// change (`password/@argon2-memory-kib`, `@argon2-passes`, or an older type).
fn hashed_by(stored: &str, hash_type: &str) -> String {
    if password::is_argon2(hash_type, stored) {
        stored.split('$').take(4).collect::<Vec<_>>().join("$")
    } else {
        hash_type.to_string()
    }
}

fn millis(account: &EntityValue, field: &str) -> Option<i64> {
    account.get(field).and_then(super::value_millis)
}

#[cfg(test)]
#[path = "standing_tests.rs"]
mod tests;
