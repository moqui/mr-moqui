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

//! Second factor: when a user needs one, TOTP, and the random codes of the single-use factor.
//!
//! The authenticator app codes are the samstevens defaults the Java services use: HMAC-SHA1, six
//! digits, a 30 second period, and one period of drift either way. The secret is 32 base32
//! characters, 160 bits.

use moqui_db::sql::Condition;
use moqui_lib::object::Value;

use super::login::{entity_facade, now_value};
use super::password::simple_hash;
use super::preference::user_group_ids;
use crate::context::{Error, ExecutionContext};

const AUTHC_FACTOR: &str = "moqui.security.UserAuthcFactor";
const USER_GROUP: &str = "moqui.security.UserGroup";
/// The salt Java hashes single-use codes with. The hash type is the conf password default.
const SINGLE_USE_SALT: &str = "SaltySalt";

/// `get#UserAuthcFactorRequired`: the user has a factor in date, or is in a group with
/// `requireAuthcFactor` set. Login asks this before it sets the user.
///
/// The service `get#UserAuthcFactorRequired` in `framework/service/org/moqui/impl/UserServices.xml` stays for the
/// screens and `update#Password`, and is the same rule: change both together.
///
/// # Errors
///
/// Returns an error when the factor or group rows cannot be read.
pub fn second_factor_required(user_id: &str) -> Result<bool, Error> {
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let facade = entity_facade()?;
    let now = now_value();
    let factors = facade
        .find(AUTHC_FACTOR)?
        .eq("userId", Value::string(user_id))
        .condition(date_filter(&now))
        .count()?;
    if factors > 0 {
        return Ok(true);
    }
    let groups: Vec<Value> = user_group_ids(Some(user_id))?.into_iter().map(Value::String).collect();
    let required = facade
        .find(USER_GROUP)?
        .condition(Condition::is_in("userGroupId", groups))
        .eq("requireAuthcFactor", Value::string("Y"))
        .count()?;
    Ok(required > 0)
}

/// The `date-filter` of the factor finds: from is null or not after now, thru is null or after now.
fn date_filter(now: &Value) -> Condition {
    Condition::and(vec![
        Condition::or(vec![
            Condition::is_null("fromDate"),
            Condition::less_equal("fromDate", now.clone()),
        ]),
        Condition::or(vec![
            Condition::is_null("thruDate"),
            Condition::greater("thruDate", now.clone()),
        ]),
    ])
}

/// A new TOTP shared secret, as `DefaultSecretGenerator` makes it: base32 of 20 random bytes.
pub fn totp_secret() -> String {
    let mut bytes = [0u8; 20];
    if let Err(err) = getrandom::fill(&mut bytes) {
        // no secret is better than a guessable one: an empty secret never matches
        tracing::error!(error = %err, "no random bytes for a TOTP secret");
        return String::new();
    }
    super::totp::base32(&bytes)
}

/// True when `code` is the authenticator code for `secret` now, or one period either side.
///
/// A secret that is not base32, or is too short to be a TOTP key, never matches.
pub fn totp_code_valid(secret: &str, code: &str) -> bool {
    let Some(key) = super::totp::key(secret) else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    super::totp::matches(&key, code.trim(), now)
}

/// The step of the authenticator code `code` for `secret` now (one step either side), when it is after `after`, the last
/// step a code of this factor was taken for (`UserAuthcFactor.lastTotpStep`): a code works once (SEC-WEB-12). `None` when
/// the code is not valid now or its step was already used.
pub fn totp_code_step(secret: &str, code: &str, after: Option<u64>) -> Option<u64> {
    let key = super::totp::key(secret)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    super::totp::matching_step(&key, code.trim(), now, after)
}

/// The authenticator code for `secret` now, as an app shows it. For the tests that sign in with one (other crates'
/// through `test-support`).
#[cfg(any(test, feature = "test-support"))]
pub fn totp_code_now(secret: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    super::totp::code(&super::totp::key(secret).unwrap_or_default(), now / super::totp::STEP)
}

