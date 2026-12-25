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
//! digits, a 30 second period, and one period of drift either way (`login@authenticator-drift-steps`). The secret is
//! 32 base32 characters, 160 bits.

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

/// Whether the user signs in with a second factor: [`SignInFactors::required`]. The login asks this before it sets the
/// user; the service `get#UserAuthcFactorRequired` (the screens, `update#Password`) answers it too
/// (`ec.user.secondFactorRequired`).
///
/// # Errors
///
/// Returns an error when the factor or group rows cannot be read.
pub fn second_factor_required(user_id: &str) -> Result<bool, Error> {
    let factors = sign_in_factors(user_id)?;
    if factors.unconfirmed_alone {
        tracing::warn!(
            "User {user_id} signs in with the password alone: their second factor was never confirmed and the account has \
             no email address to send a code to"
        );
    }
    Ok(factors.required)
}

/// What asks for a second factor at a sign-in of an account, and what answers it ([`sign_in_factors`];
/// `ec.user.signInFactors` for the services).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SignInFactors {
    /// The password alone does not sign in.
    pub(crate) required: bool,
    /// The factors whose code is taken.
    pub(crate) factor_ids: Vec<String>,
    /// A code sent to the account's own email address (`UserAccountEmail`) is taken: no factor's is.
    pub(crate) account_email: bool,
    /// The account's only factor is a phone that nobody confirmed, and there is no other way to ask for one.
    unconfirmed_alone: bool,
}

