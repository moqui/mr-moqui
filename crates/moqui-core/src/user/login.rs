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

//! Login against `moqui.security.UserAccount`. A bound web session is renewed at a password login, before the check.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use moqui_db::sql::{select as sql_select, update as sql_update, Condition, FieldRef, LimitOffset};
use moqui_lib::object::{basic_convert, Value};

use super::password::{self, hash_password};
use super::policy::{self, password_acceptable};
use super::pre_authc::{self, Proof, AUTHC_FACTOR_REQUIRED, EXPIRED_CREDENTIALS, PASSWORD_CHANGE_REQUIRED};
use super::session;
use super::signin_core::{self, Credential};
use super::standing::PasswordStanding;
use super::unknown_names::UnknownNames;
use crate::cluster::conditional::{update_where, Commit};
use crate::context::{Error, ExecutionContext};
use crate::driver::{DbConnection, DbRow};
use crate::entity::{EntityFacade, EntityValue};
use crate::security_events::{self, SignIn, SignInResult};

pub(super) const USER_ACCOUNT: &str = "moqui.security.UserAccount";
const USER_AUTHC_FACTOR: &str = "moqui.security.UserAuthcFactor";
const USER_LOGIN_KEY: &str = "moqui.security.UserLoginKey";
/// What each use of a device's key writes, kept off the key's row (D4).
const USER_LOGIN_KEY_USE: &str = "moqui.security.UserLoginKeyUse";
/// The fields of a device key's use, on [`USER_LOGIN_KEY_USE`].
const KEY_USE_FIELDS: &[&str] = &["lastUsedDate", "lastAuthDate", "sqlRunnerDate"];
const USER_APP_PASSWORD: &str = "moqui.security.UserAppPassword";
/// The protocols an app password may be made for (`UserAppPassword.scope`, SEC-COM-21): DAV; SSH, SFTP and git over
/// SSH; git over HTTP; XMPP; the LLM gateway, A2A and MCP; the user's CardDAV address books alone (the phone's contacts
/// sync, plans/archive/Comms-Messaging2.md §4). A row with no scope is taken by none of them.
pub const APP_PASSWORD_SCOPES: [&str; 6] = ["dav", "ssh", "git", "xmpp", "ai", "carddav"];
/// The scope of an XMPP sign-in ([`login_verified_app_password`]), and of every call its session makes after it.
pub const XMPP_SCOPE: &str = "xmpp";

/// Whether an app password's row may be used where `scope` is asked (none: anywhere, for a check before the login that
/// asks its own): a row with no scope is refused everywhere, and a `dav` row is taken where `carddav` is asked too (the
/// DAV server asks `carddav` for the address books, `dav` for the rest).
fn scope_allows(row: &EntityValue, scope: Option<&str>) -> bool {
    let own = text_field(row, "scope");
    !own.is_empty() && scope.is_none_or(|scope| own == scope || (scope == "carddav" && own == "dav"))
}
const USER_LOGIN_HISTORY: &str = "moqui.security.UserLoginHistory";
const PASSWORD_HISTORY: &str = "moqui.security.UserPasswordHistory";
const RESET_PASSWORD: &str = "moqui.security.UserResetPassword";
pub(super) const INVALID_LOGIN: &str = signin_core::REFUSAL;
const WEEK_MILLIS: i64 = 7 * 24 * 60 * 60 * 1000;
const HOUR_MILLIS: f64 = 60.0 * 60.0 * 1000.0;

/// Check the password and, on success, set the in-memory user.
///
/// Unknown users, an empty username, and an empty password share one message.
/// A bound web session rotates its id only after this password check succeeds.
///
/// A user who needs a second factor is not logged in. The password was right, so the session
/// rotates and keeps what it proved ([`pre_authc`]) with `moquiAuthcFactorRequired`,
/// and this returns `Ok` with no current user, as Java's `loginUser` returns false without an
/// error. The code then comes through `validate#ExternalUserAuthcCode` and [`internal_login_user`].
///
/// A session that already holds this user moves to a new id too, and keeps its session token ([`session::renew_id`]).
/// While it waits for the code of their second factor it goes on as they signed in to it before.
pub fn login_user(username: &str, password: &str) -> Result<(), Error> {
    let renew = password_login(username, password)?;
    let signed_in = leave_other_user(renew);
    match renew {
        Renew::Whole => session::rotate_on_password_login()?,
        Renew::Id => session::renew_id()?,
    }
    if signed_in {
        // a password login of its own (the login form) is a person's; a header login marks the session again after it
        for mark in [HEADER_LOGIN, KEY_LOGIN, session::BROWSER_OF] {
            session::set_session_attribute(mark, None);
        }
        session::note_person_signed_in();
    }
    Ok(())
}

/// After a right password: whether it signed its user in. While that waits for a second factor nobody is signed in by it,
/// so another user the session held is signed out of it now, with how they had signed in, and the code finds nobody.
fn leave_other_user(renew: Renew) -> bool {
    if !session::session_attribute_flag(AUTHC_FACTOR_REQUIRED) {
        return true;
    }
    let held = session::current_user_id()
        .ok()
        .flatten()
        .is_some_and(|id| !id.is_empty());
    if renew == Renew::Whole && held {
        for name in [HEADER_LOGIN, KEY_LOGIN, session::BROWSER_OF]
            .into_iter()
            .chain(SIGN_IN_STAMPS)
        {
            session::set_session_attribute(name, None);
        }
        session::clear_login();
    }
    false
}

/// [`login_user`] for a password the request itself carries (HTTP Basic, the `authUsername` parameters), as a program sends
/// it with each one: a session that already holds this user keeps its id.
///
/// # Errors
///
/// Returns the [`login_user`] errors.
pub fn login_request_user(username: &str, password: &str) -> Result<(), Error> {
    let renew = password_login(username, password)?;
    let signed_in = leave_other_user(renew);
    if renew == Renew::Whole {
        session::rotate_on_password_login()?;
    }
    if signed_in {
        session::set_session_attribute(HEADER_LOGIN, None);
        session::set_session_attribute(KEY_LOGIN, None);
    }
    Ok(())
}

/// [`login_user`] for a request that gives the second factor's code beside the password, as the Desktop, Mobile and remote
/// terminal clients do at `/rest/login`: a session whose sign-in already waits for this account's code stays in that
/// attempt, so the code that was sent for it is taken. A wrong password ends the attempt.
///
/// # Errors
///
/// Returns the [`login_user`] errors.
pub fn login_user_with_code_to_come(username: &str, password: &str) -> Result<(), Error> {
    let waiting = pre_authc::waiting_attempt()?;
    login_user(username, password)?;
    if let Some(waiting) = waiting {
        pre_authc::keep_attempt(&waiting);
    }
    Ok(())
}

/// The session attribute that holds the stored hash of the login key that began the session's login. The login goes on
/// by the session's cookie only while the key is in date ([`key_login_stands`]). A sign-in by a person takes it off.
pub(crate) const KEY_LOGIN: &str = "moquiKeyLogin";

/// Whether the bound session's login of `user_id` still stands by the key that began it; one no key began does.
///
/// # Errors
///
/// Returns a storage error when the key cannot be read.
pub(super) fn key_login_stands(user_id: &str) -> Result<bool, Error> {
    match session::session_attribute(KEY_LOGIN).filter(|hashed| !hashed.is_empty()) {
        Some(hashed) => Ok(login_key_user_by_hash(&hashed)?.as_deref() == Some(user_id)),
        None => Ok(true),
    }
}

/// The session attribute that marks a session whose user came by a request header (Basic, `api_key`, `login_key`,
/// `authUsername`) rather than the login form: the user id. A program holding a key gets such a session and its token
/// from one request; it is never a person deciding an agent's approval ([`header_login_session`]).
pub(crate) const HEADER_LOGIN: &str = "moquiHeaderLogin";

/// Mark the bound session as one whose user came by a request header ([`HEADER_LOGIN`]).
pub fn note_header_login() {
    let user_id = crate::user::current_user_id().ok().flatten().unwrap_or_default();
    session::set_session_attribute(HEADER_LOGIN, Some(&user_id));
}

/// Whether the bound session's user came by a request header, not the login form: such a session never decides an
/// agent's approval, whatever cookie and token it later presents.
pub fn header_login_session() -> bool {
    session::session_attribute(HEADER_LOGIN).is_some_and(|user_id| !user_id.is_empty())
}

/// Check the password and set the user for one piece of work, as Java's `loginUser` paired with `logoutLocal`. The
/// bound session keeps its id, and dropping the returned guard puts back the user, locale and time zone the context
/// had before. A failed login is undone the same way. A password that waits for a second factor is of nobody signed in:
/// the work does not run as another user the context had.
///
/// # Errors
///
/// Returns the [`login_user`] errors.
pub(crate) fn login_user_local(username: &str, password: &str) -> Result<LocalLogin, Error> {
    let restore = LocalLogin(session::identity());
    let renew = password_login(username, password)?;
    if renew == Renew::Whole && session::session_attribute_flag(AUTHC_FACTOR_REQUIRED) {
        session::clear_login();
    }
    Ok(restore)
}

/// The identity a [`login_user_local`] replaced. Dropping it puts that identity back.
#[must_use = "dropping the guard logs the local user out"]
pub(crate) struct LocalLogin(session::Identity);

impl Drop for LocalLogin {
    fn drop(&mut self) {
        session::restore_identity(&self.0);
    }
}

/// What of the bound session a right password renews.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Renew {
    /// Its id and session token: it held another user or none.
    Whole,
    /// Its id: it held this user, whose open pages keep the token.
    Id,
}

/// The password check and login of [`login_user`], and what the session renews for it. Credentials that are not valid
/// are noted for the web protection.
fn password_login(username: &str, password: &str) -> Result<Renew, Error> {
    let checked = if username.is_empty() || password.is_empty() {
        // A blank form tried no password, so it is not a failure web protection counts.
        pre_authc::clear();
        Err(Error::new(INVALID_LOGIN))
    } else {
        noting_invalid(check_password_login(username, password))
    };
    let (result, factor) = match &checked {
        Err(_) => (SignInResult::Refused, "none"),
        Ok(_) if session::session_attribute_flag(AUTHC_FACTOR_REQUIRED) => (SignInResult::CodeAsked, "asked"),
        Ok(_) => (SignInResult::SignedIn, "none"),
    };
    log_sign_in(result, Credential::Password, factor, username, "");
    checked
}

/// Log a sign-in attempt ([`security_events::note_sign_in`]) from this work's client. The user is `user_id`, else for one
/// that signed in the user now signed in.
fn log_sign_in(result: SignInResult, credential: Credential, factor: &str, username: &str, user_id: &str) {
    let signed_in = (user_id.is_empty() && result == SignInResult::SignedIn)
        .then(|| session::current_user_id().ok().flatten())
        .flatten()
        .unwrap_or_default();
    // a password in the request's own headers comes with each request of a program, as its key or app password does
    let basic = || {
        crate::web::current_request().is_some_and(|request| {
            request
                .header("authorization")
                .is_some_and(|value| crate::web::basic_credentials(value).is_some())
        })
    };
    security_events::note_sign_in(&SignIn {
        result,
        method: credential.method(),
        factor,
        username,
        user_id: if user_id.is_empty() { &signed_in } else { user_id },
        address: &client_ip(),
        each_request: match credential {
            Credential::Key | Credential::AppPassword => true,
            Credential::Password => basic(),
            _ => false,
        },
    });
}

/// [`log_sign_in`] of an attempt that signed in or was refused, as `result` says.
fn log_sign_in_result<T, E>(
    result: &Result<T, E>,
    credential: Credential,
    factor: &str,
    username: &str,
    user_id: &str,
) {
    let ended = if result.is_ok() {
        SignInResult::SignedIn
    } else {
        SignInResult::Refused
    };
    log_sign_in(ended, credential, factor, username, user_id);
}

/// The invalid login error for a credential that is not valid (an unknown, ended or another user's key or app
/// password), logged as an attempt of `username` (empty for a key, which names nobody) and noted for the web protection. A valid key or app password the account's gate then refuses (a lock
/// window) tried nothing wrong and is not noted (SEC-WEB-03).
fn refused_credential(credential: Credential, username: &str) -> Error {
    log_sign_in(SignInResult::Refused, credential, "none", username, "");
    crate::web::note_auth_failure();
    Error::new(INVALID_LOGIN)
}

/// `result`, noted with [`crate::web::note_auth_failure`] when it is the invalid login error.
fn noting_invalid<T>(result: Result<T, Error>) -> Result<T, Error> {
    if result.as_ref().is_err_and(|err| err.message() == INVALID_LOGIN) {
        crate::web::note_auth_failure();
    }
    result
}

fn check_password_login(username: &str, password: &str) -> Result<Renew, Error> {
    pre_authc::clear();
    if username.is_empty() || password.is_empty() {
        return Err(Error::new(INVALID_LOGIN));
    }
    // The login reads and writes the user's own account whatever the caller may do.
    let _authz = without_authz();
    let facade = entity_facade()?;
    let now = now_millis();
    let (account, checking) = gate_password(&facade, username, password, now, || find_username(&facade, username))?;
    // a display account has no sign-in of its own, whatever password someone gave it (user/device.rs)
    if is_display_account(&account) {
        drop(checking);
        refuse_unchecked(username, password, now);
        return Err(Error::new(INVALID_LOGIN));
    }
    // an address outside the account's or its groups' ipAllowed is refused before the password is compared, with the
    // invalid login error, so a client there cannot tell a right password from a wrong one (SEC-WEB-90)
    if let Err(err) = check_ip_allowed(&account, &client_ip(), Address::Required) {
        drop(checking);
        refuse_unchecked(username, password, now);
        save_history(&text_field(&account, "userId"), false);
        return Err(err);
    }
    let renew = if session::current_user_id()?.as_deref() == Some(text_field(&account, "userId").as_str()) {
        Renew::Id
    } else {
        Renew::Whole
    };
    // Once the account passes the gate every outcome is kept in the login history, a pending second factor as one
    // that did not log in and waits for its code.
    let outcome = authenticate(&facade, &account, password, now);
    let attempt = match &outcome {
        Ok(Checked::LoggedIn) => Attempt::signed_in(field_i64(&account, "successiveFailedLogins")),
        Ok(Checked::SecondFactor) => Attempt::of_result(CODE_ASKED),
        Err(_) => Attempt::default(),
    };
    save_attempt(&text_field(&account, "userId"), &attempt);
    outcome.map(|_| renew)
}

/// The account gate in front of a password compare: the account `find` reads, when it is there and [`gate_account`]
/// passes it, with its place among the checks of that user running now. An unknown or refused account takes an argon2
/// verify, so the time does not tell it from a wrong password; a refusal during a lock window counts as a failed login.
/// No more of the user's checks run at once than the failures the account has left, so concurrent guesses cannot all
/// pass the gate before the first failure is counted. Another waits for one to end and reads the account again. One at
/// a time, the checks are Java's. The guesses of a `name` with no account, or of a closed one, wait for each other as
/// well ([`refuse_unchecked`]).
fn gate_password(
    facade: &EntityFacade,
    name: &str,
    password: &str,
    now: i64,
    find: impl Fn() -> Result<Option<EntityValue>, Error>,
) -> Result<(EntityValue, LoginCheck), Error> {
    loop {
        let Some(account) = find()? else {
            refuse_unchecked(name, password, now);
            return Err(Error::new(INVALID_LOGIN));
        };
        match gate_once(facade, &account, now) {
            Err(err) => {
                if signin_core::in_lock_window(&account, now, policy::disable_minutes()) {
                    password::burn_verify(password);
                } else {
                    refuse_unchecked(name, password, now);
                }
                return Err(err);
            }
            Ok(Some(checking)) => return Ok((account, checking)),
            Ok(None) => LoginCheck::wait(&text_field(&account, "userId")),
        }
    }
}

/// The work of a wrong password for a sign-in as `name` that is refused with nothing compared: there is no such account,
/// or it is closed or not allowed from here. Guesses sent at once then answer as those of an account do, one waiting for
/// another until its failures lock it, which is kept in memory for a bounded number of names ([`UnknownNames`]; ASVS
/// 6.3.8). It locks nobody out: nothing here is read for an account that is checked.
fn refuse_unchecked(name: &str, password: &str, now: i64) {
    let logins = LoginCheck::checking();
    let key = logins.unknown.key(name);
    // no user id is one: a user id of this form would have to be this process's hash of a name
    let place = format!("?{key:016x}");
    while let Some(left) = logins.unknown.left(key, now) {
        let Some(checking) = LoginCheck::enter(&place, left) else {
            LoginCheck::wait(&place);
            continue;
        };
        password::burn_verify(password);
        std::thread::sleep(logins.unknown.count_time());
        logins.unknown.count(key, now);
        drop(checking);
        return;
    }
    password::burn_verify(password);
}

/// One pass of the gate in front of a credential that counts as a login when wrong (a password, a second factor's
/// code): [`gate_account`], then a place among the user's checks running now, `None` when the failures the account has
/// left are all taken.
fn gate_once(facade: &EntityFacade, account: &EntityValue, now: i64) -> Result<Option<LoginCheck>, Error> {
    gate_account(facade, account, now, Credential::Password)?;
    let left = policy::max_failures() + 1 - field_i64(account, "successiveFailedLogins").unwrap_or(0);
    Ok(LoginCheck::enter(&text_field(account, "userId"), left))
}

/// The old password of a password change (`update#Password`, `ec.user.checkOldPassword`), behind the gate of a password
/// login ([`gate_password`]): [`Proof::Password`] for the account's current password, [`Proof::ResetPassword`] for a reset
/// password while that is in date (`password/@email-expire-hours`), [`Proof::SignInCode`] for a sign-in code until its own
/// end. Every refusal is the same `None`, whether the account
/// is unknown (`user_id` empty or not found), locked, terminated, not allowed from this address (`ipAllowed`) or the
/// password wrong, and takes as long; a wrong password counts as a failed login, and each refusal is noted for the web
/// protection (SEC-WEB-02, SEC-ADM-02). `given` is what the caller named the user by, for a refusal whose `user_id` is
/// empty: guesses for one name wait for each other also when it has no account ([`refuse_unchecked`]).
///
/// # Errors
///
/// Returns a storage error when the account cannot be read or the failure cannot be counted.
pub fn check_old_password(user_id: &str, old_password: &str, given: &str) -> Result<Option<Proof>, Error> {
    let checked = match old_password_proof(user_id, old_password, given) {
        Err(err) if err.message() == INVALID_LOGIN => Ok(None),
        other => other,
    };
    if matches!(checked, Ok(None)) {
        log_sign_in(SignInResult::Refused, Credential::Password, "none", "", user_id);
        crate::web::note_auth_failure();
    }
    checked
}

fn old_password_proof(user_id: &str, old_password: &str, given: &str) -> Result<Option<Proof>, Error> {
    if old_password.is_empty() {
        return Ok(None);
    }
    let _authz = without_authz();
    let facade = entity_facade()?;
    let now = now_millis();
    let name = if given.is_empty() { user_id } else { given };
    let (account, checking) = gate_password(&facade, name, old_password, now, || {
        if user_id.is_empty() {
            return Ok(None);
        }
        find_user_id(&facade, user_id)
    })?;
    // refused before the compare, as a sign-in from this address is ([`check_password_login`])
    if let Err(err) = check_ip_allowed(&account, &client_ip(), Address::Required) {
        drop(checking);
        refuse_unchecked(name, old_password, now);
        save_history(&text_field(&account, "userId"), false);
        return Err(err);
    }
    burn_rest(&account, old_password);
    if password_ok(&account, old_password)? {
        return Ok(Some(Proof::Password));
    }
    if let Some(proof) = reset_proof(&facade, &account, old_password, now)? {
        return Ok(Some(proof));
    }
    increment_failed(&facade, &text_field(&account, "userId"))?;
    Ok(None)
}

/// Count a failed login of `user_id` (`increment#UserAccountFailedLogins`, `ec.user.countFailedLogin`), as a wrong
/// password is counted ([`increment_failed`]): committed at once, and each of failures counted at once counted.
///
/// # Errors
///
/// Returns a storage error, and an error when there is no such account.
pub fn count_failed_login(user_id: &str) -> Result<(), Error> {
    let _authz = without_authz();
    increment_failed(&entity_facade()?, user_id)
}

/// Asked by a login for the place of its visit's address ([`look_up_visit_address`]).
const VISIT_ADDRESS_SERVICE: &str = "org.moqui.impl.ServerServices.get#VisitClientIpData";
/// The service that compares a code with the user's factors, with no count (`UserServices.xml`).
const COMPARE_CODE: &str = "org.moqui.impl.UserServices.compare#UserAuthcFactorCode";
/// The service that compares a code with the account's recovery of a lost factor, with no count.
const COMPARE_RECOVERY_CODE: &str = "org.moqui.impl.FactorRecoveryServices.compare#RecoveryCode";
/// The service that cancels an account's open recovery when a factor of its own was used.
const CANCEL_RECOVERY: &str = "org.moqui.impl.FactorRecoveryServices.cancel#OnFactorUse";
const FACTOR_RECOVERY: &str = "moqui.security.FactorRecovery";

/// A second factor's code that stands in for a login (`validate#UserAuthcFactorCode` with `countFailure`,
/// `ec.user.checkCountedCode`), behind the gate of a password login ([`gate_once`]): an unknown or terminated account
/// is refused, one still disabled is counted and refused with its code unchecked, no more of the user's codes are
/// compared at once than the failures the account has left, and a wrong code counts as a failed login by the password's
/// compare-and-set ([`increment_failed`]). A code past the failures left is counted and refused unchecked rather than
/// kept waiting, as a password is: a code is checked inside its caller's transaction, whose connection a wait would
/// hold. So codes sent at once are bounded by the lock as passwords are (SEC-WEB-87). A refusal and a wrong code are
/// noted for the web protection. The factor the code was for, or `None`.
///
/// # Errors
///
/// Returns a storage error when the account cannot be read or the failure cannot be counted, and the compare
/// service's errors.
pub fn check_counted_code(user_id: &str, code: &str) -> Result<Option<String>, Error> {
    let checked = counted_code(user_id, code, COMPARE_CODE, &[]);
    // a right one signs nobody in itself: the sign-in it finishes has its own line
    if !matches!(checked, Ok(Some(_))) {
        log_sign_in(SignInResult::Refused, Credential::FactorCode, "code", "", user_id);
    } else {
        cancel_recovery(user_id);
    }
    checked
}