/// The `otpauth://totp/` URI an authenticator app scans: the issuer and label, the secret, SHA1,
/// six digits, and 30 seconds, as `QrData` holds them. `None` when the secret or label is not valid.
pub fn totp_uri(label: &str, issuer: &str, secret: &str) -> Option<String> {
    let issuer = Some(issuer).filter(|text| !text.is_empty());
    super::totp::uri(label, issuer, &super::totp::key(secret)?)
}

/// The stored form of a single-use code: `getSimpleHash(code, 'SaltySalt')`, the conf password
/// hash type in hex. It is a lookup key, so it is never argon2.
///
/// # Errors
///
/// Returns an error when the conf names a hash type this port does not have.
pub fn single_use_hash(code: &str) -> Result<String, Error> {
    simple_hash(code, SINGLE_USE_SALT, "", false)
}

/// `new SecureRandom().nextInt(bound).toString().padLeft(width, '0')`, with `bound` the largest
/// number of `width` digits as in the Java services: 6 digits for a sent code, 8 for a printed one.
///
/// # Errors
///
/// Returns an error when the system random source fails.
pub fn random_code(width: usize) -> Result<String, Error> {
    let width = width.clamp(1, 9);
    let bound = 10_u32.pow(u32::try_from(width).unwrap_or(9)) - 1;
    let number = random_below(bound)?;
    Ok(format!("{number:0width$}"))
}

/// Uniform in `0..bound`, rejecting the top of the `u32` range that would skew the remainder.
fn random_below(bound: u32) -> Result<u32, Error> {
    let zone = u32::MAX - (u32::MAX % bound);
    loop {
        let mut bytes = [0_u8; 4];
        getrandom::fill(&mut bytes).map_err(|err| Error::new(format!("random source failed: {err}")))?;
        let value = u32::from_le_bytes(bytes);
        if value < zone {
            return Ok(value % bound);
        }
    }
}

/// `StringUtilities.getRandomString(length)`: URL-safe base64 of `length` random bytes, cut to
/// `length` characters.
///
/// # Errors
///
/// Returns an error when the system random source fails.
pub fn random_string(length: usize) -> Result<String, Error> {
    use base64::Engine;
    let mut bytes = vec![0_u8; length];
    getrandom::fill(&mut bytes).map_err(|err| Error::new(format!("random source failed: {err}")))?;
    let mut text = base64::engine::general_purpose::URL_SAFE.encode(bytes);
    text.truncate(length);
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 appendix B, SHA1, as six digits: the key is the ASCII `12345678901234567890`.
    #[test]
    fn totp_matches_the_rfc_vector_and_rejects_other_codes() {
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        let key = super::super::totp::key(secret).unwrap();
        assert_eq!(super::super::totp::code(&key, 59 / 30), "287082");
        assert_eq!(super::super::totp::code(&key, 1_111_111_109 / 30), "081804");
        assert!(super::super::totp::matches(&key, "287082", 59));
        assert!(
            super::super::totp::matches(&key, "287082", 59 + 30),
            "one period of drift is allowed"
        );
        assert!(!super::super::totp::matches(&key, "287082", 59 + 90));
        let now = totp_code_now(secret);
        assert!(totp_code_valid(&secret.to_ascii_lowercase(), &now));
        assert!(!totp_code_valid(secret, "12345"));
        assert!(!totp_code_valid("not base32!", &now));
    }

    #[test]
    fn a_new_secret_is_32_base32_characters_and_the_uri_names_issuer_and_label() {
        let secret = totp_secret();
        assert_eq!(secret.len(), 32, "{secret}");
        assert!(secret
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ('2'..='7').contains(&ch)));
        let uri = totp_uri("ada", "example.com", &secret).unwrap();
        assert!(uri.starts_with("otpauth://totp/example.com:ada?"), "{uri}");
        assert!(uri.contains(&format!("secret={secret}")), "{uri}");
        assert!(uri.contains("issuer=example.com"), "{uri}");
    }

    #[test]
    fn random_codes_have_the_width_and_strings_are_url_safe() {
        for _ in 0..50 {
            let code = random_code(6).unwrap();
            assert_eq!(code.len(), 6);
            assert!(code.chars().all(|ch| ch.is_ascii_digit()));
        }
        assert_eq!(random_code(8).unwrap().len(), 8);
        let text = random_string(12).unwrap();
        assert_eq!(text.len(), 12);
        assert!(text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'));
    }
}

