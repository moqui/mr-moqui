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

//! What a web session proved of an account before the step it waits for: a sign-in waiting for its second factor's code,
//! or a password change waiting for one. One marker holds the user, what was proved, when, and what the proof stands on
//! ([`PasswordStanding`]); each next step takes only the proofs meant for it, for [`WAIT_MILLIS`], while the password is the
//! same and the account's access was not ended.
//! It also names the attempt, a random value: a code sent for it is taken in it alone ([`super::code_attempt`]).

use serde_json::{json, Value as Json};

use super::login::{self, Address};
use super::session;
use super::standing::{account_now, PasswordStanding};
use crate::context::Error;
use crate::entity::EntityValue;

/// The username of the marker, which screens show and prefill: never a proof by itself.
pub(crate) const PRE_AUTHC_USERNAME: &str = "moquiPreAuthcUsername";
/// Set while a sign-in waits for its second factor, for the screens: never a proof by itself.
pub(crate) const AUTHC_FACTOR_REQUIRED: &str = "moquiAuthcFactorRequired";
pub(super) const PASSWORD_CHANGE_REQUIRED: &str = "moquiPasswordChangeRequired";
pub(super) const EXPIRED_CREDENTIALS: &str = "moquiExpiredCredentials";
/// The marker itself: `{userId, proof, at, standing, attempt}`, and [`SIGN_IN_CODE`] for that proof.
pub(super) const PRE_AUTHC: &str = "moquiPreAuthc";
/// Which code [`Proof::SignInCode`] is of: its `userResetPasswordId`.
const SIGN_IN_CODE: &str = "signInCode";

/// How long a proof waits for its next step: time for a mailed or texted code to arrive.
const WAIT_MILLIS: i64 = 10 * 60 * 1000;
/// How long a recovery's enrolment waits ([`Proof::FactorRecovery`]): time to install an authenticator app and scan.
const ENROL_MILLIS: i64 = 30 * 60 * 1000;

/// What the session proved of the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    /// The password, at a sign-in that asks for the second factor next.
    SignIn,
    /// The current password, for a password change: `update#Password`'s old one, or that of a sign-in whose password
    /// must change first.
    Password,
    /// The reset password that was mailed (`reset#Password`): a new password follows, never a sign-in.
    ResetPassword,
    /// The sign-in code that somebody made for the account (`issue#SignInCode`), while it is open: a new password follows,
    /// never a sign-in.
    SignInCode,
    /// A key, an app password or an identity provider, whose account must change its password first. It names the user
    /// for the form; the change asks for the old password.
    Credential,
    /// The password and the code of a recovery of a lost second factor (`moqui.security.FactorRecovery`): a new factor is
    /// set up next, and nothing else is open to it: no code finishes a sign-in on it and no password changes.
    FactorRecovery,
}

impl Proof {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SignIn => "signIn",
            Self::Password => "password",
            Self::ResetPassword => "resetPassword",
            Self::SignInCode => "signInCode",
            Self::Credential => "credential",
            Self::FactorRecovery => "factorRecovery",
        }
    }

    /// How long the proof waits for its next step.
    fn wait_millis(self) -> i64 {
        match self {
            Self::FactorRecovery => ENROL_MILLIS,
            Self::SignIn | Self::Password | Self::ResetPassword | Self::SignInCode | Self::Credential => WAIT_MILLIS,
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        [
            Self::SignIn,
            Self::Password,
            Self::ResetPassword,
            Self::SignInCode,
            Self::Credential,
            Self::FactorRecovery,
        ]
        .into_iter()
        .find(|proof| proof.as_str() == name)
    }
}

/// The step that reads the marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The code that finishes a sign-in.
    SignIn,
    /// The code that stands in for the old password of a password change.
    PasswordChange,
    /// The first code of the new factor that a recovery sets up.
    Enrol,
}

impl Step {
    pub fn of(name: &str) -> Option<Self> {
        match name {
            "signIn" => Some(Self::SignIn),
            "passwordChange" => Some(Self::PasswordChange),
            "enrol" => Some(Self::Enrol),
            _ => None,
        }
    }

