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

use super::login::{entity_facade, now_millis};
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
    /// A code sent to the account's own email address (`UserAccountEmail`) is taken too.
    pub(crate) account_email: bool,
    /// The factors past an end date that nobody gave them, asked for or not: the account pages list them, to be removed.
    pub(crate) lapsed_ids: Vec<String>,
    /// The account had a factor that nobody ever confirmed, and there is no other way to ask for one.
    unconfirmed_alone: bool,
}

/// How a factor counts at a sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// In date: it is asked for, and no other than the ones that stand.
    Stands,
    /// Its owner once confirmed it and nobody ended it, but it cannot be relied on: past its end date, or a phone while
    /// `login@phone-codes` is off. With none that stands the account still needs a second factor: this one, where
    /// `offered`, or a code by email.
    Held { offered: bool },
    /// Nobody showed that its codes reach the owner: with none better, a code by email.
    Unconfirmed,
    /// Ended by somebody, or used.
    Ended,
}

/// The rule for the second factor of an account, the only one: the login ([`second_factor_required`]), what it offers
/// (`get#UserAuthcFactorInfo`), what a code is compared with (`compare#UserAuthcFactorCode`) and what a page lists all
/// ask here.
///
/// - A factor that stands is asked for, and then nothing else: one that lapsed may be on a phone since given away.
/// - With none, one that only lapsed is asked for again, and beside it a code to the account's email address is taken, so
///   whoever lost the device since is not locked out. An account with no address needs the factor; an administrator
///   ends it.
/// - With only an unconfirmed one (a phone never verified, a factor that lapsed before it was) a code to the account's
///   address is asked for; an account with no address signs in by its password alone, as before, and that is logged.
/// - A group with `requireAuthcFactor` asks for one in any case, by email when the account has none.
///
/// # Errors
///
/// Returns an error when the factor, account or group rows cannot be read.
pub(crate) fn sign_in_factors(user_id: &str) -> Result<SignInFactors, Error> {
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let facade = entity_facade()?;
    let now = now_millis();
    let rows = facade
        .find(AUTHC_FACTOR)?
        .eq("userId", Value::string(user_id))
        .order_by("factorTypeEnumId", false)
        .order_by("fromDate", false)
        .use_cache(false)
        .list()?;
    // a code that was sent is a step of a sign-in, not a factor
    let rows: Vec<_> = rows
        .into_values()
        .into_iter()
        .filter(|row| text(row, "fromFactorId").is_empty() && millis(row, "fromDate").is_none_or(|from| from <= now))
        .collect();
    let last_printed = rows
        .iter()
        .filter(|row| text(row, "factorTypeEnumId") == SINGLE_USE)
        .filter_map(|row| millis(row, "fromDate"))
        .max();
    let phones = super::policy::phone_codes();
    let standing: Vec<_> = rows
        .iter()
        .map(|row| (text(row, "factorId"), standing_of(row, now, phones, last_printed)))
        .collect();
    let ids = |of: &dyn Fn(Standing) -> bool| -> Vec<String> {
        standing
            .iter()
            .filter(|(_, standing)| of(*standing))
            .map(|(factor_id, _)| factor_id.clone())
            .collect()
    };
    let mut factors = SignInFactors {
        lapsed_ids: rows
            .iter()
            .zip(&standing)
            .filter(|(row, (_, standing))| *standing != Standing::Ended && past_end(row, now))
            .map(|(_, (factor_id, _))| factor_id.clone())
            .collect(),
        factor_ids: ids(&|standing| standing == Standing::Stands),
        ..SignInFactors::default()
    };
    if !factors.factor_ids.is_empty() {
        factors.required = true;
        return Ok(factors);
    }
    factors.account_email = facade
        .find("moqui.security.UserAccount")?
        .eq("userId", Value::string(user_id))
        .one()?
        .is_some_and(|account| !text(&account, "emailAddress").is_empty());
    if standing
        .iter()
        .any(|(_, standing)| matches!(standing, Standing::Held { .. }))
    {
        factors.required = true;
        factors.factor_ids = ids(&|standing| standing == Standing::Held { offered: true });
        return Ok(factors);
    }
    let unconfirmed = standing.iter().any(|(_, standing)| *standing == Standing::Unconfirmed);
    factors.required = (unconfirmed && factors.account_email) || group_requires_factor(&facade, user_id)?;
    factors.unconfirmed_alone = unconfirmed && !factors.required;
    Ok(factors)
}

const SINGLE_USE: &str = "UafSingleUse";
/// The span the services and the account pages once gave a new factor, without anybody asking for an end: 365 days, give
/// or take one.
const DEFAULT_SPAN_MILLIS: i64 = 365 * DAY_MILLIS;
const DAY_MILLIS: i64 = 24 * HOUR_MILLIS;
/// A factor removed by hand has its end date and its row written together, a transaction's length apart at most.
const REMOVED_WITHIN_MILLIS: i64 = 60_000;