/// The second-factor services of the login screens and the REST login (`framework/service/.../UserServices.xml`).
pub(crate) const FACTOR_INFO: &str = "org.moqui.impl.UserServices.get#ExternalUserAuthcFactorInfo";
pub(crate) const VALIDATE_CODE: &str = "org.moqui.impl.UserServices.validate#ExternalUserAuthcCode";
pub(crate) const SEND_CODE: &str = "org.moqui.impl.UserServices.send#ExternalAuthcCode";
/// The session attribute of the last code sent for a re-authentication (epoch millis), and the gap before another.
const REAUTH_CODE_SENT: &str = "moquiReauthCodeSent";
const REAUTH_CODE_GAP_MILLIS: i64 = 30_000;
/// A code of a named user, counted as a login when wrong (a re-authentication's second factor).
const VALIDATE_USER_CODE: &str = "org.moqui.impl.UserServices.validate#UserAuthcFactorCode";
pub(crate) const CODE_NOT_VALID: &str = "Authentication code is not valid";

/// What a login with a password and maybe a code came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodeLogin {
    LoggedIn,
    /// The password was right and the account needs a code: `text` says which factors take one (or that the code given
    /// was not valid), and `sendable` are the factors a code can be sent to.
    CodeNeeded {
        text: String,
        sendable: Vec<SendableFactor>,
    },
}

/// A factor that gets a code sent (email, SMS): its `factorId` and the masked address or number to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendableFactor {
    pub factor_id: String,
    pub label: String,
}

/// A login outside an HTTP request that takes a second factor's code as `/rest/login` does: [`super::login_user`],
/// then, when the account needs a factor, `validate#ExternalUserAuthcCode` on `code` and [`super::internal_login_user`]
/// on the user it verified. With no code, or one that is not valid, the answer names the factors and logs no one in.
///
/// # Errors
///
/// Returns the login errors (a wrong password, a locked account) and the service errors.
pub fn login_with_code(username: &str, password: &str, code: &str) -> Result<CodeLogin, Error> {
    super::login_user(username, password)?;
    let pending = super::session::session_attribute_flag(super::AUTHC_FACTOR_REQUIRED);
    match super::signin_core::after_password(super::signin_core::path::SSH_DIALOG, pending) {
        super::signin_core::AfterPassword::SignedIn => {
            return match super::current_user_id()? {
                Some(id) if !id.is_empty() => Ok(CodeLogin::LoggedIn),
                _ => Err(Error::new("Login failed")),
            };
        }
        super::signin_core::AfterPassword::AskCode => {}
        super::signin_core::AfterPassword::SignedOut | super::signin_core::AfterPassword::Refused => {
            return Err(Error::new(super::signin_core::REFUSAL));
        }
    }
    let mut wrong = false;
    if !code.is_empty() {
        let validated = factor_service(VALIDATE_CODE, &[("code", code)])?;
        if validated.get("verified").is_some_and(truthy) {
            let verified = validated
                .get("username")
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default();
            super::internal_login_user_verified(&verified, true)?;
            return Ok(CodeLogin::LoggedIn);
        }
        wrong = true;
    }
    code_needed(wrong)
}