    fn takes(self, proof: Proof) -> bool {
        match self {
            Self::SignIn => proof == Proof::SignIn,
            Self::PasswordChange => matches!(
                proof,
                Proof::SignIn | Proof::Password | Proof::ResetPassword | Proof::SignInCode
            ),
            Self::Enrol => proof == Proof::FactorRecovery,
        }
    }
}

/// The account a session's marker names, and what was proved of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreAuthenticated {
    pub user_id: String,
    pub username: String,
    pub proof: Proof,
}

/// Keep that the session proved `proof` of `account`, its row as it was read before that.
pub(super) fn note(account: &EntityValue, proof: Proof) -> Result<(), Error> {
    let marker = json!({
        "userId": login::text_field(account, "userId"),
        "proof": proof.as_str(),
        "at": login::now_millis(),
        "standing": PasswordStanding::with_or_without_password(account)?.to_json(),
        "attempt": super::factor::random_string(32)?,
    });
    session::set_session_attribute(PRE_AUTHC_USERNAME, Some(&login::text_field(account, "username")));
    session::set_session_attribute_json(PRE_AUTHC, Some(marker));
    Ok(())
}

/// The attempt the session's marker is of, `None` without one.
pub(super) fn attempt() -> Option<String> {
    let marker = session::session_attribute_values().remove(PRE_AUTHC)?;
    marker.get("attempt").and_then(Json::as_str).map(str::to_string)
}

/// The account whose sign-in this session waits to finish, by its id, with the attempt: what [`keep_attempt`] takes.
pub(super) fn waiting_attempt() -> Result<Option<(String, String)>, Error> {
    let waiting = pre_authenticated(Step::SignIn)?;
    Ok(waiting.and_then(|waiting| Some((waiting.user_id, attempt()?))))
}

/// The session proved the password again, to give a code beside it: when its sign-in waited for the code of the same
/// account, it is still that attempt, whose code it is. Another account's sign-in is an attempt of its own.
pub(super) fn keep_attempt((user_id, attempt): &(String, String)) {
    let same = session::session_attribute_values()
        .get(PRE_AUTHC)
        .is_some_and(|marker| marker.get("userId").and_then(Json::as_str) == Some(user_id));
    if same {
        resume_attempt(attempt);
    }
}

/// Make the session's marker one of `attempt`: a dialog with no session of its own proves the password again to give the
/// code that was sent for it before ([`super::login_with_code`]).
pub(super) fn resume_attempt(attempt: &str) {
    if let Some(mut marker) = session::session_attribute_values().remove(PRE_AUTHC) {
        marker["attempt"] = json!(attempt);
        session::set_session_attribute_json(PRE_AUTHC, Some(marker));
    }
}

/// Forget what an earlier attempt proved, so a finished login does not leave another attempt's state behind.
pub(super) fn clear() {
    for name in [PRE_AUTHC, PRE_AUTHC_USERNAME, AUTHC_FACTOR_REQUIRED] {
        session::set_session_attribute(name, None);
    }
}

/// The user this session may take `step` for, by what it proved: `None` when it proved nothing the step takes. A
/// marker past its proof's wait ([`WAIT_MILLIS`]; [`ENROL_MILLIS`] for a recovery's), or of an account whose password
/// changed or whose access was ended since, is forgotten, and the sign-in starts over. A password change also asks
/// `ipAllowed`, as the check of an old password does.
///
/// # Errors
///
/// Returns a storage error when the account cannot be read.
pub fn pre_authenticated(step: Step) -> Result<Option<PreAuthenticated>, Error> {
    let Some(marker) = session::session_attribute_values().remove(PRE_AUTHC) else {
        return Ok(None);
    };
    let _authz = login::without_authz();
    let Some((account, proof)) = standing(&marker)? else {
        clear();
        session::set_session_attribute(PASSWORD_CHANGE_REQUIRED, None);
        session::set_session_attribute(EXPIRED_CREDENTIALS, None);
        return Ok(None);
    };
    if !step.takes(proof) {
        return Ok(None);
    }
    if step == Step::PasswordChange {
        match login::check_ip_allowed(&account, &login::client_ip(), Address::Required) {
            Ok(()) => {}
            Err(err) if err.message() == login::INVALID_LOGIN => return Ok(None),
            Err(err) => return Err(err),
        }
    }
    Ok(Some(PreAuthenticated {
        user_id: login::text_field(&account, "userId"),
        username: login::text_field(&account, "username"),
        proof,
    }))
}