/// The code of a recovery of a lost factor (`moqui.security.FactorRecovery`): behind the same gate as
/// [`check_counted_code`], and counted as a failed login when wrong. `site_id` is the PASS site it is given at, empty for
/// this server's own pages. The recovery's id, or `None`. It is no factor's code: it opens the setting up of a new factor
/// and finishes no sign-in.
///
/// # Errors
///
/// As [`check_counted_code`].
pub fn check_counted_recovery_code(user_id: &str, code: &str, site_id: &str) -> Result<Option<String>, Error> {
    let checked = counted_code(user_id, code, COMPARE_RECOVERY_CODE, &[("siteId", site_id)]);
    if !matches!(checked, Ok(Some(_))) {
        log_sign_in(
            SignInResult::Refused,
            Credential::FactorCode,
            "recovery code",
            "",
            user_id,
        );
    }
    checked
}

/// A right code of the account's own factor shows that the factor is not lost: an open recovery ends with it, whoever
/// asked for that. In the caller's transaction, as the taking of the code is. The sign-in goes on when the recovery cannot
/// be ended: the error is logged, and the owner has the notice's Cancel link.
fn cancel_recovery(user_id: &str) {
    let _authz = without_authz();
    if let Err(err) = cancel_open_recovery(user_id) {
        tracing::error!("The open factor recovery of user {user_id}, whose factor was used, was not cancelled: {err}");
    }
}

fn cancel_open_recovery(user_id: &str) -> Result<(), Error> {
    let open = entity_facade()?
        .find(FACTOR_RECOVERY)?
        .eq("userId", Value::string(user_id))
        .condition(Condition::is_in(
            "statusId",
            ["FrecRequested", "FrecReady"].map(Value::string).to_vec(),
        ))
        .use_cache(false)
        .count()?;
    if open > 0 {
        let parameters = BTreeMap::from([("userId".to_string(), Value::string(user_id))]);
        crate::service::sync(CANCEL_RECOVERY, &parameters)?;
    }
    Ok(())
}

/// A code behind the login gate, compared by `compare` (its `verified` and `factorId`) with `extra` parameters.
fn counted_code(user_id: &str, code: &str, compare: &str, extra: &[(&str, &str)]) -> Result<Option<String>, Error> {
    if user_id.is_empty() {
        crate::web::note_auth_failure();
        return Ok(None);
    }
    let _authz = without_authz();
    let facade = entity_facade()?;
    let Some(account) = find_user_id(&facade, user_id)? else {
        crate::web::note_auth_failure();
        return Ok(None);
    };
    let _checking = match gate_once(&facade, &account, now_millis()) {
        Ok(Some(checking)) => checking,
        Ok(None) => {
            tracing::warn!("A second factor code of user {user_id} came past the failures left; counted, not checked");
            increment_failed(&facade, user_id)?;
            crate::web::note_auth_failure();
            return Ok(None);
        }
        Err(err) if err.message() == INVALID_LOGIN => {
            crate::web::note_auth_failure();
            return Ok(None);
        }
        Err(err) => return Err(err),
    };
    let parameters = [("userId", user_id), ("code", code)]
        .iter()
        .chain(extra)
        .map(|(name, value)| ((*name).to_string(), Value::string(*value)))
        .collect();
    let compared = crate::service::sync(compare, &parameters)?;
    let verified = compared.get("verified").is_some_and(super::factor::truthy);
    let factor_id = verified.then(|| {
        compared
            .get("factorId")
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    });
    if factor_id.is_none() {
        increment_failed(&facade, user_id)?;
        crate::web::note_auth_failure();
    }
    Ok(factor_id)
}

/// Take a second factor's code once (`compare#UserAuthcFactorCode`, `ec.user.takeFactorCode`): a single-use code ends
/// (`thruDate` now) only while it has not ended, and an authenticator factor keeps `step` only while its last step taken
/// is before it. One conditional update in the caller's transaction (its held rows written first), so of two right
/// submissions of one code only one takes it: the database holds the second's update until the first's transaction
/// ends, and then it matches no row. A caller that rolls back gives the code back. True when this call took it.
///
/// # Errors
///
/// Returns a storage error.
pub fn take_factor_code(factor_id: &str, step: Option<i64>) -> Result<bool, Error> {
    let _authz = without_authz();
    let facade = entity_facade()?;
    let tx = facade.transactions_for(USER_AUTHC_FACTOR)?;
    // the caller's entity writes held in a transaction-cache frame go first, and its reads are forgotten, as for any
    // raw SQL in a frame (plans/archive/TX-Cache.md D1)
    crate::entity::cache::flush_before_sql(&facade, &tx)?;
    let Some(step) = step else {
        let Some(row) = facade
            .find(USER_AUTHC_FACTOR)?
            .eq("factorId", Value::string(factor_id))
            .one()?
        else {
            return Ok(false);
        };
        let read = row.get("thruDate").cloned().unwrap_or(Value::Null);
        return take_single_use(&facade, &tx, factor_id, &read, now_millis());
    };
    let condition = Condition::and(vec![
        Condition::equals("factorId", Value::string(factor_id)),
        Condition::or(vec![
            Condition::is_null("lastTotpStep"),
            Condition::less("lastTotpStep", Value::I64(step)),
        ]),
    ]);
    update_factor(&facade, &tx, "lastTotpStep", Value::I64(step), &condition)
}

/// Take a single-use code whose `thruDate` was read as `read`, at `now` (epoch millis): one already ended is not taken,
/// and the update matches only the `thruDate` read, so of two takes that read it only the first ends the code,
/// whatever the time of each (a printed code ends in a year and a sent one in minutes, so the row's own date is not
/// enough: a later take's update, which the database re-checks once the first commits, would match a date set by the
/// first after its own `now`).
fn take_single_use(
    facade: &EntityFacade,
    tx: &crate::transaction::TransactionManager,
    factor_id: &str,
    read: &Value,
    now: i64,
) -> Result<bool, Error> {
    if value_millis(read).is_some_and(|thru| thru <= now) {
        return Ok(false);
    }
    let by_id = Condition::equals("factorId", Value::string(factor_id));
    let as_read = if read.is_null() {
        Condition::is_null("thruDate")
    } else {
        Condition::equals("thruDate", read.clone())
    };
    update_factor(
        facade,
        tx,
        "thruDate",
        stamp_value(now),
        &Condition::and(vec![by_id, as_read]),
    )
}

/// `UPDATE` one field of a factor (and its `lastUpdatedStamp`) where `condition` holds, in `tx`: true when a row changed.
fn update_factor(
    facade: &EntityFacade,
    tx: &crate::transaction::TransactionManager,
    column: &str,
    set: Value,
    condition: &Condition,
) -> Result<bool, Error> {
    if facade.sim_active() {
        // a try or a preview takes the code in the sim's copy of the factor
        let found = facade
            .find(USER_AUTHC_FACTOR)?
            .condition(condition.clone())
            .use_cache(false);
        return Ok(found.update_all([(column.to_string(), set)])? > 0);
    }
    let (statement, stamped) = facade.with_entity(USER_AUTHC_FACTOR, |entity, dialect, _| {
        let stamped = entity.has_field("lastUpdatedStamp");
        let columns: &[&str] = if stamped {
            &[column, "lastUpdatedStamp"]
        } else {
            &[column]
        };
        Ok((sql_update(entity, dialect, columns, Some(condition))?, stamped))
    })?;
    let mut params = vec![set];
    if stamped {
        params.push(now_value());
    }
    params.extend(statement.params);
    let updated = crate::entity::exec::execute_tx(tx, &statement.sql, &params)?;
    Ok(updated > 0)
}

/// What `plain` is of the account beside its password, both always argon2 and each for its own time: a reset password
/// (`reset#Password`), the last one mailed or one mailed before it (`UserResetPassword`), or the sign-in code somebody made
/// for it (`issue#SignInCode`), however its digits are spaced. One with no set date is ended.
fn reset_proof(facade: &EntityFacade, account: &EntityValue, plain: &str, now: i64) -> Result<Option<Proof>, Error> {
    let life = policy::email_expire_hours().saturating_mul(3_600_000);
    let matches = |row: &EntityValue, given: &str| {
        let hash = text_field(row, "resetPassword");
        Ok::<_, Error>(!hash.is_empty() && password::passwords_match(given, &hash, "argon2", "", false)?)
    };
    let rows = facade
        .find(RESET_PASSWORD)?
        .eq("userId", Value::string(text_field(account, "userId")))
        .list()?;
    let last = [(account, "resetPasswordSetDate")];
    let earlier = rows.iter().filter(|row| !is_sign_in_code(row));
    for (row, date) in last.into_iter().chain(earlier.map(|row| (row, "fromDate"))) {
        let in_date = field_millis(row, date).is_some_and(|set_at| now <= set_at.saturating_add(life));
        if in_date && matches(row, plain)? {
            return Ok(Some(Proof::ResetPassword));
        }
    }
    if let Some(digits) = code_digits(plain) {
        for row in rows.iter().filter(|row| sign_in_code_open(row, now)) {
            if matches(row, &digits)? {
                return Ok(Some(Proof::SignInCode));
            }
        }
    }
    Ok(None)
}

/// Whether a `UserResetPassword` row is a sign-in code: a mailed reset password has no maker and no end of its own.
fn is_sign_in_code(row: &EntityValue) -> bool {
    !text_field(row, "issuedByUserId").is_empty() || field_millis(row, "expireDate").is_some()
}

fn sign_in_code_open(row: &EntityValue, now: i64) -> bool {
    is_sign_in_code(row) && field_millis(row, "expireDate").is_some_and(|end| now < end)
}

/// The digits of a sign-in code as it was typed, with spaces or hyphens or without, `None` for what has not its form.
fn code_digits(plain: &str) -> Option<String> {
    let digits: String = plain.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    (digits.len() == 16 && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

/// The id of the account's sign-in code while it is open: `issue#SignInCode` ends the one before it.
pub(super) fn open_sign_in_code(facade: &EntityFacade, user_id: &str) -> Result<Option<String>, Error> {
    let now = now_millis();
    crate::entity::cache::forget_frame_reads(facade, RESET_PASSWORD);
    let rows = facade
        .find(RESET_PASSWORD)?
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .list()?;
    let open = rows.iter().find(|row| sign_in_code_open(row, now));
    Ok(open.map(|row| text_field(row, "userResetPasswordId")))
}

/// What [`authenticate`] ended with.
enum Checked {
    /// The password was right and the user waits for a second factor.
    SecondFactor,
    /// The user is logged in.
    LoggedIn,
}

/// The password and post-password checks of [`check_password_login`].
fn authenticate(facade: &EntityFacade, account: &EntityValue, password: &str, now: i64) -> Result<Checked, Error> {
    // A legacy hash checks in microseconds, and one made at a lower cost sooner than one at the conf's; the rest of the
    // work keeps each as slow as an unknown user, so the time does not tell which usernames exist.
    burn_rest(account, password);
    if !password_ok(account, password)? {
        let user_id = text_field(account, "userId");
        if !user_id.is_empty() {
            increment_failed(facade, &user_id)?;
        }
        return Err(Error::new(INVALID_LOGIN));
    }
    post_password(account, now, Credential::Password)?;
    let user_id = text_field(account, "userId");
    rehash(facade, account, password);
    if !user_id.is_empty() && super::factor::second_factor_required(&user_id)? {
        pre_authc::note(account, Proof::SignIn)?;
        session::set_session_attribute(AUTHC_FACTOR_REQUIRED, Some("true"));
        return Ok(Checked::SecondFactor);
    }
    // The compare, and a hash made again, take a while. A password change, or an end of the account's access, that came
    // meanwhile ended the sessions there were, and this sign-in is not one yet: it does not stand. The password was
    // right when it was sent, so this counts no failed login. Nothing slow comes after this look. (A second factor's
    // code asks the same, `pre_authc::pre_authenticated`.)
    let stands = match PasswordStanding::of_account(account)? {
        Some(standing) => standing.holds_for(facade, &user_id)?,
        None => false,
    };
    if !stands {
        return Err(Error::new(INVALID_LOGIN));
    }
    finish_login(facade, account, true, Address::Required, Credential::Password)?;
    note_recent_auth(&user_id);
    Ok(Checked::LoggedIn)
}

/// Record the login in `UserLoginHistory` (`login/@history-store`): the time and visit are taken now, and a worker then
/// creates the row unless the user has one of its kind from the last minute: failures one a minute, a right password
/// that waits for its code and a success one a minute for each visit ([`HistoryKind`]). The minute is claimed on this
/// node first ([`HistoryWritten`]), so logins at once write one row; the worker's count covers other nodes and a
/// restart. A failure there is only logged. Password, second factor, login key, app password, SSH key and external
/// (SSO) logins are recorded; the password tried is never stored. The one row a minute also bounds what automation
/// logging in with a key on every request writes; if those volumes grow, key logins may be recorded differently.
fn save_history(user_id: &str, successful: bool) {
    let attempt = Attempt {
        successful,
        ..Attempt::default()
    };
    save_attempt(user_id, &attempt);
}

/// `UserLoginHistory.resultEnumId` of an attempt whose password was right and whose second factor's code is asked for,
/// and of the one that locked the account: the owner is told of both (`AccountNotice.js`, ASVS 6.3.5).
const CODE_ASKED: &str = "UlrCodeAsked";
const LOCKED: &str = "UlrLocked";

/// What a row of the login history says of an attempt.
#[derive(Default)]
struct Attempt<'a> {
    successful: bool,
    /// Of one that did not sign in, when there is more to say: [`CODE_ASKED`] or [`LOCKED`].
    result: Option<&'static str>,
    /// Of a sign-in with the password: the failed logins counted since the one before it, when there are any.
    failed_before: Option<i64>,
    /// Of a sign-in that was not the person's own: what the server made it for (a `LoginMadeFor` enumId).
    made_for: Option<&'a str>,
}

impl Attempt<'_> {
    fn signed_in(failed_before: Option<i64>) -> Self {
        Self {
            successful: true,
            failed_before: failed_before.filter(|failed| *failed > 0),
            ..Self::default()
        }
    }

    fn of_result(result: &'static str) -> Self {
        Self {
            result: Some(result),
            ..Self::default()
        }
    }
}

/// The field of a history row that names its session: by its visit, or where the server keeps no visits by the key it has
/// of its own, which says nothing of the client ([`session::session_key`]).
fn history_field(key: &str) -> &'static str {
    if session::is_session_key(key) {
        "sessionKey"
    } else {
        "visitId"
    }
}

/// [`save_history`] of `attempt`.
fn save_attempt(user_id: &str, attempt: &Attempt<'_>) {
    if user_id.is_empty() || !policy::login_history_store() {
        return;
    }
    let mut fields = BTreeMap::from([
        ("userId".to_string(), Value::string(user_id)),
        (
            "successfulLogin".to_string(),
            Value::string(if attempt.successful { "Y" } else { "N" }),
        ),
    ]);
    // a scoped key's login is its request's alone, of no Visit, which a declined request may take back
    let session = Some(())
        .filter(|()| !session::identity_held())
        .and_then(|()| session::session_key())
        .filter(|key| !key.is_empty());
    if let Some(key) = &session {
        fields.insert(history_field(key).to_string(), Value::string(key));
    }
    if let Some(made_for) = attempt.made_for {
        fields.insert("madeForEnumId".to_string(), Value::string(made_for));
    }
    if let Some(result) = attempt.result {
        fields.insert("resultEnumId".to_string(), Value::string(result));
    }
    if let Some(failed) = attempt.failed_before {
        fields.insert("failedBefore".to_string(), Value::I64(failed));
    }
    if !attempt.successful {
        // the visit that a refused request started goes with its transaction, so the row says itself from where it was,
        // and whether by somebody signed in to the account (a wrong old password), which is no guess from outside
        for (name, value) in session::request_client() {
            if !value.is_empty() {
                fields.insert(name.to_string(), Value::string(value));
            }
        }
        if session::current_user_id().is_ok_and(|signed_in| signed_in.as_deref() == Some(user_id)) {
            fields.insert("signedInSession".to_string(), Value::string("Y"));
        }
    }
    let Some(factory) = ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory())) else {
        tracing::warn!("UserLoginHistory create failed: no execution context");
        return;
    };
    // a failure and a success claim minutes of their own, and a success one for each visit, so a wrong password first,
    // or a key's login every minute, does not keep a sign-in from another visit out of the history, nor from the
    // new-device notice its row starts (SEC-WEB-85); failures stay one a minute, whatever visits they come by, but the
    // one that locks the account and a right password that waits for its code are not lost behind them
    let kind = match attempt.result {
        _ if attempt.successful => HistoryKind::Success(session),
        Some(CODE_ASKED) => HistoryKind::CodeAsked(session),
        Some(_) => HistoryKind::Locked,
        None => HistoryKind::Failure,
    };
    let written = factory.extension(|_| HistoryWritten::default());
    let now = now_effective_millis();
    if kind == HistoryKind::Locked {
        // its row is the attempt's, so the failure saved for it next writes no other
        if let Some(failure) = HistoryClaim::take(Arc::clone(&written), user_id, &HistoryKind::Failure, now) {
            failure.keep(true);
        }
    }
    let Some(claim) = HistoryClaim::take(written, user_id, &kind, now) else {
        return;
    };
    let pools = Arc::clone(&factory);
    let write = move || {
        pools.service_pools().spawn("UserLoginHistory create", move || {
            let stored = store_history(&claim.user_id, &kind, claim.from_date, fields);
            // a failure releases the minute (the claim's drop), so a later login is recorded
            claim.keep(stored.is_ok());
            stored
        });
    };
    // the row names the Visit, which a sign-in may have started in the transaction it runs in: written once that ended,
    // however it did (a failed login is recorded all the same)
    let tx = entity_facade()
        .and_then(|facade| facade.transactions_for(session::VISIT).map_err(Error::from))
        .ok()
        .filter(crate::transaction::TransactionManager::in_transaction);
    let Some(tx) = tx else {
        return write();
    };
    let write = Arc::new(Mutex::new(Some(write)));
    let after = || {
        let write = Arc::clone(&write);
        move || {
            if let Some(write) = moqui_lib::sync::lock(&write).take() {
                write();
            }
        }
    };
    if let Err(err) = tx.on_commit(after()).and_then(|()| tx.on_rollback(after())) {
        tracing::error!("UserLoginHistory not scheduled after the sign-in: {err}");
    }
}

/// Above this many users the claims older than a minute are pruned.
const HISTORY_CLAIMS_KEPT: usize = 1024;

/// Which minute of a user's login history a login claims: a failure's, that of a failure which locked the account, or
/// that of its session ([`session::session_key`]) for a right password that waits for its code and for a success (none for a
/// login with no session, such as a key's).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum HistoryKind {
    Failure,
    Locked,
    CodeAsked(Option<String>),
    Success(Option<String>),
}

/// The minute of login history each user's last login of each [`HistoryKind`] on this factory claimed: to its
/// `fromDate` millis. A login within a minute of a claim of its kind writes no row, without waiting for the row of the
/// other to be counted.
#[derive(Default)]
struct HistoryWritten {
    claimed: Mutex<HistoryClaims>,
}

/// The claims of [`HistoryWritten`], under one lock.
#[derive(Default)]
struct HistoryClaims {
    /// Each user's last claim of each kind.
    kinds: HashMap<(String, HistoryKind), i64>,
}

/// The minute a login claimed in [`HistoryWritten`]. Dropped without [`HistoryClaim::keep`] (the store failed, or
/// never ran), it is released.
struct HistoryClaim {
    written: Arc<HistoryWritten>,
    user_id: String,
    key: (String, HistoryKind),
    from_date: i64,
    kept: bool,
}

impl HistoryClaim {
    /// The minute from `now` for `user_id` and `kind`, or `None` when a login of that kind within the minute before
    /// claimed it. Its `fromDate` is `now`.
    fn take(written: Arc<HistoryWritten>, user_id: &str, kind: &HistoryKind, now: i64) -> Option<Self> {
        let key = (user_id.to_string(), kind.clone());
        let from_date = now;
        {
            let mut claimed = moqui_lib::sync::lock(&written.claimed);
            if claimed.kinds.get(&key).is_some_and(|stamp| *stamp > now - 60_000) {
                return None;
            }
            if claimed.kinds.len() >= HISTORY_CLAIMS_KEPT {
                claimed.kinds.retain(|_, stamp| *stamp > now - 60_000);
            }
            claimed.kinds.insert(key.clone(), from_date);
        }
        Some(Self {
            written,
            user_id: user_id.to_string(),
            key,
            from_date,
            kept: false,
        })
    }

    fn keep(mut self, kept: bool) {
        self.kept = kept;
    }
}

impl Drop for HistoryClaim {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        let mut claimed = moqui_lib::sync::lock(&self.written.claimed);
        if claimed.kinds.get(&self.key) == Some(&self.from_date) {
            claimed.kinds.remove(&self.key);
        }
    }
}