/// The rule for the second factor of an account, the only one: the login ([`second_factor_required`]), what it offers
/// (`get#UserAuthcFactorInfo`) and the administrators' reports of who signs in with one all ask here.
///
/// - A factor in date is asked for, and then nothing else. One past its end date was ended: by whoever removed it, by its
///   use (a printed code), or on the day somebody chose when it was set up.
/// - Some in date are not: a phone never verified, since nobody showed that its codes reach the owner, any phone while
///   `login@phone-codes` is off, and an email address while `login@email-codes` is. With no other factor a code to the
///   account's email address is asked for. With no address either, or while emailed codes are off, an account whose kind
///   of factor was turned off cannot sign in until it has another. A phone never verified leaves the password alone where
///   the account has no address, which is logged.
/// - A group with `requireAuthcFactor` asks for one in any case, by email when the account has none.
/// - Turning emailed codes off lets nobody in by less than before: who owed a code still owes one.
///
/// # Errors
///
/// Returns an error when the factor, account or group rows cannot be read.
pub(crate) fn sign_in_factors(user_id: &str) -> Result<SignInFactors, Error> {
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let facade = entity_facade()?;
    let rows = facade
        .find(AUTHC_FACTOR)?
        .eq("userId", Value::string(user_id))
        .condition(date_filter(&now_value()))
        .order_by("factorTypeEnumId", false)
        .order_by("fromDate", false)
        .use_cache(false)
        .list()?;
    let (phones, emails) = (super::policy::phone_codes(), super::policy::email_codes());
    let mut factors = SignInFactors::default();
    let (mut unconfirmed, mut turned_off) = (false, false);
    for row in rows.into_values() {
        let text = |name: &str| super::login::text_field(&row, name);
        let (phone, email) = (
            text("factorTypeEnumId") == "UafSms",
            text("factorTypeEnumId") == "UafEmail",
        );
        if !text("fromFactorId").is_empty() {
            // a code that was sent is a step of a sign-in, not a factor
        } else if phone && text("needsValidation") == "Y" {
            unconfirmed = true;
        } else if (phone && !phones) || (email && !emails) {
            turned_off = true;
        } else {
            factors.factor_ids.push(text("factorId"));
        }
    }
    if !factors.factor_ids.is_empty() {
        factors.required = true;
        return Ok(factors);
    }
    let has_address = facade
        .find("moqui.security.UserAccount")?
        .eq("userId", Value::string(user_id))
        .one()?
        .is_some_and(|account| !super::login::text_field(&account, "emailAddress").is_empty());
    factors.account_email = has_address && emails;
    factors.required = turned_off || (unconfirmed && has_address) || group_requires_factor(&facade, user_id)?;
    factors.unconfirmed_alone = unconfirmed && !factors.required;
    Ok(factors)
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

fn group_requires_factor(facade: &crate::entity::EntityFacade, user_id: &str) -> Result<bool, Error> {
    let groups: Vec<Value> = user_group_ids(Some(user_id))?.into_iter().map(Value::String).collect();
    let required = facade
        .find(USER_GROUP)?
        .condition(Condition::is_in("userGroupId", groups))
        .eq("requireAuthcFactor", Value::string("Y"))
        .count()?;
    Ok(required > 0)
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

/// True when `code` is the authenticator code for `secret` now, or within the drift that the conf accepts
/// (`login@authenticator-drift-steps`, one period either side unless set to 0).
///
/// A secret that is not base32, or is too short to be a TOTP key, never matches.
pub fn totp_code_valid(secret: &str, code: &str) -> bool {
    let Some(key) = super::totp::key(secret) else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    super::totp::matches(&key, code.trim(), now, super::policy::authenticator_drift_steps())
}

/// The step of the authenticator code `code` for `secret` now (with the drift of [`totp_code_valid`]), when it is after
/// `after`, the last step a code of this factor was taken for (`UserAuthcFactor.lastTotpStep`): a code works once
/// (SEC-WEB-12). `None` when the code is not valid now or its step was already used.
pub fn totp_code_step(secret: &str, code: &str, after: Option<u64>) -> Option<u64> {
    let key = super::totp::key(secret)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    super::totp::matching_step(
        &key,
        code.trim(),
        now,
        super::policy::authenticator_drift_steps(),
        after,
    )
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

/// The stored forms of printed codes (`create#SingleUseAuthcCodes`): argon2id with one random salt for the batch. A
/// printed code lasts a year and has eight digits, so whoever read the table could find it from a fast hash at once.
///
/// # Errors
///
/// Returns an error when the random source or the hash fails.
pub(crate) fn printed_code_hashes(codes: &[String]) -> Result<Vec<String>, Error> {
    super::password::hash_batch(codes)
}

/// The digits of a printed code.
const PRINTED_CODE_DIGITS: usize = 8;

/// The index in `stored` (single-use factors' `factorOption`) of the one `code` is the code of: a sent code's
/// [`single_use_hash`], or a printed code's argon2id hash, which is only made for a code that reads as one.
///
/// # Errors
///
/// Returns an error when the conf names a hash type this port does not have.
pub(crate) fn match_single_use_code(code: &str, stored: &[String]) -> Result<Option<usize>, Error> {
    let fast = single_use_hash(code)?;
    if let Some(index) = stored
        .iter()
        .position(|hash| moqui_lib::codec::constant_time_eq(hash.as_bytes(), fast.as_bytes()))
    {
        return Ok(Some(index));
    }
    if code.len() != PRINTED_CODE_DIGITS || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Ok(None);
    }
    Ok(super::password::batch_match(code, stored))
}

/// The digest of what a sent code belongs to, kept with it (`UserAuthcFactor.attemptHash`): the code is taken only
/// there (OWASP ASVS v5.0.0-6.6.2), so one asked for in another's sign-in and read out to them is no use to them. For a
/// session that proved a password and waits for the code it is that attempt ([`super::pre_authc`]); for a signed-in one,
/// which confirms who it is or verifies a new factor, the session, by its token; for a request signed in by a login key
/// (the Desktop and Mobile apps'), which may have no session, the key; for a call a PASS site makes for its signed-in
/// visitor, whose session is on the site's own server, the visitor's delegation.
///
/// # Errors
///
/// Returns an error when the random source or the hash fails.
pub(crate) fn code_attempt() -> Result<String, Error> {
    let signed_in = super::current_user_id()?.is_some_and(|id| !id.is_empty());
    let waiting = if signed_in { None } else { super::pre_authc::attempt() };
    let belongs_to = match (super::session::login_key_id(), waiting) {
        (Some(key_id), _) => format!("login key {key_id}"),
        (None, Some(attempt)) => format!("attempt {attempt}"),
        (None, None) => match delegation().filter(|_| signed_in) {
            Some(delegation) => format!("delegation {delegation}"),
            None => format!("session {}", super::session::csrf_token()?),
        },
    };
    single_use_hash(&belongs_to)
}

/// The delegation whose visitor the call under way is for (`DelegatedSession.delegatedSessionId`): the PASS authority keeps
/// it in the user context once it checked the credential (mr-mantle `script/PassAuthority.js`), never from a parameter.
fn delegation() -> Option<String> {
    ExecutionContext::with_current(|ec| {
        let context = ec.user_context();
        context.get("passDelegationId").map(moqui_lib::object::to_plain_string)
    })
    .flatten()
    .filter(|id| !id.is_empty())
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
        let matches = |time, drift| super::super::totp::matches(&key, "287082", time, drift);
        assert!(matches(59, 1));
        assert!(matches(59 + 30, 1), "one period of drift is allowed");
        assert!(!matches(59 + 90, 1));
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
/// `attempt` is what [`send_login_code`] answered when it sent the code: each call has its own context, so the attempt a
/// sent code is good in comes with it.
///
/// # Errors
///
/// Returns the login errors (a wrong password, a locked account) and the service errors.
pub fn login_with_code(username: &str, password: &str, code: &str, attempt: Option<&str>) -> Result<CodeLogin, Error> {
    super::login_user(username, password)?;
    if let Some(attempt) = attempt {
        super::pre_authc::resume_attempt(attempt);
    }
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
/// password, then the code of its second factor when it has one. The session keeps its user and its token, and moves to a
/// new id once all of it was right ([`super::session::renew_id`]). A wrong password or code counts as a failed login. A password checked here is remembered for five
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
        super::session::renew_id()?;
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
    super::session::renew_id()?;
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
/// password, which confirms by it, for one without a verified address, and while `login@email-codes` is off.
///
/// # Errors
///
/// Returns a storage error.
fn reauth_email_address(user_id: &str) -> Result<Option<String>, Error> {
    if !super::policy::email_codes() {
        return Ok(None);
    }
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
    if !super::policy::email_codes() {
        return Err(Error::new(
            "Codes by email are turned off here: sign in again through your provider",
        ));
    }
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
    // never longer than ten minutes, whatever login@sent-code-minutes gives a sign-in's code
    let parameters = std::collections::BTreeMap::from([
        ("username".to_string(), Value::string(username)),
        (
            "thruDate".to_string(),
            super::login::stamp_value(now + REAUTH_EMAIL_CODE_MILLIS.min(super::policy::sent_code_minutes() * 60_000)),
        ),
    ]);
    factor_service_with(SEND_ACCOUNT_EMAIL_CODE, &parameters).map(|_| ())
}

/// The factor id a code to the account's own `emailAddress` comes from (`send#AuthcCodeUserAccountEmail`).
const ACCOUNT_EMAIL_FACTOR: &str = "UserAccountEmail";
/// The longest a re-authentication's mailed code is good for: ten minutes.
const REAUTH_EMAIL_CODE_MILLIS: i64 = 10 * 60 * 1000;
const HOUR_MILLIS: i64 = 60 * 60 * 1000;

/// The service that mails a single-use code to an account's `emailAddress` (`UserServices.xml`).
const SEND_ACCOUNT_EMAIL_CODE: &str = "org.moqui.impl.UserServices.send#AuthcCodeUserAccountEmail";

/// Send a code to `factor_id` for a login the password starts here, as `/rest/login` then `sendOtp` do in one
/// session. The answer is the attempt the code is good in, for [`login_with_code`].
///
/// # Errors
///
/// Returns the login errors, an error when the account needs no code, and the service's errors.
pub fn send_login_code(username: &str, password: &str, factor_id: &str) -> Result<String, Error> {
    super::login_user(username, password)?;
    if !super::session::session_attribute_flag(super::AUTHC_FACTOR_REQUIRED) {
        return Err(Error::new("This account needs no authentication code"));
    }
    factor_service(SEND_CODE, &[("factorId", factor_id)])?;
    super::pre_authc::attempt().ok_or_else(|| Error::new("The code was not sent"))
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

#[cfg(test)]
#[path = "factor_tests.rs"]
mod row_tests;