/// The email and SMS factors of a factor info answer (`get#ExternalUserAuthcFactorInfo`), each with its address or
/// number to show.
fn sendable_of(info: &std::collections::BTreeMap<String, Value>) -> Vec<SendableFactor> {
    list_of(info.get("sendableFactors"))
        .iter()
        .filter_map(|factor| {
            let Value::Map(map) = factor else {
                return None;
            };
            let text = |name: &str| {
                map.get(name)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            let factor_id = text("factorId");
            let option = text("factorOption");
            (!factor_id.is_empty()).then(|| SendableFactor {
                label: if option.is_empty() { factor_id.clone() } else { option },
                factor_id,
            })
        })
        .collect()
}

/// The factors a code for [`reauthenticate`] can be sent to ([`send_reauth_code`]), while the signed-in user's password
/// checked there still holds (five minutes); none otherwise.
///
/// # Errors
///
/// Returns the factor service's errors.
pub fn reauth_sendable_factors() -> Result<Vec<SendableFactor>, Error> {
    let user_id = signed_in()?;
    if !super::login::reauth_password_checked(&user_id) {
        return Ok(Vec::new());
    }
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    Ok(sendable_of(&factor_service(FACTOR_INFO, &[])?))
}

/// The answer that asks for a code: which factors take one (or that the code given was not valid), and the factors a
/// code can be sent to. The user is the pre-authenticated one, else the signed-in one.
fn code_needed(wrong: bool) -> Result<CodeLogin, Error> {
    let info = factor_service(FACTOR_INFO, &[])?;
    let kinds: Vec<String> = list_of(info.get("factorTypeDescriptions"))
        .iter()
        .map(moqui_lib::object::to_plain_string)
        .filter(|text| !text.is_empty())
        .collect();
    let sendable = sendable_of(&info);
    let text = if wrong {
        crate::l10n::localize(CODE_NOT_VALID).unwrap_or_else(|_| CODE_NOT_VALID.to_string())
    } else if kinds.is_empty() {
        "Enter the authentication code".to_string()
    } else {
        format!("Enter the authentication code ({})", kinds.join(", "))
    };
    Ok(CodeLogin::CodeNeeded { text, sendable })
}

/// Confirm the signed-in user again, for an action that needs a recent sign-in (`check#RecentAuth`): the account's
/// password, then the code of its second factor when it has one. Nothing about the login changes: the session keeps its
/// user and id. A wrong password or code counts as a failed login. A password checked here is remembered for five
/// minutes, so the code may come in a later request without it. On success the session's last sign-in is now.
///
/// # Errors
///
/// Returns an error with nobody signed in, for a wrong password (the login's own message), for an account without a
/// password (it signs in through an identity provider), and the factor services' errors.
pub fn reauthenticate(password: &str, code: &str) -> Result<CodeLogin, Error> {
    let user_id = signed_in()?;
    // an account with no password (it signs in through an identity provider) confirms by the code mailed to its
    // verified address (send_reauth_email_code), whatever its provider does (SEC-WEB-84); a wrong code counts as a
    // failed login
    if password.is_empty() && !code.is_empty() && reauth_email_address(&user_id)?.is_some() {
        let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
        let validated = factor_service(
            VALIDATE_USER_CODE,
            &[("userId", &user_id), ("code", code), ("countFailure", "true")],
        )?;
        if !validated.get("verified").is_some_and(truthy) {
            return Err(Error::new(CODE_NOT_VALID));
        }
        super::login::note_recent_auth(&user_id);
        return Ok(CodeLogin::LoggedIn);
    }
    if !password.is_empty() || !super::login::reauth_password_checked(&user_id) {
        super::login::check_reauth_password(&user_id, password)?;
    }
    let second_factor = second_factor_required(&user_id)?;
    if second_factor {
        if code.is_empty() {
            let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
            return code_needed(false);
        }
        // the user's own factor rows, whatever the caller may do
        let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
        let validated = factor_service(
            VALIDATE_USER_CODE,
            &[("userId", &user_id), ("code", code), ("countFailure", "true")],
        )?;
        if !validated.get("verified").is_some_and(truthy) {
            // a refused code leaves the password checked, so the user may try another code; it counted as a failed
            // login and was noted for the web protection as a wrong password is (login.rs check_counted_code)
            return code_needed(true);
        }
    }
    super::login::note_recent_auth(&user_id);
    // the password and the code: a strong sign-in (login.rs LAST_STRONG_AUTH)
    if second_factor {
        super::login::note_strong_auth(&user_id);
    }
    Ok(CodeLogin::LoggedIn)
}

/// Send a code to `factor_id` for [`reauthenticate`], once the password was checked in the last five minutes.
///
/// # Errors
///
/// Returns an error with nobody signed in, before the password was checked, and the service's errors.
pub fn send_reauth_code(factor_id: &str) -> Result<(), Error> {
    let user_id = signed_in()?;
    if !super::login::reauth_password_checked(&user_id) {
        return Err(Error::new("Enter your password first"));
    }
    // An email or SMS costs: one send per REAUTH_CODE_GAP_MILLIS in a session.
    let now = super::login::now_millis();
    let last = super::session::session_attribute(REAUTH_CODE_SENT).and_then(|text| text.parse::<i64>().ok());
    if last.is_some_and(|at| (0..REAUTH_CODE_GAP_MILLIS).contains(&(now - at))) {
        return Err(Error::new(
            "A code was sent a moment ago: wait half a minute before asking for another",
        ));
    }
    super::session::set_session_attribute(REAUTH_CODE_SENT, Some(&now.to_string()));
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    factor_service(SEND_CODE, &[("factorId", factor_id)]).map(|_| ())
}

fn signed_in() -> Result<String, Error> {
    super::login::current_user()
}

/// The address a code for a re-authentication of `user_id` goes to, when the account has no password (it signs in only
/// through an identity provider): its `emailAddress`, when a `VerifiedAddress` row says that address was verified (by
/// the provider under a verified-email rule, or by the registration's mail link). `None` for an account with a
/// password, which confirms by it, and for one without a verified address.
///
/// # Errors
///
/// Returns a storage error.
fn reauth_email_address(user_id: &str) -> Result<Option<String>, Error> {
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let facade = entity_facade()?;
    let Some(account) = facade
        .find("moqui.security.UserAccount")?
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .one()?
    else {
        return Ok(None);
    };
    let text = |name: &str| {
        account
            .get(name)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    let address = text("emailAddress");
    if !text("currentPassword").is_empty() || address.trim().is_empty() {
        return Ok(None);
    }
    let verified = facade
        .find("moqui.security.public.VerifiedAddress")?
        .eq("userId", Value::string(user_id))
        .eq("emailAddress", Value::string(&address))
        .one()?
        .is_some_and(|row| {
            row.get("verifiedDate")
                .is_some_and(|at| !moqui_lib::object::is_empty(at))
        });
    Ok(verified.then_some(address))
}

/// Whether [`send_reauth_email_code`] serves `user_id`: an account with no password and a verified address.
///
/// # Errors
///
/// Returns a storage error.
pub fn reauth_email_code_offered(user_id: &str) -> Result<bool, Error> {
    Ok(reauth_email_address(user_id)?.is_some())
}

/// Mail a code to the signed-in account's verified address for [`reauthenticate`], for an account with no password:
/// it confirms who it is without its identity provider, which may answer from a session of its own (SEC-WEB-84). One
/// send per half minute in a session, as [`send_reauth_code`].
///
/// # Errors
///
/// Returns an error with nobody signed in, for an account with a password or no verified address, within the gap, and
/// the service's errors.
pub fn send_reauth_email_code() -> Result<(), Error> {
    let user_id = signed_in()?;
    if reauth_email_address(&user_id)?.is_none() {
        return Err(Error::new(
            "This account has no verified email address to send a code to: sign in again through its provider",
        ));
    }
    let now = super::login::now_millis();
    let last = super::session::session_attribute(REAUTH_CODE_SENT).and_then(|text| text.parse::<i64>().ok());
    if last.is_some_and(|at| (0..REAUTH_CODE_GAP_MILLIS).contains(&(now - at))) {
        return Err(Error::new(
            "A code was sent a moment ago: wait half a minute before asking for another",
        ));
    }
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    // a mailbox is not flooded however many sessions ask: codes to the account's address in the last hour, whoever
    // asked, at most `login@reauth-email-codes-per-hour`
    let cap = super::policy::reauth_email_codes_per_hour();
    let sent = super::login::entity_facade()?
        .find("moqui.security.UserAuthcFactor")?
        .eq("userId", Value::string(&user_id))
        .eq("fromFactorId", Value::string(ACCOUNT_EMAIL_FACTOR))
        .eq("factorTypeEnumId", Value::string("UafSingleUse"))
        .condition(Condition::greater(
            "fromDate",
            super::login::stamp_value(now - HOUR_MILLIS),
        ))
        .count()?;
    if sent >= cap {
        tracing::warn!(
            "A re-authentication code to the address of {user_id} was refused: {sent} were sent in the last hour"
        );
        return Err(Error::new(
            "Codes were sent to your email address too many times in the last hour: try again later",
        ));
    }
    super::session::set_session_attribute(REAUTH_CODE_SENT, Some(&now.to_string()));
    let username = super::current_username()?.unwrap_or_default();
    // a code for a re-authentication is good for minutes, not the day a sign-in's code is
    let parameters = std::collections::BTreeMap::from([
        ("username".to_string(), Value::string(username)),
        (
            "thruDate".to_string(),
            super::login::stamp_value(now + REAUTH_EMAIL_CODE_MILLIS),
        ),
    ]);
    factor_service_with(SEND_ACCOUNT_EMAIL_CODE, &parameters).map(|_| ())
}

/// The factor id a code to the account's own `emailAddress` comes from (`send#AuthcCodeUserAccountEmail`).
const ACCOUNT_EMAIL_FACTOR: &str = "UserAccountEmail";
/// How long a re-authentication's mailed code is good for: ten minutes.
const REAUTH_EMAIL_CODE_MILLIS: i64 = 10 * 60 * 1000;
const HOUR_MILLIS: i64 = 60 * 60 * 1000;

/// The service that mails a single-use code to an account's `emailAddress` (`UserServices.xml`).
const SEND_ACCOUNT_EMAIL_CODE: &str = "org.moqui.impl.UserServices.send#AuthcCodeUserAccountEmail";

/// Send a code to `factor_id` for a login the password starts here, as `/rest/login` then `sendOtp` do in one
/// session.
///
/// # Errors
///
/// Returns the login errors, an error when the account needs no code, and the service's errors.
pub fn send_login_code(username: &str, password: &str, factor_id: &str) -> Result<(), Error> {
    super::login_user(username, password)?;
    if !super::session::session_attribute_flag(super::AUTHC_FACTOR_REQUIRED) {
        return Err(Error::new("This account needs no authentication code"));
    }
    factor_service(SEND_CODE, &[("factorId", factor_id)]).map(|_| ())
}

/// A factor service's out-parameters; the errors it left are the error, and are cleared.
fn factor_service(name: &str, pairs: &[(&str, &str)]) -> Result<std::collections::BTreeMap<String, Value>, Error> {
    let parameters = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), Value::string(*value)))
        .collect();
    factor_service_with(name, &parameters)
}

/// [`factor_service`] with parameters of any type.
fn factor_service_with(
    name: &str,
    parameters: &std::collections::BTreeMap<String, Value>,
) -> Result<std::collections::BTreeMap<String, Value>, Error> {
    let result = crate::service::sync(name, parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors_text();
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    if !errors.is_empty() {
        return Err(Error::new(errors.join("\n")));
    }
    result
}

pub(super) fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::String(text) => text == "true",
        _ => false,
    }
}

fn list_of(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::List(items)) => items,
        _ => &[],
    }
}