/// Create the history row in `fields` at `from_date` unless a row of the user and `kind` is there from the minute before
/// it (written by another node, or before a restart): at most one a minute. The row has an id of its own, so two nodes
/// that write at the same moment no longer meet on a key (plans/archive/Data-Model-Review.md, fault B10).
fn store_history(
    user_id: &str,
    kind: &HistoryKind,
    from_date: i64,
    mut fields: BTreeMap<String, Value>,
) -> Result<(), Error> {
    let _authz = without_authz();
    let mut find = entity_facade()?
        .find(USER_LOGIN_HISTORY)?
        .eq("userId", Value::string(user_id))
        .condition(Condition::greater("fromDate", stamp_value(from_date - 60_000)));
    find = match kind {
        HistoryKind::Failure => find
            .eq("successfulLogin", Value::string("N"))
            .condition(Condition::is_null("resultEnumId")),
        HistoryKind::Locked => find.eq("resultEnumId", Value::string(LOCKED)),
        HistoryKind::CodeAsked(_) => find.eq("resultEnumId", Value::string(CODE_ASKED)),
        HistoryKind::Success(_) => find.eq("successfulLogin", Value::string("Y")),
    };
    find = match kind {
        HistoryKind::CodeAsked(Some(key)) | HistoryKind::Success(Some(key)) => {
            find.eq(history_field(key), Value::string(key))
        }
        HistoryKind::CodeAsked(None) | HistoryKind::Success(None) => find
            .condition(Condition::is_null("visitId"))
            .condition(Condition::is_null("sessionKey")),
        HistoryKind::Failure | HistoryKind::Locked => find,
    };
    let recent = find.count()?;
    if recent > 0 {
        return Ok(());
    }
    fields.insert("fromDate".to_string(), stamp_value(from_date));
    // a Visit whose transaction was rolled back is none
    if let Some(visit_id) = fields.get("visitId").cloned() {
        let visit = entity_facade()?
            .find(session::VISIT)?
            .eq("visitId", visit_id)
            .use_cache(false)
            .one()?;
        if visit.is_none() {
            fields.remove("visitId");
        }
    }
    create_history(&fields)
}

fn create_history(fields: &BTreeMap<String, Value>) -> Result<(), Error> {
    let options = crate::service::call::CallOptions::default();
    crate::service::call::sync_checked("create#moqui.security.UserLoginHistory", fields, &options).map(|_| ())
}

/// The password checks of each user running on this factory, and a signal when one ends. A Rust-only bound on concurrent
/// guesses: Java counts a failure only after the check, so every attempt that passed the gate before it is checked.
#[derive(Default)]
struct LoginsChecking {
    running: Mutex<HashMap<String, i64>>,
    ended: Condvar,
    /// What is counted for the names no password is compared for ([`refuse_unchecked`]).
    unknown: UnknownNames,
}

/// One password check of a user in [`LoginsChecking`], until it is dropped.
struct LoginCheck {
    checking: Arc<LoginsChecking>,
    user_id: String,
}

impl LoginCheck {
    fn checking() -> Arc<LoginsChecking> {
        ExecutionContext::with_current(|ctx| ctx.factory().extension(|_| LoginsChecking::default())).unwrap_or_default()
    }

    /// A check of `user_id`, or `None` when `left` (at least one) of them already run. An empty user id is not counted.
    fn enter(user_id: &str, left: i64) -> Option<Self> {
        let checking = Self::checking();
        if !user_id.is_empty() {
            let mut running = moqui_lib::sync::lock(&checking.running);
            let count = running.entry(user_id.to_string()).or_insert(0);
            if *count >= left.max(1) {
                return None;
            }
            *count += 1;
        }
        Some(Self {
            checking,
            user_id: user_id.to_string(),
        })
    }

    /// Wait until a check of `user_id` ends, or a second passes.
    fn wait(user_id: &str) {
        let checking = Self::checking();
        let running = moqui_lib::sync::lock(&checking.running);
        if running.get(user_id).is_some_and(|count| *count > 0) {
            drop(moqui_lib::sync::wait_timeout(
                &checking.ended,
                running,
                Duration::from_secs(1),
            ));
        }
    }
}

impl Drop for LoginCheck {
    fn drop(&mut self) {
        if self.user_id.is_empty() {
            return;
        }
        let mut running = moqui_lib::sync::lock(&self.checking.running);
        if let Some(count) = running.get_mut(&self.user_id) {
            *count -= 1;
            if *count <= 0 {
                running.remove(&self.user_id);
            }
        }
        drop(running);
        self.checking.ended.notify_all();
    }
}

/// Authorization is off while the login code reads and writes the user tables.
pub(super) fn without_authz() -> Option<crate::context::AuthzGuard> {
    ExecutionContext::with_current(|ctx| ctx.disable_authz())
}

/// Set the in-memory user without checking the password. A bound web session that held another user or none moves to
/// a new id ([`internal_login`]).
///
/// # Errors
///
/// Returns an error when the account is unknown, disabled, terminated, or needs a password change.
pub fn internal_login_user(username: &str) -> Result<(), Error> {
    internal_login_user_verified(username, false)
}

/// [`internal_login_user`], where the caller says whether it verified the second factor's code of this sign-in
/// (`second_factor_verified`). Only such a login, finishing a sign-in whose password this session checked, is a strong
/// sign-in ([`LAST_STRONG_AUTH`]); the session's flags alone never are. With a verified code and no such sign-in waiting
/// nobody is signed in: the password changed, the account's access was ended or the time passed while the code was checked.
///
/// # Errors
///
/// As [`internal_login_user`], and the invalid login error when the sign-in the code finishes stands no more.
pub fn internal_login_user_verified(username: &str, second_factor_verified: bool) -> Result<(), Error> {
    // The login that finishes a second factor: the password of this user was checked in this session, and the caller
    // verified the code. It is a sign-in (note_recent_auth); other internal logins (jobs, a verified callback) are not.
    // The first code of the factor that a recovery set up finishes one as well.
    let waits = |step| -> Result<bool, Error> {
        Ok(pre_authc::pre_authenticated(step)?.is_some_and(|waiting| waiting.username == username))
    };
    let finishes_factor = !username.is_empty()
        && ((session::session_attribute_flag(AUTHC_FACTOR_REQUIRED) && waits(pre_authc::Step::SignIn)?)
            || (second_factor_verified && waits(pre_authc::Step::Enrol)?));
    if second_factor_verified && !finishes_factor {
        log_sign_in(SignInResult::Refused, Credential::FactorFinish, "code", username, "");
        return Err(Error::new(INVALID_LOGIN));
    }
    // the password step of a sign-in this finishes checked the address; a job's or a run-as login has none
    let credential = if finishes_factor {
        Credential::FactorFinish
    } else {
        Credential::Internal
    };
    // read before the sign-in ends the count
    let failed_before = finishes_factor.then(|| failures_counted(username)).flatten();
    let (user_id, result) = internal_login(username, false, finishes_factor, Address::IfGiven, credential);
    // the password step of such a sign-in was recorded as not logged in; this is where it logs in (SEC-WEB-85)
    if finishes_factor {
        if let Some(user_id) = &user_id {
            let attempt = if result.is_ok() {
                Attempt::signed_in(failed_before)
            } else {
                Attempt::default()
            };
            save_attempt(user_id, &attempt);
        }
        let factor = if second_factor_verified { "code" } else { "asked" };
        log_sign_in_result(&result, credential, factor, username, "");
    } else if result.as_ref().is_err_and(|err| err.message() == INVALID_LOGIN) {
        // an unknown, closed or display account: the refusal's text alone is in no log
        log_sign_in(
            SignInResult::Refused,
            credential,
            "none",
            username,
            user_id.as_deref().unwrap_or_default(),
        );
    }
    result?;
    if finishes_factor {
        if let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) {
            note_recent_auth(&user_id);
            if second_factor_verified {
                note_strong_auth(&user_id);
            }
        }
    }
    Ok(())
}

/// The failed logins counted of the account since its last sign-in, for the history row of the one that ends the count;
/// `None` when they cannot be read, which stops no sign-in.
fn failures_counted(username: &str) -> Option<i64> {
    let _authz = without_authz();
    let account = find_username(&entity_facade().ok()?, username).ok().flatten()?;
    field_i64(&account, "successiveFailedLogins")
}

/// [`internal_login_user`] for one piece of work of a session or connection that signed in earlier by a narrow
/// credential of `scope` (an XMPP session, a channel opened with an app password, a terminal session opened with a key
/// made for it): what the work may do is what that credential may, and the async, queued and agent work it starts
/// carries the scope ([`session::set_narrow_scope`]). `None` or empty: the sign-in was whole, and so is the login.
///
/// # Errors
///
/// As [`internal_login_user`].
pub fn internal_login_scoped(username: &str, scope: Option<&str>) -> Result<(), Error> {
    internal_login_user(username)?;
    if let Some(scope) = scope.filter(|scope| !scope.is_empty()) {
        session::set_app_password_login("");
        session::set_narrow_scope(Some(scope));
    }
    Ok(())
}

/// [`internal_login_user`] for work a request of the user queued and a worker now runs as them (an async service call, a
/// job run): the one login a display account passes ([`is_display_account`]), since a device's request may queue work
/// as any request does. It signs nobody in: there is no client, and the worker's context ends with the work.
///
/// # Errors
///
/// Returns an error when the account is unknown, disabled, terminated, or needs a password change.
pub fn internal_login_queued_user(username: &str) -> Result<(), Error> {
    internal_login(username, true, false, Address::IfGiven, Credential::Internal).1
}

/// The sign-in of a person by an SSH key the host checked to be theirs (an active `UserSshKey`), from `client_ip` (the
/// SSH peer): [`internal_login_user`] as a person's sign-in, which clears the account's `hasLoggedOut` as a password or
/// a login key does, so a sign-out elsewhere earlier does not end the sessions this sign-in starts. As the SSH password
/// login, it checks the account's and its groups' `ipAllowed` against `client_ip` and is recorded in the login history
/// (SEC-FIL-89). The operations of the session after it borrow the login ([`internal_login_user`], [`logout_local`])
/// and leave the flag as it is.
///
/// # Errors
///
/// Returns an error when the account is unknown, disabled, terminated, a display account, needs a password change, or
/// may not sign in from `client_ip`.
pub fn login_ssh_key_user(username: &str, client_ip: &str) -> Result<(), Error> {
    with_client_ip(client_ip, || recorded_login(username, true, Credential::SshKey))
}

/// Whether `username`'s account may sign in now, read only: it is known, not disabled for good, not terminated, not a
/// display account, and owes no password change; a lock window of its password does not stop an open session or a
/// credential that is not the password (Sealed-Secrets §3.6). Unlike [`internal_login_user`] it changes nothing: no session, no
/// failed-login count, no visit, so a check at each request of an open connection (SSH, SEC-FIL-11) leaves the counts
/// a password guess is held to as they are.
///
/// # Errors
///
/// Returns the entity facade's error.
pub fn account_may_sign_in(username: &str) -> Result<bool, Error> {
    if username.is_empty() {
        return Ok(false);
    }
    let _authz = without_authz();
    let facade = entity_facade()?;
    let Some(account) = find_username_cached(&facade, username)? else {
        return Ok(false);
    };
    let now = now_millis();
    // an open session's own check: a lock window (failed guesses of the password) does not end it (§3.6)
    Ok(
        signin_core::admit(&account, Credential::Session, now, policy::disable_minutes()).is_ok()
            && !is_display_account(&account)
            && text_field(&account, "requirePasswordChange") != "Y"
            && !password_expired(&account, now),
    )
}

/// Whether `username`'s account is open now, read only: it is known, not disabled for good, and not past its end date;
/// a lock window of its password does not stop a device with its own credential (Sealed-Secrets §3.6). Narrower than [`account_may_sign_in`]: for a device with a credential of its own (a SIP phone's
/// digest), which a pending password change, an expired account password or a display account do not concern
/// (Sealed-Secrets §3.6).
///
/// # Errors
///
/// Returns the entity facade's error.
pub fn account_open(username: &str) -> Result<bool, Error> {
    if username.is_empty() {
        return Ok(false);
    }
    let _authz = without_authz();
    let facade = entity_facade()?;
    let Some(account) = find_username_cached(&facade, username)? else {
        return Ok(false);
    };
    // a device's own digest: the account's lock window, which stops guesses of its password, does not stop it (§3.6)
    Ok(signin_core::admit(&account, Credential::SipDevice, now_millis(), policy::disable_minutes()).is_ok())
}

/// Whether the account is a display account (`UserAccount.displayAccount`, shared devices): it stands for no person
/// and nothing signs it in. Only a device credential runs as it, for one request at a time (`user/device.rs`).
pub(crate) fn is_display_account(account: &EntityValue) -> bool {
    text_field(account, "displayAccount") == "Y"
}

/// [`internal_login_user`], with the user id of the account once it passed the gate (None before), for the login history.
/// `queued` is [`internal_login_queued_user`]'s.
fn internal_login(
    username: &str,
    queued: bool,
    person: bool,
    address: Address,
    credential: Credential,
) -> (Option<String>, Result<(), Error>) {
    if username.is_empty() {
        return (None, Err(Error::new("No username specified")));
    }
    // a scoped key's login under its hold touches no second factor the session waits for
    if !session::identity_held() {
        pre_authc::clear();
    }
    let _authz = without_authz();
    let facade = match entity_facade() {
        Ok(facade) => facade,
        Err(err) => return (None, Err(err)),
    };
    // Through the entity cache: every async call and job run logs in this way as the user who queued it, and a write of
    // the account (disabling it, a new password) clears the cached row. A password login reads the row itself.
    let account = match find_username_cached(&facade, username) {
        Ok(Some(account)) => account,
        Ok(None) => return (None, Err(Error::new(INVALID_LOGIN))),
        Err(err) => return (None, Err(err)),
    };
    let now = now_millis();
    // as for a password login, an account the gate stops (disabled, terminated) has no history row; no credential of
    // the account was tried here, so nothing is counted
    if let Err(err) = gate_account(&facade, &account, now, credential) {
        return (None, Err(err));
    }
    // a display account is never signed in: not by a key, an app password, an SSH key, an identity provider, a second
    // factor or Login as, which all end here
    if is_display_account(&account) && !queued {
        return (None, Err(Error::new(INVALID_LOGIN)));
    }
    let user_id = Some(text_field(&account, "userId")).filter(|id| !id.is_empty());
    let before = session::current_user_id().ok().flatten();
    let result = post_password(&account, now, credential)
        .and_then(|()| finish_login(&facade, &account, person, address, credential))
        .and_then(|()| {
            if person && !session::identity_held() {
                session::set_session_attribute(KEY_LOGIN, None);
            }
            // A bound web session that now holds another user moves to a new id, whatever signed the user in (the
            // code of a second factor, a forced password change, a key, an identity provider), so an id planted
            // before the sign-in does not carry it (SEC-WEB-05). A queued worker has no session of its own, and a
            // session the server made for this request was never anyone else's.
            // a scoped key's login is held for its request, never the session's ([`session::hold_for_scoped_key`])
            if queued || session::identity_held() {
                return Ok(());
            }
            let proved = matches!(credential, Credential::FactorFinish | Credential::Sso);
            // nobody's session that is somebody's now is a sign-in too, as the end of a forced password change; one that
            // was another user's is Login as
            if proved || (before.is_none() && matches!(credential, Credential::Internal)) {
                // a session a header's login began before is the person's now
                session::set_session_attribute(HEADER_LOGIN, None);
                session::note_person_signed_in();
            }
            if session::session_made_for_request() {
                return Ok(());
            }
            if before != user_id {
                session::rotate_on_password_login()?;
            } else if proved {
                // its own user proved again who they are: a second factor's code, or an identity provider
                session::renew_id()?;
            }
            Ok(())
        });
    (user_id, result)
}

/// [`internal_login`] for a key, app password or identity provider login, recorded in the login history when the
/// account is known. `person`: an interactive sign-in (an identity provider's), which clears the account's
/// `hasLoggedOut` as a password does; a key or an app password authenticates a request or a client and never does, so
/// a request made with one after a sign-out elsewhere does not bring back the sessions it ended (SEC-WEB-06).
fn recorded_login(username: &str, person: bool, credential: Credential) -> Result<(), Error> {
    // a key, an app password, an SSH key or an identity provider is a credential: its path gives the client's address
    let (user_id, result) = internal_login(username, false, person, Address::Required, credential);
    let factor = if credential == Credential::Sso {
        "the provider's own"
    } else {
        "none"
    };
    log_sign_in_result(
        &result,
        credential,
        factor,
        username,
        user_id.as_deref().unwrap_or_default(),
    );
    if let Some(user_id) = user_id {
        save_history(&user_id, result.is_ok());
    }
    result
}

/// A login an identity provider vouched for (SSO): [`internal_login_user`], which replaces the session id as a password
/// login does when the session held another user or none, so a session id from before the redirect does not carry the
/// new login.
///
/// # Errors
///
/// Returns an error when the account is unknown, disabled, terminated, or not allowed from this address.
pub fn login_external_user(username: &str, authenticated_at: Option<i64>) -> Result<(), Error> {
    recorded_login(username, true, Credential::Sso)?;
    if let Some(at) = authenticated_at {
        if let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) {
            note_recent_auth_at(&user_id, at);
            note_strong_auth_at(&user_id, at);
        }
    }
    Ok(())
}

/// Log in with a `UserLoginKey`. The stored `loginKey` is [`super::password::hash_login_key`].
///
/// A `thruDate` in the past is rejected. A null `thruDate` stays valid. A cookie session that held another user or none
/// moves to a new id, as for every login ([`internal_login`]).
///
/// # Errors
///
/// Returns [`INVALID_LOGIN`](Error) when the key is empty, unknown, or expired, or the account cannot log in.
pub fn login_user_key(key: &str) -> Result<(), Error> {
    check_login_key(key, None, &[])
}

/// [`login_user_key`] for the one service `scope` names (`gateway`, the LLM gateway): an account's key, or a key made
/// for that scope alone ([`get_scoped_key`]), which every other login refuses.
///
/// # Errors
///
/// Returns [`INVALID_LOGIN`](Error) as [`login_user_key`] does, and for a key of another scope.
pub fn login_user_key_for(key: &str, scope: &str) -> Result<(), Error> {
    check_login_key(key, None, &[scope])
}

/// Recheck a socket's hashed login key without logging in, writing history, or changing its session.
/// Unknown, expired, revoked keys and accounts disabled for good or terminated have no user; a lock window of the
/// password does not end a socket (Sealed-Secrets §3.6). Where the work gives its client's address ([`client_ip`]), an
/// account not allowed from it has none either ([`session_address_allowed`]).
///
/// # Errors
/// Returns a storage error when the credential cannot be checked.
pub fn login_key_user_by_hash(hashed: &str) -> Result<Option<String>, Error> {
    let _authz = without_authz();
    let facade = entity_facade()?;
    let Some(row) = facade
        .find(USER_LOGIN_KEY)?
        .eq("loginKey", Value::string(hashed))
        .one()?
    else {
        return Ok(None);
    };
    let now = now_millis();
    if key_end(&row).is_some_and(|end| key_ended(end, now)) || KeyScope::of(&row) != KeyScope::Account {
        return Ok(None);
    }
    let user_id = text_field(&row, "userId");
    let Some(account) = find_user_id(&facade, &user_id)? else {
        return Ok(None);
    };
    Ok((!user_id.is_empty()
        && signin_core::admit(&account, Credential::Session, now, policy::disable_minutes()).is_ok()
        && session_address_allowed(&facade, &account, &client_ip(), || groups_of(&user_id))?)
    .then_some(user_id))
}

/// The user of an app password by its id, as [`login_key_user_by_hash`] is of a login key: none once it is revoked, its
/// device's key has ended or its account may not sign in. Nothing is logged in, written or changed.
///
/// # Errors
/// Returns a storage error when the credential cannot be checked.
pub fn app_password_user(app_password_id: &str) -> Result<Option<String>, Error> {
    let _authz = without_authz();
    let facade = entity_facade()?;
    let Some(row) = facade
        .find(USER_APP_PASSWORD)?
        .eq("appPasswordId", Value::string(app_password_id))
        .one()?
        .filter(|row| field_millis(row, "revokedDate").is_none())
    else {
        return Ok(None);
    };
    let user_id = text_field(&row, "userId");
    if user_id.is_empty() || !device_key_live(&facade, &row)? {
        return Ok(None);
    }
    let Some(account) = find_user_id(&facade, &user_id)? else {
        return Ok(None);
    };
    let admitted = signin_core::admit(
        &account,
        Credential::AppPassword,
        now_millis(),
        policy::disable_minutes(),
    );
    Ok(admitted.is_ok().then_some(user_id))
}

/// The user a request's own credentials name, checked before its body is read, without logging in, writing history
/// or changing a session: the `api_key` or `login_key` header ([`login_key_user_by_hash`]), else `Authorization:
/// Basic` with an app password (one made for `scope`, or any when none is given) or, when `account_password`, the
/// account password. The host asks it of an upload larger than an anonymous request may send (SEC-RTE-07) and of a DAV
/// `PUT` (SEC-FIL-04). A wrong account password counts
/// as a failed login, as the login of the same request would; none when there are no credentials or they do not hold.
///
/// # Errors
///
/// Returns a storage error when the credential cannot be checked.
pub fn credential_user(
    api_key: Option<&str>,
    login_key: Option<&str>,
    authorization: Option<&str>,
    account_password: bool,
    scope: Option<&str>,
) -> Result<Option<String>, Error> {
    if let Some(key) = present_key(api_key).or_else(|| present_key(login_key)) {
        return login_key_user_by_hash(&password::hash_login_key(key)?);
    }
    let Some((username, secret)) = authorization.and_then(crate::web::basic_credentials) else {
        return Ok(None);
    };
    if username.trim().is_empty() || secret.is_empty() {
        return Ok(None);
    }
    let _authz = without_authz();
    let facade = entity_facade()?;
    if looks_like_app_password(&secret) {
        let hashed = password::hash_login_key(&app_password_key(&secret))?;
        if let Some(row) = facade
            .find(USER_APP_PASSWORD)?
            .eq("passwordHash", Value::string(&hashed))
            .one()?
            .filter(|row| field_millis(row, "revokedDate").is_none() && scope_allows(row, scope))
        {
            if !device_key_live(&facade, &row)? {
                return Ok(None);
            }
            let user_id = text_field(&row, "userId");
            let owner = find_user_id(&facade, &user_id)?;
            // the core's one check, as the sign-in of the same request would make it: no user for an account disabled
            // for good, past its end date or a display account (Sealed-Secrets §3.6)
            if owner.is_some_and(|account| {
                super::canonical::same_username(&text_field(&account, "username"), &username)
                    && !is_display_account(&account)
                    && signin_core::admit(
                        &account,
                        Credential::AppPassword,
                        now_millis(),
                        policy::disable_minutes(),
                    )
                    .is_ok()
            }) {
                return Ok(Some(user_id));
            }
        }
    }
    if !account_password {
        return Ok(None);
    }
    let username = username.trim();
    // a name with no account does the work of a wrong password and is noted as one (ASVS 6.3.8)
    let user_id = find_username(&facade, username)?.map_or_else(String::new, |account| text_field(&account, "userId"));
    // as a sign-in, which takes no reset password
    Ok((check_old_password(&user_id, &secret, username)? == Some(Proof::Password)).then_some(user_id))
}