/// The account of `marker` and its proof while both still stand.
fn standing(marker: &Json) -> Result<Option<(EntityValue, Proof)>, Error> {
    let text = |name: &str| marker.get(name).and_then(Json::as_str).unwrap_or_default();
    let (Some(proof), Some(at)) = (Proof::of(text("proof")), marker.get("at").and_then(Json::as_i64)) else {
        return Ok(None);
    };
    if !(0..=proof.wait_millis()).contains(&(login::now_millis() - at)) {
        return Ok(None);
    }
    let Some(proved) = marker.get("standing").and_then(PasswordStanding::from_json) else {
        return Ok(None);
    };
    let Some(account) = account_now(&login::entity_facade()?, text("userId"))? else {
        return Ok(None);
    };
    // a sign-in code that ended meanwhile, or another made since, is no proof any more
    if proof == Proof::SignInCode
        && login::open_sign_in_code(&login::entity_facade()?, text("userId"))?.as_deref() != Some(text(SIGN_IN_CODE))
    {
        return Ok(None);
    }
    let now = PasswordStanding::with_or_without_password(&account)?;
    Ok(proved.is_still(&now).then_some((account, proof)))
}

/// Keep `proof` of the old password of `user_id` for the code `update#Password` asks for next, so the person does not
/// give the password again (`ec.user.keepPasswordProof`).
///
/// # Errors
///
/// Returns a storage error, and an error when there is no such account.
pub fn keep_password_proof(user_id: &str, proof: Proof) -> Result<(), Error> {
    if !matches!(proof, Proof::Password | Proof::ResetPassword | Proof::SignInCode) {
        return Err(Error::new(
            "A password change waits only on a password, a reset password or a sign-in code",
        ));
    }
    let _authz = login::without_authz();
    let facade = login::entity_facade()?;
    let account = login::find_user_id(&facade, user_id)?.ok_or_else(|| Error::new(format!("No account {user_id}")))?;
    session::set_session_attribute(AUTHC_FACTOR_REQUIRED, None);
    note(&account, proof)?;
    if proof == Proof::SignInCode {
        if let Some(mut marker) = session::session_attribute_values().remove(PRE_AUTHC) {
            marker[SIGN_IN_CODE] = json!(login::open_sign_in_code(&facade, user_id)?);
            session::set_session_attribute_json(PRE_AUTHC, Some(marker));
        }
    }
    Ok(())
}

/// Turn this session's sign-in, which waits for the second factor's code of `user_id`, into the enrolment of a new factor
/// (`ec.user.openFactorEnrolment`), once the code of its recovery was taken. It is an attempt of its own, by which the
/// recovery's row knows it ([`super::code_attempt`]).
///
/// # Errors
///
/// Returns a storage error, and an error when the session did not prove that account's password.
pub fn open_enrolment(user_id: &str) -> Result<(), Error> {
    let _authz = login::without_authz();
    if pre_authenticated(Step::SignIn)?.is_none_or(|waiting| waiting.user_id != user_id) {
        return Err(Error::new("No sign-in of that account waits for its second factor"));
    }
    let account = login::find_user_id(&login::entity_facade()?, user_id)?
        .ok_or_else(|| Error::new(format!("No account {user_id}")))?;
    session::set_session_attribute(AUTHC_FACTOR_REQUIRED, None);
    note(&account, Proof::FactorRecovery)
}

#[cfg(test)]
#[path = "pre_authc_tests.rs"]
mod tests;