fn text(row: &crate::entity::EntityValue, name: &str) -> String {
    row.get(name)
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default()
}

fn millis(row: &crate::entity::EntityValue, name: &str) -> Option<i64> {
    row.get(name).and_then(super::login::value_millis)
}

fn past_end(row: &crate::entity::EntityValue, now: i64) -> bool {
    millis(row, "thruDate").is_some_and(|thru| thru <= now)
}

/// The [`Standing`] of a factor's row; `last_printed` is when the account's newest printed codes were made.
///
/// Rows do not say who ended them. One lapsed when its end is the year that `create#UserAuthcFactorTotp` and the account
/// pages used to give every factor with no word to its owner, and was not written at that end: a removal
/// (`invalidate#UserAuthcFactorEntry`, an administrator's) and the use of a printed code write the end date as they
/// happen. Every other end was somebody's, one given for a later day included, and never returns. Two cases read wrong:
/// a year that somebody did choose reads as lapsed, which asks for a factor too many, and an authenticator used in the
/// last minute of its year, with no sign-in since, reads as removed.
fn standing_of(row: &crate::entity::EntityValue, now: i64, phones: bool, last_printed: Option<i64>) -> Standing {
    let kind = text(row, "factorTypeEnumId");
    let (phone, printed) = (kind == "UafSms", kind == SINGLE_USE);
    let unverified = text(row, "needsValidation") == "Y";
    if let Some(thru) = millis(row, "thruDate").filter(|thru| *thru <= now) {
        let from = millis(row, "fromDate");
        let nobodys = from.is_some_and(|from| (thru - from - DEFAULT_SPAN_MILLIS).abs() <= DAY_MILLIS)
            && millis(row, "lastUpdatedStamp").is_none_or(|at| (at - thru).abs() > REMOVED_WITHIN_MILLIS);
        // printed codes are replaced by the ones printed after them
        if !nobodys || (printed && from < last_printed) {
            // An account whose printed codes are all used comes here, and its password alone signs in then. To ask it for
            // a code by email, this line is the place: `if printed { return Standing::Unconfirmed; }` (rows do not tell
            // a used code from one removed).
            return Standing::Ended;
        }
    }
    let lapsed = past_end(row, now);
    match (unverified && (phone || lapsed), lapsed || (phone && !phones)) {
        (true, _) => Standing::Unconfirmed,
        (false, true) => Standing::Held {
            offered: !phone || phones,
        },
        (false, false) => Standing::Stands,
    }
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

/// Whether the sign-in takes the codes of `factor_id` although it is past its end date ([`sign_in_factors`]).
pub(super) fn lapsed_and_offered(user_id: &str, factor_id: &str) -> Result<bool, Error> {
    let factors = sign_in_factors(user_id)?;
    let has = |ids: &[String]| ids.iter().any(|id| id == factor_id);
    Ok(has(&factors.lapsed_ids) && has(&factors.factor_ids))
}

/// A code of a lapsed factor was right, so its owner still has it: its end date is taken off, and the account's owner is
/// told (`notify#LapsedFactorUsed`, once the transaction commits), as they may have given the device away.
pub(super) fn keep_lapsed(
    facade: &crate::entity::EntityFacade,
    tx: &crate::transaction::TransactionManager,
    factor_id: &str,
) -> Result<(), Error> {
    let Some(row) = facade
        .find(AUTHC_FACTOR)?
        .eq("factorId", Value::string(factor_id))
        .use_cache(false)
        .one()?
    else {
        return Ok(());
    };
    let as_read = Condition::and(vec![
        Condition::equals("factorId", Value::string(factor_id)),
        Condition::equals("thruDate", row.get("thruDate").cloned().unwrap_or(Value::Null)),
    ]);
    if !super::login::update_factor(facade, tx, "thruDate", Value::Null, &as_read)? {
        return Ok(());
    }
    let user_id = text(&row, "userId");
    tracing::warn!(
        "The second factor {factor_id} of user {user_id} was used past its end date and is kept: remove it to end it"
    );
    let notice = std::collections::BTreeMap::from([
        ("userId".to_string(), Value::String(user_id)),
        (
            "factorTypeEnumId".to_string(),
            Value::String(text(&row, "factorTypeEnumId")),
        ),
    ]);
    if let Err(err) = crate::service::register_on_end(LAPSED_NOTICE, &notice, true) {
        tracing::error!(error = %err, "The owner could not be told that the second factor {factor_id} was kept");
    }
    Ok(())
}

const LAPSED_NOTICE: &str = "org.moqui.admin.IdentityServices.notify#LapsedFactorUsed";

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
/// [`single_use_hash`] (a printed one's too, made before they were argon2id), or a printed code's argon2id hash, which is
/// only made for a code that reads as one.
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
/// (the Desktop and Mobile apps'), which may have no session, the key.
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
        (None, None) => format!("session {}", super::session::csrf_token()?),
    };
    single_use_hash(&belongs_to)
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