/// The kind of `UserLoginKey` a login by key used (`ec.user.loginKeyKind`), read from its row: what an application
/// asks of a request signed in by the `api_key` or `login_key` header, so it need not hash the key itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginKeyKind {
    /// A device's key (`deviceName`, [`get_device_key`]): the desktop or mobile client's.
    Device,
    /// An access token (`description`, `create#UserAccessToken`), for git alone ([`ACCESS_TOKEN_SCOPE`]).
    Token,
    /// A key from [`get_login_key`], with neither.
    Session,
    /// A key made for one service alone ([`get_scoped_key`]), which only that service's login takes.
    Scoped,
}

impl LoginKeyKind {
    /// The name scripts see: `device`, `token`, `session` or `scoped`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Token => "token",
            Self::Session => "session",
            Self::Scoped => "scoped",
        }
    }

    fn of(row: &EntityValue) -> Self {
        let scope = text_field(row, "scope");
        if scope == ACCESS_TOKEN_SCOPE {
            Self::Token
        } else if scope != ACCOUNT_KEY_SCOPE {
            Self::Scoped
        } else if !text_field(row, "deviceName").is_empty() {
            Self::Device
        } else {
            Self::Session
        }
    }
}

/// The scope of an access token (`create#UserAccessToken`; SEC-PFS-61): git over HTTP and the git REST
/// (`/rest/s1/moqui/git/...`, `/rest/s1/moqui/hosting/...`) take it, and every other login refuses it, so a token made for
/// git is not the account's key on the web, the REST, a socket or a PASS page.
pub const ACCESS_TOKEN_SCOPE: &str = "git";

/// The scope of the account's own key: a signed-in session's ([`get_login_key`]) or a device's ([`get_device_key`]), which
/// every login takes. Written on the row as every other scope is, so what a key opens is always said there.
pub const ACCOUNT_KEY_SCOPE: &str = "account";

/// What a key opens, by its row's `scope`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyScope {
    /// The account's own key ([`ACCOUNT_KEY_SCOPE`]), which every login takes.
    Account,
    /// One service alone.
    Service(String),
    /// Nothing said: no login takes it.
    Missing,
}

impl KeyScope {
    fn of(row: &EntityValue) -> Self {
        match text_field(row, "scope") {
            scope if scope.is_empty() => Self::Missing,
            scope if scope == ACCOUNT_KEY_SCOPE => Self::Account,
            scope => Self::Service(scope),
        }
    }
}

/// `session_user`, when the session is already signed in, is the only user the key may log in: a key for another
/// user is refused before the login, so it never takes over that session or its attributes. A key made for one scope
/// (`UserLoginKey.scope`) logs in only where `scopes` names it, and one with no scope nowhere.
fn check_login_key(key: &str, session_user: Option<&str>, scopes: &[&str]) -> Result<(), Error> {
    if key.is_empty() {
        return Err(refused_credential(Credential::Key, ""));
    }
    let hashed = password::hash_login_key(key)?;
    let _authz = without_authz();
    let facade = entity_facade()?;
    let Some(row) = facade
        .find(USER_LOGIN_KEY)?
        .eq("loginKey", Value::string(&hashed))
        .one()?
    else {
        return Err(refused_credential(Credential::Key, ""));
    };
    let user_id = text_field(&row, "userId");
    if session_user.is_some_and(|signed_in| signed_in != user_id) {
        return Err(refused_credential(Credential::Key, ""));
    }
    let service = match KeyScope::of(&row) {
        KeyScope::Account => None,
        // a presenter's sign-in key is taken by its own sign-in alone, whatever scopes a path declares
        KeyScope::Service(scope) if scope != PRESENTER_KEY_SCOPE && scopes.contains(&scope.as_str()) => Some(scope),
        KeyScope::Service(_) | KeyScope::Missing => return Err(refused_credential(Credential::Key, "")),
    };
    if let Some(end) = key_end(&row) {
        if key_ended(end, now_millis()) {
            save_history(&user_id, false);
            return Err(refused_credential(Credential::Key, ""));
        }
    }
    let Some(account) = find_user_id(&facade, &user_id)? else {
        return Err(refused_credential(Credential::Key, ""));
    };
    // a key for one service alone signs in its own request alone: the web session keeps its own identity, and gets no
    // cookie or token from it, so a later request by cookie is not the account's. Held only for the login itself, after
    // the key's own checks; a login that fails puts the session's identity back
    let held = service.is_some() && session_user.is_none() && session::hold_for_scoped_key();
    // the key began the session's login when the session had no login of this user, or one a key began
    let began = session::current_user_id()?.as_deref() != Some(user_id.as_str())
        || session::session_attribute(KEY_LOGIN).is_some();
    if let Err(err) = recorded_login(&text_field(&account, "username"), false, Credential::Key) {
        if held {
            session::release_scoped_hold();
        }
        return Err(err);
    }
    if held {
        session::note_scoped_login();
    } else if began && service.is_none() {
        session::set_session_attribute(KEY_LOGIN, Some(&hashed));
        // the session is as old as the sign-in that made the key
        if let Some(at) = key_signed_in(&row) {
            session::set_signed_in_at(at);
        }
    }
    let kind = LoginKeyKind::of(&row);
    session::set_login_key_kind(Some(kind));
    session::set_narrow_scope(service.as_deref());
    session::set_login_key_id(Some(hashed.clone()));
    if kind == LoginKeyKind::Device {
        session::set_device_key(Some(hashed.clone()));
        let used = key_use(&facade, &hashed);
        restore_key_stamps(&row, used.as_ref(), &user_id);
    }
    if service.is_some() {
        session::set_scoped_key(Some(hashed.clone()));
    }
    // a device's key shows when it was last used, in the user's device list (plans/archive/Mobile-Desktop.md, MD3)
    // which a terminal's look for changes is not, as it is asked by nobody and may write nothing
    if !text_field(&row, "deviceName").is_empty() && !crate::watch::check::checking() {
        note_key_used(&facade, &row, &hashed);
    }
    Ok(())
}

/// A re-authentication made in a request signed in by this device's key, which the key's row keeps, is this request's
/// too: the desktop and mobile clients sign every request in by the key, each a session of its own, so a
/// re-authentication kept only in the session never counted there, and every action behind `require#RecentAuth` failed
/// in the apps (plans/archive/Security-Review.md SEC-CLI-107). The session's own later stamp stays.
fn restore_key_stamps(row: &EntityValue, used: Option<&EntityValue>, user_id: &str) {
    for (name, field) in [(LAST_AUTH, "lastAuthDate"), (OPENED_SQL, "sqlRunnerDate")] {
        if let Some(at) = used.and_then(|used| field_millis(used, field)) {
            keep_later_stamp(name, at, user_id);
        }
    }
    // the strong sign-in that made the key, or the last strong re-authentication in a request it signed in
    if let Some(at) = field_millis(row, "strongAuthDate") {
        keep_later_stamp(LAST_STRONG_AUTH, at, user_id);
    }
    if let Some(at) = field_millis(row, "reauthPasswordDate") {
        if (0..=REAUTH_PASSWORD_MILLIS).contains(&(now_millis() - at)) {
            keep_later_stamp(REAUTH_PASSWORD, at, user_id);
        }
    }
}

/// Set the stamp attribute `name` to `at` for `user_id`, unless the session holds a later one of that user.
fn keep_later_stamp(name: &str, at: i64, user_id: &str) {
    let later = session::session_attribute(name)
        .and_then(|text| {
            text.split_once(' ')
                .map(|(millis, owner)| (millis.parse::<i64>().ok(), owner == user_id))
        })
        .is_some_and(|(noted, same)| same && noted.is_some_and(|noted| noted >= at));
    if !later {
        session::set_session_attribute(name, Some(&format!("{at} {user_id}")));
    }
}

/// Keep `fields`, a re-authentication's stamps, on the device's key this request signed in by, for the key's next
/// requests ([`restore_key_stamps`]); nothing for any other login. In a transaction of its own, as [`note_key_used`]: the
/// re-authentication stands whatever happens to the note.
fn note_on_device_key(fields: &[(&str, Value)]) {
    let Some(hashed) = session::device_key() else {
        return;
    };
    let _authz = without_authz();
    let facade = match entity_facade() {
        Ok(facade) => facade,
        Err(err) => {
            tracing::warn!("A device key's re-authentication was not kept for its next requests: {err}");
            return;
        }
    };
    let (on_use, on_key): (Vec<_>, Vec<_>) = fields.iter().partition(|(name, _)| KEY_USE_FIELDS.contains(name));
    let written = facade.transactions_for(USER_LOGIN_KEY).and_then(|tx| {
        tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
            if !on_key.is_empty() {
                facade
                    .find(USER_LOGIN_KEY)?
                    .eq("loginKey", Value::string(&hashed))
                    .update_all(on_key.iter().map(|(name, value)| ((*name).to_string(), value.clone())))?;
            }
            if !on_use.is_empty() {
                store_key_use(&facade, &hashed, &on_use)?;
            }
            Ok(())
        })
    });
    if let Err(err) = written {
        tracing::warn!("A device key's re-authentication was not kept for its next requests: {err}");
    }
}

/// Write a device key's `lastUsedDate`, at most once a minute (a client signs every request in by its key), in a
/// transaction of its own; the login stands whatever happens to the note.
fn note_key_used(facade: &EntityFacade, row: &EntityValue, hashed: &str) {
    let now = now_millis();
    let used = key_use(facade, hashed);
    if used
        .as_ref()
        .and_then(|used| field_millis(used, "lastUsedDate"))
        .is_some_and(|used| now - used <= 60_000)
    {
        return;
    }
    let written = facade.transactions_for(USER_LOGIN_KEY_USE).and_then(|tx| {
        tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
            store_key_use(facade, hashed, &[&("lastUsedDate", stamp_value(now))])
        })
    });
    if let Err(err) = written {
        tracing::warn!(
            "device key of {}: last use not written: {err}",
            text_field(row, "userId")
        );
    }
}

/// The use of the device key `hashed` (D4: on its own row, so a use leaves the key's alone); none before its first.
fn key_use(facade: &EntityFacade, hashed: &str) -> Option<EntityValue> {
    facade
        .find(USER_LOGIN_KEY_USE)
        .and_then(|find| find.eq("loginKey", Value::string(hashed)).use_cache(false).one())
        .unwrap_or_else(|err| {
            tracing::warn!("a device key's use was not read: {err}");
            None
        })
}

/// Write `fields` of the use of the device key `hashed`, making its row at its first use.
fn store_key_use(
    facade: &EntityFacade,
    hashed: &str,
    fields: &[&(&str, Value)],
) -> Result<(), moqui_lib::error::Error> {
    let mut made = facade.make_value(USER_LOGIN_KEY_USE)?;
    made.set("loginKey", Value::string(hashed));
    made.create_if_missing(facade)?;
    facade
        .find(USER_LOGIN_KEY_USE)?
        .eq("loginKey", Value::string(hashed))
        .update_all(fields.iter().map(|(name, value)| ((*name).to_string(), value.clone())))?;
    Ok(())
}

/// Log in with an app password (`UserAppPassword`), the password of one device's or app's client for one protocol,
/// which the web login does not take. The stored `passwordHash` is [`super::password::hash_login_key`] of the password
/// without its dashes and spaces, in lower case; the row must not be revoked, must be made for `scope` (one of
/// [`APP_PASSWORD_SCOPES`]), and must be the user's whose username is given. The account's own
/// checks then apply ([`internal_login_user`]), and `lastUsedDate` is written at most once a minute, in a transaction of
/// its own. A refusal is noted for the web protection; it is not an account failure, so guesses cannot lock the
/// account.
///
/// # Errors
///
/// Returns [`INVALID_LOGIN`](Error) when the password is empty, unknown, revoked, made for another protocol or another
/// user's, or the account cannot log in.
pub fn login_app_password(username: &str, password: &str, scope: &str) -> Result<(), Error> {
    check_app_password(username, password, scope)
}

/// Whether `password` has the form of an app password ([`new_app_password`]): as many of its letters and digits once the
/// dashes and spaces are gone. A protocol server tries such a password as an app password before the account password.
pub fn looks_like_app_password(password: &str) -> bool {
    let key = app_password_key(password);
    key.len() == APP_PASSWORD_LENGTH
        && key
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

/// The form an app password is compared in: no dashes or spaces, lower case.
pub fn app_password_key(password: &str) -> String {
    password
        .chars()
        .filter(|ch| *ch != '-' && !ch.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn check_app_password(username: &str, password: &str, scope: &str) -> Result<(), Error> {
    let key = app_password_key(password);
    if username.is_empty() || key.is_empty() {
        return Err(refused_credential(Credential::AppPassword, username));
    }
    let hashed = password::hash_login_key(&key)?;
    let _authz = without_authz();
    let facade = entity_facade()?;
    let Some(row) = facade
        .find(USER_APP_PASSWORD)?
        .eq("passwordHash", Value::string(&hashed))
        .one()?
    else {
        return Err(refused_credential(Credential::AppPassword, username));
    };
    let user_id = text_field(&row, "userId");
    if field_millis(&row, "revokedDate").is_some() {
        save_history(&user_id, false);
        return Err(refused_credential(Credential::AppPassword, username));
    }
    // made for another protocol (SEC-COM-21)
    if !scope_allows(&row, Some(scope)) {
        return Err(refused_credential(Credential::AppPassword, username));
    }
    // made for a device whose key has ended
    if !device_key_live(&facade, &row)? {
        return Err(refused_credential(Credential::AppPassword, username));
    }
    let Some(account) = find_user_id(&facade, &user_id)? else {
        return Err(refused_credential(Credential::AppPassword, username));
    };
    let account_username = text_field(&account, "username");
    // another user's app password: not a login of this row's user, so nothing is recorded
    if !super::canonical::same_username(&account_username, username) {
        return Err(refused_credential(Credential::AppPassword, username));
    }
    recorded_login(&account_username, false, Credential::AppPassword)?;
    session::set_app_password_login(&text_field(&row, "appPasswordId"));
    session::set_narrow_scope(Some(scope));
    note_app_password_used(&facade, &row);
    Ok(())
}

/// Whether the device key an app password was made for (`deviceLoginKey`, `create#UserAppPassword` `forThisDevice`) still
/// signs in: its row is there, the password's user's, and not past its `thruDate`, the test
/// `web_push::request_device_key` makes. A password made for no device is always so. The password lives only as long as
/// its key, however the key ended (a sign-out, a revoke, `revoke#AllAccess`, an end of the credential, or its expiry).
fn device_key_live(facade: &EntityFacade, row: &EntityValue) -> Result<bool, Error> {
    let hashed = text_field(row, "deviceLoginKey");
    if hashed.is_empty() {
        return Ok(true);
    }
    let Some(key) = facade
        .find(USER_LOGIN_KEY)?
        .eq("loginKey", Value::string(&hashed))
        .one()?
    else {
        return Ok(false);
    };
    Ok(text_field(&key, "userId") == text_field(row, "userId") && key_end(&key).is_none_or(|end| end > now_millis()))
}

/// Revoke the app passwords made for the device key `hashed` (its stored hash), as the key is revoked or signs out, so
/// the user's list shows them ended ([`device_key_live`] refuses them anyway). Logged: a failure leaves only the list's
/// tidying undone.
fn revoke_key_app_passwords(facade: &EntityFacade, hashed: &str) {
    if hashed.is_empty() {
        return;
    }
    let revoked = facade.find(USER_APP_PASSWORD).and_then(|find| {
        find.eq("deviceLoginKey", Value::string(hashed))
            .condition(Condition::is_null("revokedDate"))
            .update_all([("revokedDate".to_string(), now_value())])
    });
    if let Err(err) = revoked {
        tracing::warn!(error = %err, "the app passwords of a revoked device key were not revoked");
    }
}

/// Move the app passwords made for the device key `old_key` to its renewal `new_key` (both stored hashes), so the
/// phone's contacts sync outlives the old key. In the renewal's transaction ([`renew_locked`]).
fn move_key_app_passwords(facade: &EntityFacade, old_key: &str, new_key: &str) -> Result<(), Error> {
    facade
        .find(USER_APP_PASSWORD)?
        .eq("deviceLoginKey", Value::string(old_key))
        .update_all([("deviceLoginKey".to_string(), Value::string(new_key))])?;
    Ok(())
}

/// Write an app password's `lastUsedDate`, at most once a minute, in a transaction of its own; the login stands
/// whatever happens to the note of its use.
fn note_app_password_used(facade: &EntityFacade, row: &EntityValue) {
    let now = now_millis();
    if field_millis(row, "lastUsedDate").is_some_and(|used| now - used <= 60_000) {
        return;
    }
    let written = facade.make_value(USER_APP_PASSWORD).and_then(|mut used| {
        used.set("appPasswordId", Value::string(text_field(row, "appPasswordId")));
        used.set("lastUsedDate", stamp_value(now));
        let tx = facade.transactions_for(USER_APP_PASSWORD)?;
        tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
            used.update(facade)
        })
    });
    if let Err(err) = written {
        tracing::warn!(
            "app password {}: last use not written: {err}",
            text_field(row, "appPasswordId")
        );
    }
}

/// The sign-in of a protocol session whose app password the protocol verified itself (XMPP SCRAM, or a FAST token of an
/// app password): the account's checks of a key login (lock window, terminate date, a display account, `ipAllowed`
/// against the [`with_client_ip`] address), recorded in the login history, and the app password's `lastUsedDate`
/// written, as a PLAIN sign-in ([`login_app_password`]) does (SEC-COM-11, SEC-COM-22). `app_password_id` must be the
/// user's, not revoked, and made for XMPP (SEC-COM-21).
///
/// # Errors
///
/// Returns [`INVALID_LOGIN`](Error) when the app password is not the user's or is revoked, or the account may not sign
/// in from here.
pub fn login_verified_app_password(username: &str, app_password_id: Option<&str>) -> Result<(), Error> {
    let row = match app_password_id.filter(|id| !id.is_empty()) {
        Some(id) => {
            let _authz = without_authz();
            let facade = entity_facade()?;
            let Some(row) = facade
                .find(USER_APP_PASSWORD)?
                .eq("appPasswordId", Value::string(id))
                .one()?
            else {
                return Err(Error::new(INVALID_LOGIN));
            };
            let owner = find_user_id(&facade, &text_field(&row, "userId"))?;
            if field_millis(&row, "revokedDate").is_some()
                || !scope_allows(&row, Some(XMPP_SCOPE))
                || !device_key_live(&facade, &row)?
                || !owner
                    .is_some_and(|account| super::canonical::same_username(&text_field(&account, "username"), username))
            {
                return Err(Error::new(INVALID_LOGIN));
            }
            Some(row)
        }
        None => None,
    };
    recorded_login(username, false, Credential::AppPassword)?;
    session::set_app_password_login(app_password_id.unwrap_or_default());
    session::set_narrow_scope(Some(XMPP_SCOPE));
    if let Some(row) = row {
        let _authz = without_authz();
        note_app_password_used(&entity_facade()?, &row);
    }
    Ok(())
}

/// The symbols of an app password: 28 of 31 are about 138 bits (OWASP ASVS v5.0.0-11.5.1 asks 128).
const APP_PASSWORD_LENGTH: usize = 28;

/// A new app password: letters and digits that are not easily mistaken for each other, in groups of four with dashes, as
/// a device's settings screen shows it.
///
/// # Errors
///
/// Returns an error when the system random source fails.
pub fn new_app_password() -> Result<String, Error> {
    readable_secret(APP_PASSWORD_LENGTH)
}

/// `length` random letters and digits that are not easily mistaken for each other, in groups of four with dashes.
pub(super) fn readable_secret(length: usize) -> Result<String, Error> {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut out = String::with_capacity(length + length / 4);
    let mut count = 0;
    while count < length {
        let mut byte = [0_u8; 1];
        getrandom::fill(&mut byte).map_err(|err| Error::new(format!("random source failed: {err}")))?;
        // 248 is the largest multiple of 31 under 256, so every symbol is equally likely
        if byte[0] >= 248 {
            continue;
        }
        if count > 0 && count % 4 == 0 {
            out.push('-');
        }
        out.push(ALPHABET[usize::from(byte[0]) % ALPHABET.len()] as char);
        count += 1;
    }
    Ok(out)
}

/// `getLoginKey`: a new 40 character key for the logged-in user, good for `expire_hours`
/// (the conf `login-key/@expire-hours` when `None`). The key is returned once. Only its hash is
/// stored, in a transaction of its own, and the user's expired keys are removed.
///
/// This is how an API key is issued. Revoking one is deleting its `UserLoginKey` row or setting
/// its `thruDate`; [`login_user_key`] rejects either.
///
/// # Errors
///
/// Returns an error when nobody is logged in or a write fails.
pub fn get_login_key(expire_hours: Option<f64>) -> Result<String, Error> {
    make_login_key(expire_hours.unwrap_or_else(policy::login_key_expire_hours), None)
}

/// A new login key for one device of the logged-in user, named `device` in the user's device list
/// (`get#UserDeviceKeys`) and good for the conf's `login-key/@device-expire-hours`. The desktop and mobile clients sign
/// in with it (plans/archive/Mobile-Desktop.md §4, "Remote applications and authentication"); revoking it signs that device
/// out.
///
/// # Errors
///
/// Returns an error when nobody is logged in or a write fails.
pub fn get_device_key(device: &str) -> Result<String, Error> {
    let device: String = device.trim().chars().take(255).collect();
    make_login_key(
        policy::login_key_device_expire_hours(),
        Some(device.as_str()).filter(|name| !name.is_empty()),
    )
}

/// The scopes a key may be made for alone ([`get_scoped_key`]): `gateway`, the LLM gateway's `/llm/v1`; `git`
/// ([`ACCESS_TOKEN_SCOPE`]), git over HTTP and the REST resources that declare it (the framework's git and hosting
/// reads); `tasks`, the REST resources that declare it (Mantle's `my/tasks` and a repository's issues); `terminal`, the
/// framework's `terminal` resource (reading and driving terminal sessions, `moqui term`). A REST resource names the
/// scopes it takes with `key-scope` ([`request_key_scopes`]).
pub const KEY_SCOPES: [&str; 4] = ["gateway", ACCESS_TOKEN_SCOPE, "tasks", "terminal"];

/// A new key of the logged-in user that opens only `scope` (one of [`KEY_SCOPES`]), named `device` in the user's
/// device list and good for the conf's `login-key/@device-expire-hours`: a dev instance keeps one for each of a group
/// server's git, tasks and LLM gateway (plans/archive/design-dev-aide.md 21.2, question 18), where the account's own key would
/// open everything.
///
/// # Errors
///
/// Returns an error for a scope not in [`KEY_SCOPES`], when nobody is logged in, or when a write fails.
pub fn get_scoped_key(scope: &str, device: &str) -> Result<String, Error> {
    if !KEY_SCOPES.contains(&scope) {
        return Err(Error::of_kind(
            crate::context::ErrorKind::BadRequest,
            format!("{scope} is not a scope a key is made for"),
        ));
    }
    let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Err(Error::of_kind(
            crate::context::ErrorKind::AuthenticationRequired,
            "No active user, cannot get login key",
        ));
    };
    let device: String = device.trim().chars().take(255).collect();
    let device = if device.is_empty() { scope.to_string() } else { device };
    make_key_signed_in(
        &user_id,
        policy::login_key_device_expire_hours(),
        Some(device.as_str()),
        Some(scope),
        None,
        None,
        // the device it is made on, which names it when the device is signed out
        session::device_key().as_deref(),
    )
}

/// A new access token of the logged-in user, `description` in their list: a key for git alone ([`ACCESS_TOKEN_SCOPE`]),
/// good for `hours`. The token is returned once and stored hashed.
///
/// # Errors
///
/// Returns an error when nobody is logged in or a write fails.
pub(crate) fn make_access_token(hours: f64, description: &str) -> Result<String, Error> {
    let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Err(Error::of_kind(
            crate::context::ErrorKind::AuthenticationRequired,
            "No active user, cannot make an access token",
        ));
    };
    make_key(&user_id, hours, None, Some(ACCESS_TOKEN_SCOPE), Some(description))
}

/// A new key of `user_id` that opens only `scope` (one of [`KEY_SCOPES`]), as [`get_scoped_key`] makes the logged-in
/// user's own, for an administrator who sets up a client of that account (the LLM gateway's client key,
/// plans/archive/LLM-A2A-Assist2.md AS7). A key signs in as its account, so another account than the maker's is theirs to key
/// only as Login as allows: `ADMIN_LOGIN_AS`, and an account holding no access the maker lacks ([`super::held_beyond`],
/// SEC-TLS-109). Each key made for another account is logged to `moqui.monitor.audit`. The caller asks for a recent
/// sign-in, as every lasting credential needs.
///
/// # Errors
///
/// Returns an error for a scope not in [`KEY_SCOPES`], when nobody is logged in, for another account without that
/// authority or that does not exist, or when a write fails.
pub fn get_scoped_key_for(user_id: &str, scope: &str, device: &str) -> Result<String, Error> {
    if !KEY_SCOPES.contains(&scope) {
        return Err(Error::of_kind(
            crate::context::ErrorKind::BadRequest,
            format!("{scope} is not a scope a key is made for"),
        ));
    }
    let Some(maker) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Err(Error::of_kind(
            crate::context::ErrorKind::AuthenticationRequired,
            "No active user, cannot make a login key",
        ));
    };
    let device: String = device.trim().chars().take(255).collect();
    let device = if device.is_empty() { scope.to_string() } else { device };
    if user_id != maker {
        if !super::has_permission("ADMIN_LOGIN_AS")? {
            return Err(Error::of_kind(
                crate::context::ErrorKind::Unauthorized,
                format!("a key of {user_id} signs in as that account: making one needs ADMIN_LOGIN_AS"),
            ));
        }
        if let Some(reason) = super::held_beyond(user_id)? {
            return Err(Error::of_kind(
                crate::context::ErrorKind::Unauthorized,
                format!("no key of {user_id} is made for you: {reason}"),
            ));
        }
        let exists = {
            let _authz = without_authz();
            entity_facade()?
                .find("moqui.security.UserAccount")?
                .eq("userId", Value::string(user_id))
                .count()?
                > 0
        };
        if !exists {
            return Err(Error::of_kind(
                crate::context::ErrorKind::NotFound,
                format!("there is no user account {user_id}"),
            ));
        }
        tracing::info!(
            target: "moqui.monitor.audit",
            maker = maker.as_str(),
            user = user_id,
            scope,
            device = device.as_str(),
            "a key made for another account"
        );
    }
    make_key(
        user_id,
        policy::login_key_device_expire_hours(),
        Some(device.as_str()),
        Some(scope),
        None,
    )
}

/// The scope of an MCP OAuth access token ([`make_mcp_key`]): the MCP server's login takes it, and every other refuses it,
/// as for any scoped key ([`check_login_key`]). Not one of [`KEY_SCOPES`]: such a key is made only by the MCP server's
/// token endpoint, for a user's consent, never by `create#UserScopedKey`.
pub const MCP_KEY_SCOPE: &str = "mcp";

/// The `description` of an MCP access token before the id of the grant it belongs to (`AgentMcpOAuthGrant`): every key
/// of a grant, the current one and those a refresh ended, names it, so signing any of them out revokes the grant.
pub const MCP_GRANT_MARK: &str = "mcp-grant:";

/// A new access token of `user_id` for the OAuth grant `grant_id` of the MCP server, a key that opens only the MCP
/// server ([`MCP_KEY_SCOPE`]), named `device` in the user's device list (where signing it out revokes its grant,
/// [`MCP_GRANT_MARK`]) and good for `minutes`. Made by the token endpoint for a grant the user consented to, with
/// nobody signed in; the key itself is returned once and stored hashed.
///
/// # Errors
///
/// Returns an error for no user or grant, minutes that are not positive, or when the row cannot be written.
pub fn make_mcp_key(user_id: &str, grant_id: &str, device: &str, minutes: i64) -> Result<String, Error> {
    if user_id.is_empty() || grant_id.is_empty() || minutes <= 0 {
        return Err(Error::of_kind(
            crate::context::ErrorKind::BadRequest,
            "an MCP access token needs a user and a lifetime",
        ));
    }
    let device: String = device.trim().chars().take(255).collect();
    let device = if device.is_empty() {
        "MCP client".to_string()
    } else {
        device
    };
    #[allow(clippy::cast_precision_loss)] // minutes of a token's life, far below 2^52
    let hours = minutes as f64 / 60.0;
    let description = format!("{MCP_GRANT_MARK}{grant_id}");
    make_key(
        user_id,
        hours,
        Some(device.as_str()),
        Some(MCP_KEY_SCOPE),
        Some(description.as_str()),
    )
}

/// End the logged-in user's login key `key` (as the client holds it), as a device signing out does. Answers whether
/// there was such a key of the user's.
///
/// # Errors
///
/// Returns an error when the key cannot be hashed or the row cannot be written.
pub fn revoke_login_key(key: &str) -> Result<bool, Error> {
    let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    if key.is_empty() {
        return Ok(false);
    }
    let hashed = password::hash_login_key(key)?;
    // a request a key made for one service signed in ends that key alone, never another its holder knows (SEC-RTE-85)
    if session::scoped_key().is_some_and(|own| own != hashed) {
        return Ok(false);
    }
    let _authz = without_authz();
    Ok(!end_device_key(&entity_facade()?, &user_id, &hashed)?.is_empty())
}

/// End the user's key `hashed` (its stored hash) with every other key of its device ([`device_key_chain`]), and what
/// each of them made for itself or sends; a key for one service made on the device ([`get_scoped_key`]) may be another
/// machine's and stays. The stored hashes of the device's keys, none when the user has no such key.
///
/// # Errors
///
/// Returns an error when the rows cannot be read or written.
pub(crate) fn end_device_key(facade: &EntityFacade, user_id: &str, hashed: &str) -> Result<Vec<String>, Error> {
    let tx = facade.transactions_for(USER_LOGIN_KEY)?;
    let keys = tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
        let now = now_millis();
        let mut keys = Vec::new();
        for mut row in device_key_chain(facade, user_id, hashed)? {
            if field_millis(&row, "thruDate").is_none_or(|thru| thru > now) {
                row.set("thruDate", stamp_value(now));
                row.update(facade)?;
            }
            keys.push(text_field(&row, "loginKey"));
        }
        Ok(keys)
    })?;
    for key in &keys {
        // the device gets no more pushes (plans/archive/Mobile-Desktop.md §5, native push), and the location shares it
        // sends stop (plans/archive/Location-Sharing.md §3.4)
        crate::service::web_push::forget_device_key(facade, key);
        facade.watches().clear_login_key(key);
        stop_key_location_shares(key, user_id);
        // the command key it made for a mesh radio ends (docs/interfaces/Chat-Mesh.md)
        crate::service::mesh_admin::forget_device_key(facade, key);
        // and its contacts sync's app password (plans/archive/Comms-Messaging2.md §4)
        revoke_key_app_passwords(facade, key);
    }
    Ok(keys)
}

/// How long a renewed device's old key still signs in, so a request already on its way with it is not refused.
const RENEW_GRACE_MILLIS: i64 = 10 * 60 * 1000;

/// The `description` of a device's key that a renewal replaced, before the new key's stored hash: such a key is not
/// listed as a device of its own (`get#UserDeviceKeys`; it is the same device, for the rest of its grace), and it ends
/// with the other keys of its device ([`end_device_key`]). A device's key is a device by its `deviceName`
/// whatever its description, so the mark changes nothing of how it signs in.
pub const RENEWED_MARK: &str = "renewed:";

/// The user's keys of the device whose key is `hashed` (a stored hash): that key, those it replaced and those that
/// replaced it, the oldest first, or none when the user has no such key. A renewal always replaces the newest key
/// in date ([`renew_device_key`]), so a device's keys are one line. The row of a key in date is locked for the caller's
/// transaction before its mark is read, oldest first as every caller does: a renewal under way is waited for and its new
/// key is in the line. One that ended is replaced by nothing more, and is left for the clean-up of [`make_key_signed_in`].
fn device_key_chain(facade: &EntityFacade, user_id: &str, hashed: &str) -> Result<Vec<EntityValue>, Error> {
    let of_user = || -> Result<_, Error> {
        Ok(facade
            .find(USER_LOGIN_KEY)?
            .eq("userId", Value::string(user_id))
            .use_cache(false))
    };
    let mut seen = std::collections::HashSet::from([hashed.to_string()]);
    let mut oldest = hashed.to_string();
    while let Some(replaced) = of_user()?
        .eq("description", Value::string(format!("{RENEWED_MARK}{oldest}")))
        .one()?
    {
        let key = text_field(&replaced, "loginKey");
        if !seen.insert(key.clone()) {
            break;
        }
        oldest = key;
    }
    let mut chain = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut next = Some(oldest);
    while let Some(key) = next.filter(|key| seen.insert(key.clone())) {
        let read = |lock: bool| -> Result<_, Error> {
            Ok(of_user()?
                .eq("loginKey", Value::string(&key))
                .for_no_key_update(lock)
                .one()?)
        };
        let Some(mut row) = read(false)? else { break };
        if field_millis(&row, "thruDate").is_none_or(|thru| thru > now_millis()) {
            let Some(held) = read(true)? else { break };
            row = held;
        }
        next = text_field(&row, "description")
            .strip_prefix(RENEWED_MARK)
            .map(str::to_string);
        chain.push(row);
    }
    Ok(chain)
}

/// A new key for the logged-in user's device whose key is `key` (as the client holds it), with the same `deviceName`
/// and a full `login-key/@device-expire-hours`; the old key ends a few minutes later (plans/archive/Mobile-Desktop.md §4,
/// "Remote applications and authentication"). The new key and its `thruDate` in milliseconds, or `None` when `key` is
/// not one of the user's unexpired device keys.
///
/// # Errors
///
/// Returns an error when the key cannot be hashed or a row cannot be read or written.
pub fn renew_device_key(key: &str) -> Result<Option<(String, i64)>, Error> {
    let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    if key.is_empty() {
        return Ok(None);
    }
    let hashed = password::hash_login_key(key)?;
    let _authz = without_authz();
    let facade = entity_facade()?;
    let tx = facade.transactions_for(USER_LOGIN_KEY)?;
    tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
        renew_locked(&facade, &user_id, &hashed).map_err(Into::into)
    })
    .map_err(Into::into)
}

/// [`renew_device_key`] of the user's key `hashed` (its stored hash), in the caller's transaction, which holds the
/// device's keys until the new one is in their line: a revoke at the same time ends the new key too, or comes first and
/// the key is not renewed. The new key is made in that transaction too, so the database sees who waits for whom, and a
/// rollback leaves no key. A client that did not get the answer renews again with the key it has: the key the first
/// answer gave, which nothing may hold, is then the one replaced, so the device goes on with one key. Where that newest
/// key ended by itself (a password change keeps the key of its own request alone), the newest in date is replaced.
fn renew_locked(facade: &EntityFacade, user_id: &str, hashed: &str) -> Result<Option<(String, i64)>, Error> {
    let mut chain = device_key_chain(facade, user_id, hashed)?;
    // the time once the rows are held: a key ended while they were waited for is ended
    let now = now_millis();
    let ended = |row: &EntityValue| key_end(row).is_some_and(|thru| thru <= now);
    let Some(old) = chain.iter().find(|row| text_field(row, "loginKey") == hashed) else {
        return Ok(None);
    };
    // A key made for one service alone (an MCP access token, a gateway key) is not a device's: it is renewed by its own
    // service, or not at all
    let device = text_field(old, "deviceName");
    if device.is_empty() || KeyScope::of(old) != KeyScope::Account || ended(old) {
        return Ok(None);
    }
    let hours = policy::login_key_device_expire_hours();
    // the device goes on from the sign-in that made its first key: a renewal is no sign-in
    let signed_in = key_signed_in(old);
    let since = Some(signed_in.unwrap_or(now));
    let (renewed, row) = new_login_key(user_id, hours, Some(device.as_str()), None, None, since, None)?;
    row.create(facade)?;
    let grace = now.saturating_add(RENEW_GRACE_MILLIS);
    let renewed_hash = text_field(&row, "loginKey");
    if let Some(last) = chain.iter_mut().rfind(|row| !ended(row)) {
        let thru = key_end(last).map_or(grace, |thru| thru.min(grace));
        last.set("thruDate", stamp_value(thru));
        // marked as replaced by the new key: the same device, not listed apart, and ended with it (RENEWED_MARK)
        last.set("description", Value::string(format!("{RENEWED_MARK}{renewed_hash}")));
        last.update(facade)?;
    }
    // the keys for one service made on it are its keys still
    let line = chain.iter().map(|row| Value::string(text_field(row, "loginKey")));
    move_made_keys(facade, user_id, line.collect(), &renewed_hash)?;
    clear_ended_keys(facade, user_id, now)?;
    // what the device registered by any of its keys goes on by the new one, in this transaction: another connection sees
    // it name the new key once that key is there. A move that fails fails the renewal, as a failed statement ends a
    // transaction on Postgres and a deadlock does on MySQL: the device keeps the key it has and renews again
    for row in &chain {
        let replaced = text_field(row, "loginKey");
        // its push registration (plans/archive/Mobile-Desktop.md §5, native push)
        crate::service::web_push::move_device_key(facade, &replaced, &renewed_hash)?;
        // the command key it made for a mesh radio, which ends with it
        crate::service::mesh_admin::move_device_key(facade, &replaced, &renewed_hash)?;
        // the location shares it sends (plans/archive/Location-Sharing.md §3.4: a share's device, LocationShare.userLoginKeyId)
        move_location_shares(facade, &replaced, &renewed_hash)?;
        // the app passwords made for it (the phone's contacts sync, plans/archive/Comms-Messaging2.md §4)
        move_key_app_passwords(facade, &replaced, &renewed_hash)?;
        // and the record of the offline maps it downloaded, which the account's Devices list shows by the device's key
        move_map_package_downloads(facade, &replaced, &renewed_hash)?;
    }
    #[allow(clippy::cast_possible_truncation)] // As make_login_key_for's expiry.
    let thru = now.saturating_add((hours * HOUR_MILLIS).round() as i64);
    let limit = signed_in.and_then(absolute_end);
    Ok(Some((renewed, limit.map_or(thru, |limit| limit.min(thru)))))
}

/// The active location shares sent from the device key `hashed` (its stored hash), revoked, stop
/// (`LocationServices.stop#DeviceShares`, plans/archive/Location-Sharing.md §3.4): none stays on with nothing sending it, also
/// when the device could not tell the server itself (a sign-out with no network, then its pending revoke). A failure
/// is logged: the share then ends at its end.
fn stop_key_location_shares(hashed: &str, owner_user_id: &str) {
    if hashed.is_empty() || owner_user_id.is_empty() {
        return;
    }
    let mut parameters = std::collections::BTreeMap::new();
    parameters.insert("userLoginKeyId".to_string(), Value::string(hashed));
    // the key's user as the revoke knows it: the key's row, which the revoke has just written, is never read there
    parameters.insert("ownerUserId".to_string(), Value::string(owner_user_id));
    // its own transaction (the service is force-new); the context's errors set aside around it, so one already there
    // does not keep it from running, and its own taken back out, so nothing of it reaches the revoke: a revoke rolled
    // back would leave a lost device's key signing in
    let mark = ExecutionContext::with_current(|ec| {
        ec.message().push_errors();
        ec.message().error_mark()
    });
    let called = crate::service::sync("org.moqui.maps.LocationServices.stop#DeviceShares", &parameters);
    let errors = mark
        .and_then(|mark| {
            ExecutionContext::with_current(|ec| {
                let taken = ec.message().take_errors_since(mark);
                ec.message().pop_errors();
                taken
            })
        })
        .unwrap_or_default();
    if let Err(err) = called {
        tracing::warn!(error = %err, "the location shares of a revoked device key were not stopped");
    }
    for error in errors {
        tracing::warn!(error = %error, "a location share of a revoked device key");
    }
}

/// The location shares sent from the device key `old_key` (`LocationShare.userLoginKeyId`, a stored hash) go with its
/// renewal `new_key`, so the device goes on sending them past the old key's end (plans/archive/Location-Sharing.md §3.4). In
/// the renewal's transaction ([`renew_locked`]).
fn move_location_shares(facade: &EntityFacade, old_key: &str, new_key: &str) -> Result<(), Error> {
    const SHARE: &str = "moqui.maps.LocationShare";
    if crate::entity::info::is_entity_defined(facade, SHARE) {
        facade
            .find(SHARE)?
            .eq("userLoginKeyId", Value::string(old_key))
            .update_all([
                ("userLoginKeyId".to_string(), Value::string(new_key)),
                ("renewedFromKeyId".to_string(), Value::string(old_key)),
            ])?;
    }
    Ok(())
}

/// The offline map packages the device key `old_key` downloaded (`MapPackageDownload.userLoginKey`, a stored hash) go
/// with its renewal `new_key`, so the account's Devices list (`get#DevicePackages`) goes on showing them on the device
/// (plans/archive/Maps-Offline.md §4). In the renewal's transaction ([`renew_locked`]).
fn move_map_package_downloads(facade: &EntityFacade, old_key: &str, new_key: &str) -> Result<(), Error> {
    const DOWNLOAD: &str = "moqui.maps.MapPackageDownload";
    if crate::entity::info::is_entity_defined(facade, DOWNLOAD) {
        facade
            .find(DOWNLOAD)?
            .eq("userLoginKey", Value::string(old_key))
            .update_all([("userLoginKey".to_string(), Value::string(new_key))])?;
    }
    Ok(())
}

/// A device key for the user `user_id`, made with no session of theirs: an installed app's SSO hand-back
/// (`service/sso_app.rs`), where the browser signed in and the app takes the code. The account must be able to log
/// in now (not disabled or terminated), and the sign-in is in its login history, as a session's login is; no session
/// is logged in or out, so the user's other sessions are left as they are.
///
/// # Errors
///
/// Returns [`INVALID_LOGIN`](Error) for an account that is not there or cannot log in, or an error when a write fails.
pub fn issue_device_key(user_id: &str, device: &str) -> Result<String, Error> {
    {
        let _authz = without_authz();
        let facade = entity_facade()?;
        let Some(account) = find_user_id(&facade, user_id)? else {
            return Err(Error::new(INVALID_LOGIN));
        };
        let gated = gate_account(&facade, &account, now_millis(), Credential::Sso);
        save_history(user_id, gated.is_ok());
        log_sign_in_result(
            &gated,
            Credential::Sso,
            "the provider's own",
            &text_field(&account, "username"),
            user_id,
        );
        gated?;
    }
    let device: String = device.trim().chars().take(255).collect();
    make_login_key_for(
        user_id,
        policy::login_key_device_expire_hours(),
        Some(device.as_str()).filter(|name| !name.is_empty()),
        // the browser's user signed in, or proved who they are, for this app a moment ago
        Some(now_millis()),
    )
}

fn make_login_key(hours: f64, device: Option<&str>) -> Result<String, Error> {
    let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Err(Error::of_kind(
            crate::context::ErrorKind::AuthenticationRequired,
            "No active user, cannot get login key",
        ));
    };
    make_login_key_for(&user_id, hours, device, session::signed_in_at())
}

/// `signed_in`: when the user signed in, in the session or by the key this one is made in or from.
fn make_login_key_for(
    user_id: &str,
    hours: f64,
    device: Option<&str>,
    signed_in: Option<i64>,
) -> Result<String, Error> {
    make_key_signed_in(
        user_id,
        hours,
        device,
        None,
        None,
        Some(signed_in.unwrap_or_else(now_millis)),
        None,
    )
}

/// When the sign-in an account's key stands for was, epoch millis (`signInDate`): of the session that made it, or of the
/// key it renews. None for a key made for one service alone, a credential of its own with its own end.
fn key_signed_in(row: &EntityValue) -> Option<i64> {
    (KeyScope::of(row) == KeyScope::Account)
        .then(|| field_millis(row, "signInDate").or_else(|| field_millis(row, "fromDate")))
        .flatten()
}

/// When a sign-in at `signed_in` ends by the absolute limit (`session-config` `absolute-hours`); none with no limit.
fn absolute_end(signed_in: i64) -> Option<i64> {
    let limit = ExecutionContext::with_current(|ec| session::absolute_millis(ec.factory())).flatten()?;
    Some(signed_in.saturating_add(limit))
}

/// When a login key ends: its `thruDate`, or before it at the absolute limit of the sign-in it stands for, as the
/// setting is now.
fn key_end(row: &EntityValue) -> Option<i64> {
    let thru = field_millis(row, "thruDate");
    let limit = key_signed_in(row).and_then(absolute_end);
    match (thru, limit) {
        (Some(thru), Some(limit)) => Some(thru.min(limit)),
        (thru, limit) => thru.or(limit),
    }
}

fn make_key(
    user_id: &str,
    hours: f64,
    device: Option<&str>,
    scope: Option<&str>,
    description: Option<&str>,
) -> Result<String, Error> {
    make_key_signed_in(user_id, hours, device, scope, description, None, None)
}

fn make_key_signed_in(
    user_id: &str,
    hours: f64,
    device: Option<&str>,
    scope: Option<&str>,
    description: Option<&str>,
    signed_in: Option<i64>,
    made_by: Option<&str>,
) -> Result<String, Error> {
    let (login_key, row) = new_login_key(user_id, hours, device, scope, description, signed_in, made_by)?;
    let _authz = without_authz();
    let facade = entity_facade()?;
    // Java creates the key with requireNewTransaction, so a caller's rollback does not lose it.
    let tx = facade.transactions_for(USER_LOGIN_KEY)?;
    tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
        row.create(&facade)
    })?;
    // not this one, which may be made ended already
    clear_ended_keys(&facade, user_id, field_millis(&row, "fromDate").unwrap_or_default())?;
    Ok(login_key)
}

/// A new login key of `user_id`: the key, which is returned once, and its row to create, which has its hash.
fn new_login_key(
    user_id: &str,
    hours: f64,
    device: Option<&str>,
    scope: Option<&str>,
    description: Option<&str>,
    signed_in: Option<i64>,
    made_by: Option<&str>,
) -> Result<(String, EntityValue), Error> {
    let login_key = super::factor::random_string(40)?;
    let hashed = password::hash_login_key(&login_key)?;
    let from = now_millis();
    #[allow(clippy::cast_possible_truncation)] // An expiry past i64 milliseconds is not a real key.
    let thru = from.saturating_add((hours * HOUR_MILLIS).round() as i64);
    // what lists the key, or takes its row for its end, sees the absolute limit too
    let thru = signed_in.and_then(absolute_end).map_or(thru, |limit| limit.min(thru));
    let _authz = without_authz();
    let facade = entity_facade()?;
    let mut row = facade.make_value(USER_LOGIN_KEY)?;
    row.set("loginKey", Value::string(hashed));
    row.set("userId", Value::string(user_id));
    row.set("fromDate", stamp_value(from));
    if let Some(at) = signed_in {
        row.set("signInDate", stamp_value(at));
    }
    row.set("thruDate", stamp_value(thru));
    if let Some(device) = device {
        row.set("deviceName", Value::string(device));
    }
    row.set("scope", Value::string(scope.unwrap_or(ACCOUNT_KEY_SCOPE)));
    if let Some(description) = description {
        row.set("description", Value::string(description));
    }
    if let Some(made_by) = made_by {
        row.set("madeByLoginKey", Value::string(made_by));
    }
    // A device's key made right after a strong sign-in of this session (a second factor, SSO) is a strong one: it
    // counts toward strong_recent_auth with a recent sign-in on the device. One made after a password alone is not,
    // until a strong re-authentication in a request it signs in (note_strong_auth_at).
    if device.is_some() && scope.is_none() {
        if let Some(at) = last_strong_auth_millis().filter(|at| (0..=STRONG_KEY_MILLIS).contains(&(from - at))) {
            row.set("strongAuthDate", stamp_value(at));
        }
    }
    Ok((login_key, row))
}

/// Delete the user's login keys that ended before `before`, as each new key is made. An MCP access token's stay a day,
/// each naming its grant, so a device list read before a refresh still revokes it (`moqui_llm::mcp::oauth` `clean`
/// removes them).
fn clear_ended_keys(facade: &EntityFacade, user_id: &str, before: i64) -> Result<(), Error> {
    let expired = facade
        .find(USER_LOGIN_KEY)?
        .eq("userId", Value::string(user_id))
        .condition(Condition::less("thruDate", stamp_value(before)))
        .condition(Condition::or(vec![
            Condition::is_null("scope"),
            Condition::not_equals("scope", Value::string(MCP_KEY_SCOPE)),
        ]))
        .order_by("fromDate", false)
        .list()?;
    for old in expired.iter() {
        let key = text_field(old, "loginKey");
        // one that a renewal replaced: the keys for one service made with it in its last minutes are its successor's, the
        // oldest first, so that they reach the newest key of the device
        if let Some(renewed) = text_field(old, "description").strip_prefix(RENEWED_MARK) {
            move_made_keys(facade, user_id, vec![Value::string(&key)], renewed)?;
        }
        facade
            .find(USER_LOGIN_KEY_USE)?
            .eq("loginKey", Value::string(&key))
            .delete_all()?;
        old.delete(facade)?;
    }
    Ok(())
}

/// The keys for one service made on a device by its keys `replaced` (stored hashes) are its key `renewed`'s
/// (`madeByLoginKey`).
fn move_made_keys(facade: &EntityFacade, user_id: &str, replaced: Vec<Value>, renewed: &str) -> Result<(), Error> {
    facade
        .find(USER_LOGIN_KEY)?
        .eq("userId", Value::string(user_id))
        .condition(Condition::is_in("madeByLoginKey", replaced))
        .update_all([("madeByLoginKey".to_string(), Value::string(renewed))])?;
    Ok(())
}

/// The scope of a presenter's one-time sign-in key (plans/archive/Assist-Presenter.md §2.3): every key login refuses it
/// ([`check_login_key`] takes a scoped key only where a login names its scope, and none does); only
/// [`sign_in_presenter_key`] takes it.
pub const PRESENTER_KEY_SCOPE: &str = "presenter";

/// How long a presenter's sign-in key may wait to be taken.
const PRESENTER_KEY_MILLIS: i64 = 60_000;

/// A one-time key that signs a browser of the server's in as `user_id` (a presenter profile's run-as or chat user, or
/// the user a page is pictured for, [`super::picture_mark`]), good for a minute: [`sign_in_presenter_key`] takes it once and marks the web session with `mark`
/// ([`super::session::set_presenter_mark`]). The key itself is returned once and stored hashed.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub fn make_presenter_key(user_id: &str, mark: &str) -> Result<String, Error> {
    let login_key = super::factor::random_string(40)?;
    let hashed = password::hash_login_key(&login_key)?;
    let from = now_millis();
    let _authz = without_authz();
    let facade = entity_facade()?;
    let mut row = facade.make_value(USER_LOGIN_KEY)?;
    row.set("loginKey", Value::string(hashed));
    row.set("userId", Value::string(user_id));
    row.set("fromDate", stamp_value(from));
    row.set("thruDate", stamp_value(from.saturating_add(PRESENTER_KEY_MILLIS)));
    row.set("scope", Value::string(PRESENTER_KEY_SCOPE));
    row.set("description", Value::string(mark));
    let tx = facade.transactions_for(USER_LOGIN_KEY)?;
    tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
        row.create(&facade)
    })?;
    Ok(login_key)
}

/// Take a presenter's sign-in key once and sign this request's web session in as its account, with the session
/// marked by the key's mark, which is returned. The row is deleted in a transaction of its own before the login: of
/// two requests with one key only the one whose delete removed the row signs in, and a key past its minute is refused.
///
/// # Errors
///
/// Returns [`INVALID_LOGIN`](Error) for a key that is unknown, taken, ended or of another scope, and the login's own
/// refusals (a disabled account).
pub fn sign_in_presenter_key(key: &str) -> Result<String, Error> {
    if key.is_empty() {
        return Err(refused_credential(Credential::Key, ""));
    }
    let hashed = password::hash_login_key(key)?;
    let _authz = without_authz();
    let facade = entity_facade()?;
    let Some(row) = facade
        .find(USER_LOGIN_KEY)?
        .eq("loginKey", Value::string(&hashed))
        .use_cache(false)
        .one()?
    else {
        return Err(refused_credential(Credential::Key, ""));
    };
    if text_field(&row, "scope") != PRESENTER_KEY_SCOPE
        || field_millis(&row, "thruDate").is_none_or(|thru| key_ended(thru, now_millis()))
    {
        return Err(refused_credential(Credential::Key, ""));
    }
    let user_id = text_field(&row, "userId");
    let mark = text_field(&row, "description");
    let tx = facade.transactions_for(USER_LOGIN_KEY)?;
    let taken = tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
        facade.delete_value_counted(&row)
    })?;
    if taken != 1 || mark.is_empty() {
        return Err(refused_credential(Credential::Key, ""));
    }
    let Some(account) = find_user_id(&facade, &user_id)? else {
        return Err(refused_credential(Credential::Key, ""));
    };
    // the server signs itself in here, so the history says what for
    let made_for = if session::is_picture(&mark) {
        "LmfScreenshot"
    } else {
        "LmfPresenter"
    };
    let username = text_field(&account, "username");
    let (known, result) = internal_login(&username, false, false, Address::Required, Credential::Key);
    if let Some(user_id) = known {
        let attempt = Attempt {
            successful: result.is_ok(),
            made_for: Some(made_for),
            ..Attempt::default()
        };
        save_attempt(&user_id, &attempt);
    }
    log_sign_in_result(&result, Credential::Key, "none", &username, &user_id);
    result?;
    session::set_presenter_mark(&mark);
    Ok(mark)
}

/// Header login. Uses `api_key` when it is present, otherwise `login_key`, and returns whether either was there.
///
/// Does not read a query string. A key is the request's authority even when the session is already signed in, so it
/// is checked every time, and a key for a user other than the session's is refused. `scope` is the one service the
/// request is for, when it is one a key may be made for alone (the git REST: [`ACCESS_TOKEN_SCOPE`]): a key of that scope
/// is taken there, and a scoped key anywhere else is refused.
///
/// # Errors
///
/// Returns the login error when the chosen key is rejected.
pub fn apply_header_keys(api_key: Option<&str>, login_key: Option<&str>, scope: Option<&str>) -> Result<bool, Error> {
    apply_header_keys_scoped(api_key, login_key, scope.as_slice())
}

/// [`apply_header_keys`] for a request whose path takes the keys of each of `scopes` ([`request_key_scopes`]).
///
/// # Errors
///
/// Returns the login error when the chosen key is rejected.
pub fn apply_header_keys_scoped(
    api_key: Option<&str>,
    login_key: Option<&str>,
    scopes: &[&str],
) -> Result<bool, Error> {
    let Some(key) = present_key(api_key).or_else(|| present_key(login_key)) else {
        return Ok(false);
    };
    let signed_in = session::current_user_id()?.filter(|id| !id.is_empty());
    check_login_key(key, signed_in.as_deref(), scopes)?;
    Ok(true)
}

/// The scopes of a request path ([`apply_header_keys_scoped`]), by the screen path the request reaches (`..` and empty
/// names resolved): for the REST (`/rest/s1/...`), the `key-scope` its resource declares, or the nearest resource above
/// it (`service::rest_key_scopes`); none for any other path. The framework's REST declares [`ACCESS_TOKEN_SCOPE`] on
/// its `git` resource and the read resources of its `hosting` (`offer`, `repository`, `mergeRequests`, `agreement`),
/// and every scope on `hosting/keyRevoke`, where such a key ends only itself ([`revoke_login_key`]); so a token for git
/// alone makes no key for another service (`hosting/gatewayKey`) and ends no other key (SEC-RTE-85). An application
/// declares its own (Mantle's `my/tasks` and a repository's issues take `tasks`).
pub fn request_key_scopes(path: &str) -> std::sync::Arc<[String]> {
    let names = crate::screen::screen_path_names(path);
    match names.split_first_chunk::<2>() {
        Some(([rest, s1], below)) if rest == "rest" && s1 == "s1" => crate::service::rest_key_scopes(below),
        _ => std::sync::Arc::from(Vec::new()),
    }
}

/// Whether this request signed in by a key made for one service alone that is not `key`: such a key ends only itself
/// ([`revoke_login_key`]).
///
/// # Errors
///
/// Returns an error when the key cannot be hashed.
pub fn scoped_login_is_not(key: &str) -> Result<bool, Error> {
    let Some(own) = session::scoped_key() else {
        return Ok(false);
    };
    Ok(own != password::hash_login_key(key)?)
}

fn present_key(value: Option<&str>) -> Option<&str> {
    value.filter(|text| !text.is_empty())
}

/// Mark the session anonymous when nobody is logged in. Returns true when it did, so the caller
/// can undo it with [`logout_anonymous_only`]. This does not use the `_NA_` account.
///
/// # Errors
///
/// Returns an error only if the session cannot be read.
pub fn login_anonymous() -> Result<bool, Error> {
    if session::current_username()?.is_some() || session::is_anonymous()? {
        return Ok(false);
    }
    session::set_anonymous(true);
    Ok(true)
}

/// Undo [`login_anonymous`] without touching a real login.
pub fn logout_anonymous_only() {
    if session::current_username().ok().flatten().is_none() {
        session::set_anonymous(false);
    }
}

/// End this context's login only (`ec.user.logoutLocal()`), as Java's `logoutLocal`: the end of a job's borrowed
/// sign-in (an internal login as a user to do work as them). Nothing is written to the account, so its `hasLoggedOut`
/// stays as it is and the person's own sessions go on; the user and anonymous flag are cleared here.
///
/// # Errors
///
/// Returns an error when the bound session cannot be flushed. The login is cleared either way.
pub fn logout_local() -> Result<(), Error> {
    for name in SIGN_IN_STAMPS {
        session::set_session_attribute(name, None);
    }
    session::clear_login();
    forget_shell_providers();
    session::flush_after_logout()
}

/// Clear the in-memory user and anonymous flag. Sets `hasLoggedOut` on the account. A bound web session is ended with
/// its attributes and replaced by a new empty one ([`session::renew_after_logout`]).
///
/// Guarantee mode flushes the bound session after the user is cleared.
///
/// # Errors
///
/// Returns an error when the account row cannot be updated. The session is cleared either way.
pub fn logout() -> Result<(), Error> {
    // a request that may only read ends no session: the session would go although the account could not be written
    if crate::web::current_request().is_some() && crate::entity::fence::active() {
        return Err(Error::new(format!(
            "{} a sign-out is not allowed here",
            crate::entity::fence::FENCE_ERROR
        )));
    }
    // As Java's `logoutLocal`, a web logout runs the webapp's before-logout actions while the user is still there.
    if crate::web::current_request().is_some() {
        if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
            factory
                .webapp_scripts()
                .run_actions_logged("before-logout", &Default::default());
        }
    }
    let _authz = without_authz();
    let update = if let Some(user_id) = session::current_user_id()? {
        match entity_facade() {
            Ok(facade) => {
                // The browser this visit subscribed gets no more pushes for this user.
                if let Some(visit) = session::session_key() {
                    crate::service::web_push::forget_visit(&facade, &user_id, &visit);
                }
                mark_logged_out(&facade, &user_id)
            }
            Err(_) => Ok(()),
        }
    } else {
        Ok(())
    };
    for name in SIGN_IN_STAMPS {
        session::set_session_attribute(name, None);
    }
    session::clear_login();
    forget_shell_providers();
    // the bound web session ends with its attributes, and a new empty one goes on (SEC-WEB-06)
    let renewed = session::renew_after_logout();
    update.and(renewed).and(session::flush_after_logout())
}

/// The session attribute of the session's last sign-in that proved who its user is: `<millis> <userId>`. A password
/// login (the form, an SSH or terminal password, Basic credentials), the code that finishes a second factor, an SSO
/// login and a re-authentication ([`super::reauthenticate`]) set it. A login key, an API key, an app password and an
/// internal login (jobs, `internalLoginUser`) do not: they are not a person signing in. A re-authentication in a
/// request a device's key signed in is kept on the key too, which its next requests take ([`restore_key_stamps`]).
pub const LAST_AUTH: &str = "moquiLastAuth";
/// The session attribute of the session's last strong sign-in, `<millis> <userId>`: a password and a second factor (the
/// code that finishes the sign-in, or a re-authentication with both), or an SSO login. A password alone, a login key,
/// an API key, an app password and an internal login are not; a paired device's key is, by its kind
/// ([`strong_recent_auth`]). Fetching a wrapped personal vault key needs one (plans/archive/Vault-Instances.md §9, Nov 19).
pub(crate) const LAST_STRONG_AUTH: &str = "moquiLastStrongAuth";
/// The password a re-authentication checked while it waits for the code: `<millis> <userId>`.
pub(crate) const REAUTH_PASSWORD: &str = "moquiReauthPassword";
/// How long a re-authentication's checked password waits for its code.
const REAUTH_PASSWORD_MILLIS: i64 = 5 * 60 * 1000;
/// How long after a strong sign-in a device's key made in the same session is a strong one.
const STRONG_KEY_MILLIS: i64 = 10 * 60 * 1000;
/// The session attribute of a tool that asks for the recent sign-in when it is opened and not at each run
/// (`service::OpenedTool`): when the session's user last used it since, `<millis> <userId>`. It goes where [`LAST_AUTH`]
/// goes: with a logout and with another user's login. The SQL Runner's is kept on a device's key too ([`note_on_device_key`]).
pub(crate) const OPENED_SQL: &str = "moquiOpenedSqlRunner";
/// As [`OPENED_SQL`], of the command line.
pub(crate) const OPENED_SHELL: &str = "moquiOpenedShell";
/// The stamps a logout drops, and a login those of another user.
pub(super) const SIGN_IN_STAMPS: [&str; 5] = [LAST_AUTH, LAST_STRONG_AUTH, REAUTH_PASSWORD, OPENED_SQL, OPENED_SHELL];
/// How long an opened tool stays open with no use: a web session's own idle time (`session-config` `timeout`) by default.
const OPENED_MILLIS: i64 = 60 * 60 * 1000;
/// A use of an opened tool is noted at most this often.
const OPENED_NOTE_MILLIS: i64 = 60 * 1000;

/// Whether the session's user opened the tool of `stamp` ([`OPENED_SQL`], [`OPENED_SHELL`]) and used it in the last hour;
/// this is a use of it.
pub(crate) fn tool_opened(stamp: &str) -> bool {
    let Some(age) = stamp_of(stamp).map(|at| now_millis() - at) else {
        return false;
    };
    if !(0..=OPENED_MILLIS).contains(&age) {
        return false;
    }
    if age > OPENED_NOTE_MILLIS {
        note_tool_opened(stamp);
    }
    true
}

/// The session's user opened the tool of `stamp`, or used it, now. The caller asked for the recent sign-in.
pub(crate) fn note_tool_opened(stamp: &str) {
    let Some(user_id) = session::current_user_id().ok().flatten().filter(|id| !id.is_empty()) else {
        return;
    };
    let at = now_millis();
    session::set_session_attribute(stamp, Some(&format!("{at} {user_id}")));
    if stamp == OPENED_SQL {
        note_on_device_key(&[("sqlRunnerDate", stamp_value(at))]);
    }
}

/// The session's user signed in (or confirmed who they are) now.
pub(crate) fn note_recent_auth(user_id: &str) {
    note_recent_auth_at(user_id, now_millis());
}

/// The session's user signed in at `at` (epoch millis; an identity provider's `auth_time`), never later than now.
pub(crate) fn note_recent_auth_at(user_id: &str, at: i64) {
    if user_id.is_empty() {
        return;
    }
    let at = at.min(now_millis());
    // a later sign-in of this user already noted stays (an SSO login answered from an older provider session after a
    // password login)
    let noted = session::session_attribute(LAST_AUTH).and_then(|text| {
        text.split_once(' ')
            .map(|(millis, owner)| (millis.parse::<i64>().ok(), owner == user_id))
    });
    if let Some((Some(noted), true)) = noted {
        if noted > at {
            session::set_session_attribute(REAUTH_PASSWORD, None);
            return;
        }
    }
    session::set_session_attribute(LAST_AUTH, Some(&format!("{at} {user_id}")));
    session::set_session_attribute(REAUTH_PASSWORD, None);
    note_on_device_key(&[("lastAuthDate", stamp_value(at)), ("reauthPasswordDate", Value::Null)]);
}

/// The session's user signed in strongly now ([`LAST_STRONG_AUTH`]).
pub(crate) fn note_strong_auth(user_id: &str) {
    note_strong_auth_at(user_id, now_millis());
}

/// The session's user signed in strongly at `at` (epoch millis), never later than now; a later stamp of this user
/// stays.
fn note_strong_auth_at(user_id: &str, at: i64) {
    if user_id.is_empty() {
        return;
    }
    let at = at.min(now_millis());
    let noted = session::session_attribute(LAST_STRONG_AUTH).and_then(|text| {
        text.split_once(' ')
            .map(|(millis, owner)| (millis.parse::<i64>().ok(), owner == user_id))
    });
    if let Some((Some(noted), true)) = noted {
        if noted > at {
            return;
        }
    }
    session::set_session_attribute(LAST_STRONG_AUTH, Some(&format!("{at} {user_id}")));
    // a strong re-authentication in a request a device's key signed in makes that key a strong one (a password-only
    // re-authentication refreshes its recency, never its strength)
    note_on_device_key(&[("strongAuthDate", stamp_value(at))]);
}

/// A login of `user_id` drops the sign-in stamps of another user, so an account switch in one session (a key, an
/// internal login, "login as") never finds an earlier user's sign-in when that user comes back without signing in.
fn drop_stamps_of_others(user_id: &str) {
    for name in SIGN_IN_STAMPS {
        let owner =
            session::session_attribute(name).and_then(|text| text.split_once(' ').map(|(_, owner)| owner.to_string()));
        if owner.is_some_and(|owner| owner != user_id) {
            session::set_session_attribute(name, None);
        }
    }
}

/// The time in the stamp attribute `name` when it is the current user's.
fn stamp_of(name: &str) -> Option<i64> {
    // noted after this request began, by whoever had the session's new id then
    if session::began_before() {
        return None;
    }
    let user_id = session::current_user_id().ok().flatten().filter(|id| !id.is_empty())?;
    let text = session::session_attribute(name)?;
    let (millis, owner) = text.split_once(' ')?;
    (owner == user_id).then(|| millis.parse::<i64>().ok()).flatten()
}

/// When the session's user last signed in in a way that proves who they are ([`LAST_AUTH`]), in epoch millis; none
/// with nobody signed in, or when this session's user came only by a key, an app password or an internal login.
pub fn last_auth_millis() -> Option<i64> {
    stamp_of(LAST_AUTH)
}

/// Whether the session's user signed in (or confirmed who they are) in the last `max_age_millis`.
pub fn recent_auth(max_age_millis: i64) -> bool {
    last_auth_millis().is_some_and(|at| {
        let age = now_millis() - at;
        (0..=max_age_millis).contains(&age)
    })
}

/// When the session's user last signed in strongly ([`LAST_STRONG_AUTH`]), in epoch millis.
pub fn last_strong_auth_millis() -> Option<i64> {
    stamp_of(LAST_STRONG_AUTH)
}

/// Whether the session's user signed in strongly in the last `max_age_millis`: a password and a second factor, or an
/// SSO login ([`LAST_STRONG_AUTH`]); or this request came by a paired device's key (the desktop and mobile apps) that
/// a strong sign-in made or strongly re-authenticated (`strongAuthDate` on the key), a factor the device holds, with a
/// recent sign-in on that device ([`recent_auth`], kept on the key). Never an app password, an API or session login
/// key, a scoped key, a device's key made after a password alone, or a password alone. The vault services ask it
/// before they send a wrapped personal key (plans/archive/Vault-Instances.md §3.5, §9).
pub fn strong_recent_auth(max_age_millis: i64) -> bool {
    let recent = |at: i64| (0..=max_age_millis).contains(&(now_millis() - at));
    if last_strong_auth_millis().is_some_and(recent) {
        return true;
    }
    session::login_key_kind() == Some(LoginKeyKind::Device)
        && last_auth_millis().is_some_and(recent)
        && device_key_strong()
}

/// Whether this request's device key carries a strong sign-in (`strongAuthDate`).
fn device_key_strong() -> bool {
    let Some(hashed) = session::device_key() else {
        return false;
    };
    let _authz = without_authz();
    let row = entity_facade().and_then(|facade| {
        Ok(facade
            .find(USER_LOGIN_KEY)?
            .eq("loginKey", Value::string(&hashed))
            .one()?)
    });
    match row {
        Ok(row) => row.is_some_and(|row| field_millis(&row, "strongAuthDate").is_some()),
        Err(err) => {
            tracing::warn!("A device key's strength could not be read: {err}");
            false
        }
    }
}

/// The signed-in user's id, or the error that nobody is.
pub(super) fn current_user() -> Result<String, Error> {
    session::current_user_id()?
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Error::new("Sign in first"))
}

/// Whether a re-authentication checked `user_id`'s password in this session in the last five minutes.
pub(super) fn reauth_password_checked(user_id: &str) -> bool {
    session::current_user_id().ok().flatten().as_deref() == Some(user_id)
        && stamp_of(REAUTH_PASSWORD).is_some_and(|at| (0..=REAUTH_PASSWORD_MILLIS).contains(&(now_millis() - at)))
}

/// The password check of a re-authentication of the signed-in `user_id`: the account's gate and its password, a wrong one
/// counted as a failed login, as at the login form; the user, the session and its id do not change. A right one is
/// remembered for the code ([`reauth_password_checked`]).
pub(super) fn check_reauth_password(user_id: &str, password: &str) -> Result<(), Error> {
    let checked = noting_invalid(reauth_password(user_id, password));
    log_sign_in_result(&checked, Credential::Password, "none", "", user_id);
    checked
}

fn reauth_password(user_id: &str, password: &str) -> Result<(), Error> {
    if password.is_empty() {
        return Err(Error::new(INVALID_LOGIN));
    }
    let _authz = without_authz();
    let facade = entity_facade()?;
    let now = now_millis();
    let (account, _checking) = loop {
        let Some(account) = find_user_id(&facade, user_id)? else {
            password::burn_verify(password);
            return Err(Error::new(INVALID_LOGIN));
        };
        if let Err(err) = gate_account(&facade, &account, now, Credential::Password) {
            password::burn_verify(password);
            return Err(err);
        }
        if text_field(&account, "currentPassword").is_empty() {
            return Err(Error::new(
                "This account signs in through its identity provider: sign in with it again",
            ));
        }
        let left = policy::max_failures() + 1 - field_i64(&account, "successiveFailedLogins").unwrap_or(0);
        if let Some(checking) = LoginCheck::enter(user_id, left) {
            break (account, checking);
        }
        LoginCheck::wait(user_id);
    };
    burn_rest(&account, password);
    if !password_ok(&account, password)? {
        increment_failed(&facade, user_id)?;
        return Err(Error::new(INVALID_LOGIN));
    }
    if needs_reset(&account) {
        update_user(
            &facade,
            user_id,
            &[
                ("successiveFailedLogins", Value::I64(0)),
                ("disabled", Value::string("N")),
                ("disabledDateTime", Value::Null),
            ],
        )?;
    }
    session::set_session_attribute(REAUTH_PASSWORD, Some(&format!("{now} {user_id}")));
    note_on_device_key(&[("reauthPasswordDate", stamp_value(now))]);
    Ok(())
}

/// A login or logout changes what the session's user may open: the shell providers kept for it go.
fn forget_shell_providers() {
    let visit = session::session_key();
    ExecutionContext::with_current(|ec| crate::screen::shell::forget_shell_providers(ec.factory(), visit.as_deref()));
}

/// Replace the password with argon2 and push the old hash into `UserPasswordHistory`.
///
/// The history rows and the new password are one transaction, so a failure part way leaves both
/// as they were.
///
/// # Errors
///
/// Returns an error when the policy rejects the password, it was used recently, or a write fails.
pub fn change_password(user_id: &str, new_password: &str) -> Result<(), Error> {
    password_acceptable(new_password)?;
    let _authz = without_authz();
    let facade = entity_facade()?;
    let account = find_user_id(&facade, user_id)?
        .ok_or_else(|| Error::new(format!("Cannot update password, account not found with ID {user_id}")))?;
    if password_ok(&account, new_password)? {
        return Err(Error::new("New password is same as current password"));
    }
    if let Some(refused) = super::screen::password_refused(new_password, user_id)? {
        return Err(Error::new(refused));
    }
    reject_history(&facade, &account, user_id, new_password)?;
    let hashed = hash_password(new_password)?;
    let tx = facade.transactions_for(USER_ACCOUNT)?;
    tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
        // Make room before inserting. The newest password must survive even if two changes share
        // a timestamp and the new id sorts before the previous one.
        let limit = usize::try_from(policy::history_limit().max(0)).unwrap_or(0);
        trim_history(&facade, user_id, limit.saturating_sub(1))?;
        if limit > 0 {
            remember_history(&facade, &account, user_id)?;
        }
        Ok(update_password_fields(&facade, &account, &hashed)?)
    })?;
    Ok(())
}

/// The new password's fields. A password change ends a tarpit lock (`disabled` with a `disabledDateTime`), as Java's
/// does; an account disabled for good stays disabled (SEC-ADM-01), and only `enable#UserAccount` opens it.
fn update_password_fields(facade: &EntityFacade, account: &EntityValue, hashed: &str) -> Result<(), Error> {
    let mut fields = vec![
        ("currentPassword", Value::string(hashed)),
        ("passwordHashType", Value::string("argon2")),
        ("passwordSalt", Value::string("")),
        ("passwordBase64", Value::string("N")),
        ("passwordSetDate", now_value()),
        ("requirePasswordChange", Value::string("N")),
        ("resetPassword", Value::Null),
        ("resetPasswordSetDate", Value::Null),
    ];
    if !disabled_for_good(account) {
        fields.push(("disabled", Value::string("N")));
    }
    let user_id = text_field(account, "userId");
    facade
        .find(RESET_PASSWORD)?
        .eq("userId", Value::string(&user_id))
        .delete_all()?;
    update_user(facade, &user_id, &fields)
}

pub(crate) fn entity_facade() -> Result<EntityFacade, Error> {
    match ExecutionContext::with_current(|ctx| ctx.factory().entity()) {
        None => Err(Error::new("no execution context")),
        Some(None) => Err(Error::new("no entity facade")),
        Some(Some(facade)) => Ok(facade),
    }
}

/// The time now as a `Timestamp` value, for a date-time field.
pub fn now_value() -> Value {
    stamp_value(now_millis())
}

/// A `Timestamp` value of epoch `millis`.
pub fn stamp_value(millis: i64) -> Value {
    basic_convert(&Value::I64(millis), "Timestamp").value
}

/// Java's `ec.user.nowTimestamp`: the entered context's effective time, or the clock.
pub fn now_effective_value() -> Value {
    stamp_value(now_effective_millis())
}

/// [`now_effective_value`] as epoch millis.
pub fn now_effective_millis() -> i64 {
    ExecutionContext::with_current(ExecutionContext::effective_time)
        .flatten()
        .unwrap_or_else(moqui_entity::hooks::now_given)
}

/// Whether a login key whose `thruDate` is `thru` has ended at `now` (both milliseconds): in date while its thruDate is
/// after now, as every effective-dated row. A key ended now is ended: `revoke#UserHeldKey` sets its thruDate to now, and
/// a login in the same millisecond took the revoked key.
pub(crate) fn key_ended(thru: i64, now: i64) -> bool {
    thru <= now
}

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

/// The sign-in core's one check ([`signin_core::admit`]) with the count: the account may sign in now with `credential`.
/// A refused guess (a password, a code) on an account in a lock window or disabled for good counts as a failed login (the
/// lock window does not restart, [`write_failed_increment`]; a disable for good never becomes a timed lock). A key, an
/// app password, an SSH key, an identity provider, a job's login and an open session's check are not stopped by a lock
/// window and count nothing (Sealed-Secrets §3.6; SEC-WEB-03, SEC-COM-12).
fn gate_account(facade: &EntityFacade, account: &EntityValue, now: i64, credential: Credential) -> Result<(), Error> {
    if credential.guessable() {
        not_in_sim(facade, &text_field(account, "userId"))?;
    }
    match signin_core::admit(account, credential, now, policy::disable_minutes()) {
        Ok(()) => Ok(()),
        Err(refused) => {
            let user_id = text_field(account, "userId");
            if credential.guessable()
                && matches!(
                    refused,
                    signin_core::Refused::Locked | signin_core::Refused::DisabledForGood
                )
                && !user_id.is_empty()
            {
                increment_failed(facade, &user_id)?;
            }
            Err(Error::new(INVALID_LOGIN))
        }
    }
}

/// A password that must change fails the login and remembers the user, so the change-password
/// form can name them, as Java's `internalLoginToken` does.
fn post_password(account: &EntityValue, now: i64, credential: Credential) -> Result<(), Error> {
    let waits_for_change = |flag: &str| {
        let proof = match credential {
            Credential::Password | Credential::FactorFinish => Proof::Password,
            _ => Proof::Credential,
        };
        pre_authc::note(account, proof)?;
        session::set_session_attribute(flag, Some("true"));
        Ok::<(), Error>(())
    };
    if text_field(account, "requirePasswordChange") == "Y" {
        waits_for_change(PASSWORD_CHANGE_REQUIRED)?;
        return Err(Error::new(
            "Authenticate failed because the account requires a password change",
        ));
    }
    if password_expired(account, now) {
        waits_for_change(EXPIRED_CREDENTIALS)?;
        return Err(Error::new("Authenticate failed because the password must be changed"));
    }
    Ok(())
}

/// How long a hash made again waits for the account's row at most: the sign-in goes on without it.
const REHASH_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Once the password has been checked against it, a legacy stored hash becomes argon2, and an argon2 one under the
/// conf's cost one at it. One that is not written is logged and tried at the next sign-in.
fn rehash(facade: &EntityFacade, account: &EntityValue, plain: &str) {
    if !stale_hash(account) {
        return;
    }
    let checked = text_field(account, "currentPassword");
    let user_id = text_field(account, "userId");
    if let Err(err) = hash_password(plain).and_then(|hashed| store_rehash(facade, &user_id, &checked, &hashed)) {
        tracing::warn!("The password of {user_id} was not hashed again at the conf's cost: {err}");
    }
}

/// Store `hashed` for the password of `user_id` while its stored hash is still `checked`, so a password set meanwhile
/// stays. One conditional update in a transaction of its own, committed at once, so the caller's transaction holds no
/// lock of the account's row, which a failed login counted beside it waits for ([`increment_failed`]).
fn store_rehash(facade: &EntityFacade, user_id: &str, checked: &str, hashed: &str) -> Result<(), Error> {
    let fields = [
        ("currentPassword", Value::string(hashed)),
        ("passwordHashType", Value::string("argon2")),
        ("passwordSalt", Value::string("")),
        ("passwordBase64", Value::string("N")),
    ];
    let same = Condition::and(vec![
        Condition::equals("userId", Value::string(user_id)),
        Condition::equals("currentPassword", Value::string(checked)),
    ]);
    let tx = facade.transactions_for(USER_ACCOUNT)?;
    tx.run(
        crate::transaction::TransactionAttribute::ForceNew,
        Some(REHASH_WAIT),
        || {
            let stored = update_where(facade, USER_ACCOUNT, &fields, &same, Commit::Caller)? > 0;
            // an update in a sim has told the caches itself
            if stored && !facade.sim_active() {
                let key = BTreeMap::from([("userId".into(), Value::string(user_id))]);
                crate::entity::cache::on_write(facade, USER_ACCOUNT, "update", &key)?;
            }
            Ok(())
        },
    )?;
    // what the caller's frame read of the account has the hash before
    crate::entity::cache::forget_frame_reads(facade, USER_ACCOUNT);
    Ok(())
}

/// The login of `account`. `person`: a person signs in interactively (a password, the code of a second factor, an SSH
/// key at a terminal, an identity provider), which clears the account's `hasLoggedOut`; a login key, an app password
/// (SEC-WEB-06) and a job's or a worker's internal login leave the flag as it is, so they do not bring back the
/// sessions a sign-out ended.
fn finish_login(
    facade: &EntityFacade,
    account: &EntityValue,
    person: bool,
    address: Address,
    credential: Credential,
) -> Result<(), Error> {
    let user_id = text_field(account, "userId");
    let username = text_field(account, "username");
    if user_id.is_empty() || username.is_empty() {
        return Err(Error::new(INVALID_LOGIN));
    }
    // a shared device's request never becomes a signed-in session, as anyone (user/device.rs)
    if session::device_scope().is_some() {
        return Err(Error::new("A shared device does not sign in"));
    }
    // After the second-factor check, as Java `loginPostPassword`: a code login reaches here through
    // `internal_login_user`, which checks the address too.
    check_ip_allowed(account, &client_ip(), address)?;
    let mut fields = Vec::new();
    let logged_out = text_field(account, "hasLoggedOut") == "Y";
    // only a sign-in that proved the password ends a lock window and the count; a key or an app password that works
    // during one leaves it (Sealed-Secrets §3.6)
    if credential.clears_lock() && failed_or_disabled(account) {
        fields.push(("successiveFailedLogins", Value::I64(0)));
        fields.push(("disabled", Value::string("N")));
        fields.push(("disabledDateTime", Value::Null));
    }
    if person && logged_out {
        fields.push(("hasLoggedOut", Value::string("N")));
    }
    // The account's update and the visit's link to it in one transaction-cache frame (plans/archive/TX-Cache.md F3).
    session::in_cache_frame(facade, USER_ACCOUNT, || {
        if !fields.is_empty() {
            update_user(facade, &user_id, &fields)?;
        }
        drop_stamps_of_others(&user_id);
        // a credential of its own signs its user in whole, whoever this context worked for before; an internal login has
        // none, and a narrowed user stays as narrow as they were here
        if credential != Credential::Internal {
            session::forget_narrowed_callers();
        }
        let before = session::current_user_id().ok().flatten().filter(|id| !id.is_empty());
        session::set_user(&user_id, &username);
        // since when the session is signed in, for the absolute limit: Login as goes on from its user's own sign-in
        session::note_signed_in(
            before.as_deref() == Some(user_id.as_str()),
            before.is_some() && credential == Credential::Internal,
        );
        session::note_signed_in_by(before.as_deref(), &user_id, credential == Credential::Internal);
        // a sign-in that proved the password holds the user's full authority again: the floor a narrow credential's
        // earlier sign-in on this context set goes (Sealed-Secrets §3.6)
        if credential.clears_lock() {
            super::withhold::drop_credential_floor();
        }
        forget_shell_providers();
        let locale = nonempty(text_field(account, "locale"));
        let zone = nonempty(text_field(account, "timeZone"));
        session::set_locale(locale.as_deref());
        session::set_time_zone(zone.as_deref());
        // a scoped key's request holds no Visit of the session's for its user
        if session::identity_held() {
            return Ok(());
        }
        link_visit(facade, &user_id)
    })?;
    if let Err(err) = look_up_visit_address(facade) {
        tracing::warn!(%user_id, "where the address of a sign-in is was not asked: {err}");
    }
    // As Java's `UserFacadeImpl`, a web login runs the webapp's after-login actions.
    if crate::web::current_request().is_some() {
        if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
            factory
                .webapp_scripts()
                .run_actions_logged("after-login", &Default::default());
        }
    }
    Ok(())
}

thread_local! {
    /// The address of a login outside an HTTP request (SSH, the terminal client's dialog): [`with_client_ip`].
    static LOGIN_CLIENT_IP: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// Whether that address is one an edge node named ([`with_edge_client_ip`]).
    static LOGIN_VIA_EDGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `work` with `client_ip` as the address a login in it checks `ipAllowed` against, for a login with no HTTP
/// request (an SSH password, the terminal client's login dialog). A request's own address comes first.
pub fn with_client_ip<T>(client_ip: &str, work: impl FnOnce() -> T) -> T {
    with_client(client_ip, false, work)
}

/// [`with_client_ip`] for a client whose connection came through an edge node, which named the address: never this
/// machine ([`super::initial_admin_local`]).
pub fn with_edge_client_ip<T>(client_ip: &str, work: impl FnOnce() -> T) -> T {
    with_client(client_ip, true, work)
}

fn with_client<T>(client_ip: &str, via_edge: bool, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<String>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            LOGIN_CLIENT_IP.with(|slot| *slot.borrow_mut() = before);
            LOGIN_VIA_EDGE.with(|slot| slot.set(self.1));
        }
    }
    let _restore = Restore(
        LOGIN_CLIENT_IP.with(|slot| slot.replace(Some(client_ip.to_string()))),
        LOGIN_VIA_EDGE.with(|slot| slot.replace(via_edge)),
    );
    work()
}

/// Whether the work's client came through an edge node, with no request ([`with_edge_client_ip`]).
pub(super) fn client_via_edge() -> bool {
    LOGIN_VIA_EDGE.with(std::cell::Cell::get)
}

/// The request's address, else the one [`with_client_ip`] gave, else empty.
pub(crate) fn client_ip() -> String {
    let web = crate::web::current_client_ip();
    if !web.is_empty() {
        return web;
    }
    LOGIN_CLIENT_IP.with(|slot| slot.borrow().clone()).unwrap_or_default()
}

/// Whether a login must give the client's address for `ipAllowed` ([`check_ip_allowed`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Address {
    /// A credential's sign-in (a password, a key, an app password, an SSH key, an identity provider): with no address
    /// an identity held to `ipAllowed` is refused, so a path that binds none fails closed (Sealed-Secrets §3.6).
    Required,
    /// A login with no credential and no client (a job, a worker, a run-as, the finish of a second factor whose password
    /// step checked the address): checked only when an address is given.
    IfGiven,
}

/// `ipAllowed` of the account and of every group it is in, `ALL_USERS` included: when any is set, the client address
/// must match one of them. With no address, a credential's sign-in ([`Address::Required`]) is refused when any is set,
/// and a login with no credential ([`Address::IfGiven`]) is not checked. A refusal is the invalid login error, and the
/// address and the account only in the server's log, so the answer tells the client neither that its credential was
/// right nor which address the server took for it (SEC-WEB-90).
pub(super) fn check_ip_allowed(account: &EntityValue, client_ip: &str, address: Address) -> Result<(), Error> {
    if client_ip.is_empty() && address == Address::IfGiven {
        return Ok(());
    }
    let mut allowed: Vec<String> = nonempty(text_field(account, "ipAllowed")).into_iter().collect();
    let facade = entity_facade()?;
    for group in super::preference::user_group_ids(Some(&text_field(account, "userId")))? {
        let row = facade
            .find("moqui.security.UserGroup")?
            .eq("userGroupId", Value::string(&group))
            .one()?;
        if let Some(pattern) = row.and_then(|row| nonempty(text_field(&row, "ipAllowed"))) {
            allowed.push(pattern);
        }
    }
    match_ip_allowed(account, client_ip, &allowed)
}

/// Whether `client_ip` matches one of `allowed`, the lists the account is held to: with none it is not held.
fn match_ip_allowed(account: &EntityValue, client_ip: &str, allowed: &[String]) -> Result<(), Error> {
    if allowed.is_empty() {
        return Ok(());
    }
    if client_ip.is_empty() {
        tracing::warn!(
            "Authenticate failed for user {} because it is held to an allowed IP list and the sign-in gave no client IP.",
            text_field(account, "username")
        );
        return Err(Error::new(INVALID_LOGIN));
    }
    if allowed.iter().any(|pattern| crate::web::ip_matches(pattern, client_ip)) {
        return Ok(());
    }
    tracing::warn!(
        "Authenticate failed for user {} because client IP {client_ip} is not in allowed list for user or group.",
        text_field(account, "username")
    );
    Err(Error::new(INVALID_LOGIN))
}

/// How long the groups' lists are kept with no write to them seen, for one made in the database directly.
const GROUP_LISTS_KEPT: Duration = Duration::from_secs(60);

/// The `ipAllowed` of each group that has one, by its id: most servers have none, so an open session's check
/// ([`session_address_allowed`]) then reads nothing. Kept until a write to `UserGroup` here or on a cluster peer, or for
/// [`GROUP_LISTS_KEPT`]. A sign-in reads the rows themselves.
#[derive(Default)]
struct GroupLists {
    read: Option<(u64, std::time::Instant)>,
    lists: Arc<HashMap<String, String>>,
}

fn group_lists(facade: &EntityFacade) -> Result<Arc<HashMap<String, String>>, Error> {
    let generation = super::authz::generation();
    let kept = facade.with_slot_read(GroupLists::default, |kept| {
        kept.read
            .is_some_and(|(at, read)| at == generation && read.elapsed() < GROUP_LISTS_KEPT)
            .then(|| Arc::clone(&kept.lists))
    });
    if let Some(lists) = kept {
        return Ok(lists);
    }
    let rows = facade
        .find("moqui.security.UserGroup")?
        .condition(Condition::is_not_null("ipAllowed"))
        .list()?;
    let lists: HashMap<String, String> = rows
        .iter()
        .filter_map(|row| Some((text_field(row, "userGroupId"), nonempty(text_field(row, "ipAllowed"))?)))
        .collect();
    let lists = Arc::new(lists);
    facade.with_slot(GroupLists::default, |kept| {
        // under the generation from before the read: a write that ran beside it has moved on, and is read next time
        kept.read = Some((generation, std::time::Instant::now()));
        kept.lists = Arc::clone(&lists);
    });
    Ok(lists)
}

/// Whether a session of `account` that is open may go on from `client_ip`, by the rule its sign-in was held to
/// ([`check_ip_allowed`]; ASVS 8.2.4), whatever credential began it: its cookie used from an address that is not allowed,
/// and one whose list was changed since, are no longer the account's. With no address (work of the server itself, a PASS
/// site's calls) nothing is checked, as at a login with no client. `groups` gives the user's groups, asked only where a
/// group has a list.
pub(super) fn session_address_allowed(
    facade: &EntityFacade,
    account: &EntityValue,
    client_ip: &str,
    groups: impl FnOnce() -> Result<Vec<String>, Error>,
) -> Result<bool, Error> {
    if client_ip.is_empty() {
        return Ok(true);
    }
    let mut allowed: Vec<String> = nonempty(text_field(account, "ipAllowed")).into_iter().collect();
    let lists = group_lists(facade)?;
    if !lists.is_empty() {
        allowed.extend(groups()?.iter().filter_map(|group| lists.get(group).cloned()));
    }
    Ok(match_ip_allowed(account, client_ip, &allowed).is_ok())
}

/// The groups of `user_id`, for [`session_address_allowed`] of a session that is not this thread's.
fn groups_of(user_id: &str) -> Result<Vec<String>, Error> {
    Ok(super::preference::user_group_ids(Some(user_id))?.into_iter().collect())
}

/// The visit that began before login, or the one a session put off and starts now, belongs to the user.
fn link_visit(facade: &EntityFacade, user_id: &str) -> Result<(), Error> {
    session::start_deferred_visit()?;
    let Some(visit_id) = session::visit_id()?.filter(|id| !id.is_empty()) else {
        return Ok(());
    };
    let mut visit = facade.make_value("moqui.server.Visit")?;
    visit.set("visitId", Value::string(visit_id));
    visit.set("userId", Value::string(user_id));
    visit.update(facade)?;
    Ok(())
}

/// Ask where the address of the visit that signed in is, on a service worker, as Java's `MoquiShiroRealm` after a login:
/// with `server-stats@visit-ip-info-on-login`, and only for a visit not known to be anywhere yet. The service the
/// framework has asks nobody; a component's of the same name may. A look for changes signs in by its key too, asked by
/// nobody, and may start nothing.
fn look_up_visit_address(facade: &EntityFacade) -> Result<(), Error> {
    if crate::watch::check::checking() {
        return Ok(());
    }
    let asked = ExecutionContext::with_current(|ec| {
        ec.factory().conf_setting("server-stats", "visit-ip-info-on-login") != "false"
    });
    let Some(visit_id) = session::visit_id()?.filter(|_| asked == Some(true) && !session::identity_held()) else {
        return Ok(());
    };
    if !crate::service::call::is_service_defined(VISIT_ADDRESS_SERVICE, Some(facade)) {
        return Ok(());
    }
    let _authz = without_authz();
    let visit = facade
        .find(session::VISIT)?
        .eq("visitId", Value::string(&visit_id))
        .use_cache(false)
        .one()?;
    let unplaced = visit.is_some_and(|visit| {
        !text_field(&visit, "clientIpAddress").is_empty()
            && text_field(&visit, "clientIpCountryGeoId").is_empty()
            && text_field(&visit, "clientIpTimeZone").is_empty()
    });
    if !unplaced {
        return Ok(());
    }
    let parameters = BTreeMap::from([("visitId".to_string(), Value::string(visit_id))]);
    crate::service::call::async_call(VISIT_ADDRESS_SERVICE, &parameters)
}

/// What the check of `password` against the account's stored hash takes less than one at the conf's cost.
fn burn_rest(account: &EntityValue, password: &str) {
    password::burn_rest(
        password,
        &text_field(account, "currentPassword"),
        &text_field(account, "passwordHashType"),
    );
}

fn legacy_hash(account: &EntityValue) -> bool {
    !password::is_argon2(
        &text_field(account, "passwordHashType"),
        &text_field(account, "currentPassword"),
    )
}

/// A stored hash a sign-in writes again: a legacy one, or an argon2 one made under the conf's cost
/// (`password/@argon2-memory-kib`, `@argon2-passes`).
fn stale_hash(account: &EntityValue) -> bool {
    legacy_hash(account) || password::under_cost(&text_field(account, "currentPassword"))
}

/// Whether the account has failed logins counted or is disabled (what a login that passes resets).
fn failed_or_disabled(account: &EntityValue) -> bool {
    field_i64(account, "successiveFailedLogins").unwrap_or(0) != 0
        || text_field(account, "disabled") == "Y"
        || field_millis(account, "disabledDateTime").is_some()
}

fn needs_reset(account: &EntityValue) -> bool {
    failed_or_disabled(account) || text_field(account, "hasLoggedOut") == "Y"
}

fn terminated(account: &EntityValue, now: i64) -> bool {
    field_millis(account, "terminateDate").is_some_and(|term| now > term)
}

/// Whether an account's live sign-ins are to end (impl-admin F4, F6, F42): it is disabled for good (`disabled` with no
/// `disabledDateTime`, as `disable#UserAccount` leaves it) or past its `terminateDate`, either of which stops a login. A
/// tarpit lock (disabled with a `disabledDateTime`) stops new logins only until it expires and does not end a session, so
/// failed logins by someone else cannot sign the account's owner out.
pub(crate) fn account_closed(account: &EntityValue, now: i64) -> bool {
    disabled_for_good(account) || terminated(account, now)
}

/// Disabled with no `disabledDateTime`, as `disable#UserAccount` leaves it: closed until an administrator enables it.
fn disabled_for_good(account: &EntityValue) -> bool {
    signin_core::disabled_for_good(account)
}

/// [`account_closed`] for the account `user_id`, read now; an unknown account is closed. For a job's run-as user and an
/// event stream's.
///
/// # Errors
///
/// Returns a storage error when the account cannot be read.
pub fn user_account_closed(user_id: &str) -> Result<bool, Error> {
    let _authz = without_authz();
    let facade = entity_facade()?;
    Ok(find_user_id(&facade, user_id)?.is_none_or(|account| account_closed(&account, now_millis())))
}

/// Whether an open socket or stream of the web session of `user_id` may go on: the account is not closed
/// ([`user_account_closed`]), and is allowed from the address the work gives ([`with_client_ip`]).
///
/// # Errors
///
/// Returns a storage error when the account cannot be read.
pub fn session_user_stands(user_id: &str) -> Result<bool, Error> {
    let _authz = without_authz();
    let facade = entity_facade()?;
    let Some(account) = find_user_id(&facade, user_id)? else {
        return Ok(false);
    };
    Ok(!account_closed(&account, now_millis())
        && session_address_allowed(&facade, &account, &client_ip(), || groups_of(user_id))?)
}

/// Those of `user_ids` whose account is closed ([`account_closed`]), read now in one query for up to 500 of them; an
/// unknown account is closed.
///
/// # Errors
///
/// Returns a storage error when the accounts cannot be read.
pub fn closed_accounts(
    facade: &EntityFacade,
    user_ids: std::collections::BTreeSet<String>,
) -> Result<std::collections::HashSet<String>, moqui_lib::error::Error> {
    let ids: Vec<String> = user_ids.into_iter().collect();
    let mut closed: std::collections::HashSet<String> = ids.iter().cloned().collect();
    let now = now_millis();
    for part in ids.chunks(500) {
        let accounts = facade
            .find("moqui.security.UserAccount")?
            .condition(crate::entity::Condition::is_in(
                "userId",
                part.iter().map(Value::string).collect(),
            ))
            .select_field("userId")
            .select_field("disabled")
            .select_field("disabledDateTime")
            .select_field("terminateDate")
            .use_cache(false)
            .disable_authz()
            .list()?;
        for account in accounts.values().iter().filter(|account| !account_closed(account, now)) {
            closed.remove(&text_field(account, "userId"));
        }
    }
    Ok(closed)
}

/// [`account_closed`] for the account of `username` (a job's run-as user), read now; an unknown account is closed.
///
/// # Errors
///
/// Returns a storage error when the account cannot be read.
pub fn username_account_closed(username: &str) -> Result<bool, Error> {
    let _authz = without_authz();
    let facade = entity_facade()?;
    Ok(find_username(&facade, username)?.is_none_or(|account| account_closed(&account, now_millis())))
}

fn password_expired(account: &EntityValue, now: i64) -> bool {
    let Some(set_at) = field_millis(account, "passwordSetDate") else {
        return false;
    };
    let weeks = policy::change_weeks();
    if weeks <= 0 {
        return false;
    }
    now.saturating_sub(set_at) / WEEK_MILLIS > weeks
}

fn password_ok(account: &EntityValue, password: &str) -> Result<bool, Error> {
    password::passwords_match(
        password,
        &text_field(account, "currentPassword"),
        &text_field(account, "passwordHashType"),
        &text_field(account, "passwordSalt"),
        text_field(account, "passwordBase64") == "Y",
    )
}

fn reject_history(
    facade: &EntityFacade,
    account: &EntityValue,
    user_id: &str,
    new_password: &str,
) -> Result<(), Error> {
    let base64 = text_field(account, "passwordBase64") == "Y";
    let rows = facade
        .find(PASSWORD_HISTORY)?
        .eq("userId", Value::string(user_id))
        .list()?;
    for row in rows.iter() {
        let matched = password::passwords_match(
            new_password,
            &text_field(row, "password"),
            &text_field(row, "passwordHashType"),
            &text_field(row, "passwordSalt"),
            base64,
        )?;
        if matched {
            let limit = policy::history_limit();
            return Err(Error::new(format!("Password was used in last {limit} passwords")));
        }
    }
    Ok(())
}

fn remember_history(facade: &EntityFacade, account: &EntityValue, user_id: &str) -> Result<(), Error> {
    let mut row = facade.make_value(PASSWORD_HISTORY)?;
    row.set("userId", Value::string(user_id));
    row.set("fromDate", now_value());
    row.set("password", Value::string(text_field(account, "currentPassword")));
    row.set("passwordSalt", Value::string(text_field(account, "passwordSalt")));
    row.set(
        "passwordHashType",
        Value::string(text_field(account, "passwordHashType")),
    );
    row.create(facade)?;
    Ok(())
}

fn trim_history(facade: &EntityFacade, user_id: &str, keep: usize) -> Result<(), Error> {
    let rows = facade
        .find(PASSWORD_HISTORY)?
        .eq("userId", Value::string(user_id))
        .order_by("fromDate", false)
        .order_by("userPasswordHistoryId", false)
        .list()?;
    let overflow = rows.len().saturating_sub(keep);
    for row in rows.iter().take(overflow) {
        row.delete(facade)?;
    }
    Ok(())
}

/// The account of a username a client gave, by its canonical form (plans/archive/Sealed-Secrets.md §3.6, S7b): the lookup of
/// every sign-in, before the lockout count, so `Bob` and `bob` are one account and one count.
fn find_username(facade: &EntityFacade, username: &str) -> Result<Option<EntityValue>, Error> {
    super::canonical::find_account(facade, username, false)
}

/// [`find_username`] through the entity cache.
fn find_username_cached(facade: &EntityFacade, username: &str) -> Result<Option<EntityValue>, Error> {
    super::canonical::find_account(facade, username, true)
}

pub(super) fn find_user_id(facade: &EntityFacade, user_id: &str) -> Result<Option<EntityValue>, Error> {
    Ok(facade.find(USER_ACCOUNT)?.eq("userId", Value::string(user_id)).one()?)
}

fn update_user(facade: &EntityFacade, user_id: &str, fields: &[(&str, Value)]) -> Result<(), Error> {
    let mut value = facade.make_value(USER_ACCOUNT)?;
    value.set("userId", Value::string(user_id));
    for (name, field) in fields {
        value.set(*name, field.clone());
    }
    value.update(facade)?;
    Ok(())
}

fn mark_logged_out(facade: &EntityFacade, user_id: &str) -> Result<(), Error> {
    update_user(facade, user_id, &[("hasLoggedOut", Value::string("Y"))])
}

/// Refuse to check, or to count, a password or a code of the account `user_id` in a sim: a wrong one counts toward the
/// account's lock, on the account itself, and a try or a preview changes nothing there. One that was checked and not
/// counted could be tried again and again.
fn not_in_sim(facade: &EntityFacade, user_id: &str) -> Result<(), Error> {
    if !facade.sim_active() {
        return Ok(());
    }
    crate::entity::fence::check_effect(crate::entity::fence::Effect::Credential, &format!("user {user_id}"))?;
    Err(Error::new(
        "A password or a code is not checked in a sim, where a wrong one is not counted",
    ))
}

/// Failed-login count commits on a reserve connection, so the caller's rollback does not drop it.
///
/// The update only applies to the count that was read, and a lost race reads again, so parallel
/// guesses cannot count as one. The one that starts a lock is kept in the login history as that, whatever was tried (a
/// password, a second factor's code, an old password), and the account's owner is told by its row.
fn increment_failed(facade: &EntityFacade, user_id: &str) -> Result<(), Error> {
    not_in_sim(facade, user_id)?;
    let statements = facade.with_entity(USER_ACCOUNT, |entity, dialect, _| {
        let by_user = Condition::equals("userId", Value::string(user_id));
        let fields = [
            FieldRef::new("successiveFailedLogins"),
            FieldRef::new("disabled"),
            FieldRef::new("disabledDateTime"),
        ];
        let set = ["successiveFailedLogins", "disabled", "disabledDateTime"];
        let select_sql = sql_select(entity, dialect, &fields, Some(&by_user), &[], LimitOffset::default())?.sql;
        let counted = Condition::and(vec![
            by_user.clone(),
            Condition::equals("successiveFailedLogins", Value::I64(0)),
        ]);
        let uncounted = Condition::and(vec![by_user.clone(), Condition::is_null("successiveFailedLogins")]);
        Ok(IncrementSql {
            select: select_sql,
            update_counted: sql_update(entity, dialect, &set, Some(&counted))?.sql,
            update_uncounted: sql_update(entity, dialect, &set, Some(&uncounted))?.sql,
        })
    })?;
    let tx = facade.transactions_for(USER_ACCOUNT)?;
    let user_id = user_id.to_string();
    let started = std::time::Instant::now();
    let locks = tx.with_reserve(|conn| apply_failed_increment(conn, &statements, &user_id))?;
    LoginCheck::checking().unknown.note_count_time(started.elapsed());
    // failed sign-ins of one account, across every path that counts one, for an alert outside the server (§3.12)
    crate::security_events::note_signin_failure(&user_id);
    if locks {
        save_attempt(&user_id, &Attempt::of_result(LOCKED));
    }
    Ok(())
}

struct IncrementSql {
    select: String,
    update_counted: String,
    update_uncounted: String,
}

const INCREMENT_ATTEMPTS: usize = 8;

/// Whether the failure counted starts a lock of the account.
fn apply_failed_increment(
    conn: &mut dyn DbConnection,
    statements: &IncrementSql,
    user_id: &str,
) -> Result<bool, moqui_lib::error::Error> {
    conn.begin()?;
    let outcome = write_failed_increment(conn, statements, user_id);
    match outcome {
        Ok(locks) => conn.commit().map(|()| locks),
        Err(err) => {
            let _ = conn.rollback();
            Err(err)
        }
    }
}

fn write_failed_increment(
    conn: &mut dyn DbConnection,
    statements: &IncrementSql,
    user_id: &str,
) -> Result<bool, moqui_lib::error::Error> {
    let key = [Value::string(user_id)];
    for _ in 0..INCREMENT_ATTEMPTS {
        let rows = conn.query(&statements.select, &key)?;
        let Some(row) = rows.first() else {
            return Err(moqui_lib::error::Error::new(format!("no UserAccount {user_id}")));
        };
        let previous = row.get("successiveFailedLogins").filter(|value| !value.is_null());
        let next = row_i64(row, "successiveFailedLogins").saturating_add(1);
        // An account disabled for good (`disabled` with no `disabledDateTime`) stays so: a lock time would turn it into a
        // tarpit lock that ends by itself (SEC-WEB-01). Only the count goes up.
        let disabled_flag = row.get("disabled").and_then(Value::as_str).map(str::trim) == Some("Y");
        let closed = disabled_flag && row_value(row, "disabledDateTime").is_null();
        // An attempt during a lock window counts but does not restart the window, so attempts that go on (or the owner's
        // integration) cannot keep the account locked for as long as they last (SEC-WEB-03).
        let window = policy::disable_minutes().saturating_mul(60_000);
        let locked = disabled_flag
            && value_millis(&row_value(row, "disabledDateTime"))
                .is_some_and(|at| at.saturating_add(window) > now_millis());
        let disable = next > policy::max_failures() && !closed && !locked;
        let disabled = if disable {
            Value::string("Y")
        } else {
            row_value(row, "disabled")
        };
        let when = if disable {
            now_value()
        } else {
            row_value(row, "disabledDateTime")
        };
        let mut params = vec![Value::I64(next), disabled, when, Value::string(user_id)];
        let sql = match previous {
            Some(_) => {
                params.push(Value::I64(row_i64(row, "successiveFailedLogins")));
                &statements.update_counted
            }
            None => &statements.update_uncounted,
        };
        if conn.execute(sql, &params)? > 0 {
            return Ok(disable);
        }
    }
    Err(moqui_lib::error::Error::new(format!(
        "could not count a failed login for {user_id}: the account kept changing"
    )))
}

fn row_value(row: &DbRow, name: &str) -> Value {
    row.get(name).cloned().unwrap_or(Value::Null)
}

/// A count read straight from the driver: Postgres gives a `NUMERIC(20,0)` column as a decimal.
fn row_i64(row: &DbRow, name: &str) -> i64 {
    row.get(name).and_then(value_i64).unwrap_or(0)
}

pub(super) fn text_field(value: &EntityValue, name: &str) -> String {
    value.get(name).and_then(Value::as_str).unwrap_or("").to_string()
}

fn field_i64(value: &EntityValue, name: &str) -> Option<i64> {
    value.get(name).and_then(value_i64)
}

fn field_millis(value: &EntityValue, name: &str) -> Option<i64> {
    value.get(name).and_then(value_millis)
}

fn value_i64(value: &Value) -> Option<i64> {
    match value {
        Value::I64(number) => Some(*number),
        Value::I32(number) => Some(i64::from(*number)),
        Value::Decimal(number) if number.is_integer() => i64::try_from(*number).ok(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

pub fn value_millis(value: &Value) -> Option<i64> {
    match value {
        Value::Timestamp(timestamp) => Some(timestamp.as_millisecond()),
        other => value_i64(other),
    }
}

fn nonempty(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

#[cfg(test)]
#[path = "login_tests.rs"]
mod tests;
