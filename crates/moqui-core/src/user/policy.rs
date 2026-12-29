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

//! Password policy from `user-facade/password`. Missing conf uses the documented fallbacks.

use crate::context::{Error, ExecutionContext};

/// Reject a password that is short, or has fewer digits or other characters than the conf asks (none by default). What
/// is easy to guess although long enough is [`super::screen`]'s.
pub fn password_acceptable(password: &str) -> Result<(), Error> {
    let PasswordRules {
        min_length,
        min_digits,
        min_others,
    } = password_rules();
    let length = i64::try_from(password.chars().count()).unwrap_or(i64::MAX);
    if length < min_length {
        return Err(Error::new(format!("Password shorter than {min_length} characters")));
    }
    let digits = count_matching(password, |ch| ch.is_ascii_digit());
    if digits < min_digits {
        return Err(Error::new(format!(
            "Password needs {min_digits} digit/number characters"
        )));
    }
    let others = count_matching(password, |ch| !ch.is_alphabetic() && !ch.is_ascii_digit());
    if others < min_others {
        return Err(Error::new(format!(
            "Password needs {min_others} other characters (not letter or digit)"
        )));
    }
    Ok(())
}

/// The `user-facade/password` minimums: the length, the digits, and the characters that are neither letter nor digit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PasswordRules {
    pub(crate) min_length: i64,
    pub(crate) min_digits: i64,
    pub(crate) min_others: i64,
}

pub(crate) fn password_rules() -> PasswordRules {
    PasswordRules {
        min_length: conf_number("password", "min-length", 8),
        min_digits: conf_number("password", "min-digits", 0),
        min_others: conf_number("password", "min-others", 0),
    }
}

/// `password/@screen`: unless `false`, a new password is refused when it is common or breached or contains a name of the
/// account or the system ([`super::screen`]).
pub(crate) fn password_screen() -> bool {
    conf_text("password", "screen", "true") != "false"
}

/// `password/@refuse-words`: further words a new password may not contain, comma separated; none by default.
pub(crate) fn password_refuse_words() -> String {
    conf_text("password", "refuse-words", "")
}

/// `password/@refuse-words-service`: the service that answers the organization's names as `words`; none when empty.
pub(crate) fn password_refuse_words_service() -> String {
    conf_text("password", "refuse-words-service", "").trim().to_string()
}

pub(crate) fn history_limit() -> i64 {
    conf_number("password", "history-limit", 5)
}

/// `password/@change-weeks`, 104 as the shipped conf and the XSD give it (SEC-WEB-92: Java's 12 is not used).
pub(crate) fn change_weeks() -> i64 {
    conf_number("password", "change-weeks", 104)
}

pub(crate) fn password_hash_type() -> String {
    conf_text("password", "encrypt-hash-type", "SHA-256")
}

/// What a new argon2id password hash costs: memory in KiB and passes, one lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Argon2Cost {
    pub(crate) memory_kib: u32,
    pub(crate) passes: u32,
}

impl Argon2Cost {
    /// The argon2 crate's defaults (OWASP's minimum), which this build wrote before the cost was a setting: the least
    /// the conf can ask for.
    pub(crate) const MINIMUM: Self = Self {
        memory_kib: 19_456,
        passes: 2,
    };
}

/// `password/@argon2-memory-kib` and `password/@argon2-passes`: 64 MiB and 3 passes, RFC 9106's second recommended
/// cost and the vaults' floor (`moqui_vault::kdf`). A value under [`Argon2Cost::MINIMUM`] is raised to it. A stored
/// hash under this cost is made again at the account's next sign-in (`password::under_cost`).
pub(crate) fn argon2_cost() -> Argon2Cost {
    let at_least = |name: &str, fallback: u32, minimum: u32| {
        u32::try_from(conf_number("password", name, i64::from(fallback)))
            .unwrap_or(fallback)
            .max(minimum)
    };
    Argon2Cost {
        memory_kib: at_least("argon2-memory-kib", 65_536, Argon2Cost::MINIMUM.memory_kib),
        passes: at_least("argon2-passes", 3, Argon2Cost::MINIMUM.passes),
    }
}

pub(crate) fn login_key_hash_type() -> String {
    conf_text("login-key", "encrypt-hash-type", "SHA-256")
}

/// `login-key/@expire-hours`, 144 (six days) as in the Java conf. A fraction is allowed.
pub(crate) fn login_key_expire_hours() -> f64 {
    conf_text_opt("login-key", "expire-hours")
        .and_then(|text| text.parse().ok())
        .unwrap_or(144.0)
}

/// `login-key/@device-expire-hours`, 2160 (90 days): a device's key (`get_device_key`), which a desktop or mobile
/// client keeps instead of the password, so it lasts as an access token does. A fraction is allowed.
pub(crate) fn login_key_device_expire_hours() -> f64 {
    conf_text_opt("login-key", "device-expire-hours")
        .and_then(|text| text.parse().ok())
        .unwrap_or(2160.0)
}

/// How long an emailed reset password stays usable, `password/@email-expire-hours`.
pub(crate) fn email_expire_hours() -> i64 {
    conf_number("password", "email-expire-hours", 48)
}

/// `password/@email-require-change`: a reset sets `requirePasswordChange`.
pub(crate) fn email_require_change() -> bool {
    conf_text("password", "email-require-change", "false") == "true"
}

/// `password/@admin-reset-only`: an administrator chooses no password for another account, only has one mailed.
pub(crate) fn admin_reset_only() -> bool {
    conf_text("password", "admin-reset-only", "false") == "true"
}

pub(crate) fn max_failures() -> i64 {
    conf_number("login", "max-failures", 3)
}

/// `login/@disable-minutes`, 5 as the shipped conf and the XSD give it.
pub(crate) fn disable_minutes() -> i64 {
    conf_number("login", "disable-minutes", 5)
}

/// The longest a sent code is good for (OWASP ASVS v5.0.0-6.5.5).
const SENT_CODE_MINUTES: i64 = 10;

/// `login/@sent-code-minutes` (10): how long a code sent by email or text message is good for, ten minutes at most.
pub(crate) fn sent_code_minutes() -> i64 {
    asked_code_minutes().clamp(1, SENT_CODE_MINUTES)
}

fn asked_code_minutes() -> i64 {
    conf_number("login", "sent-code-minutes", SENT_CODE_MINUTES)
}

/// At startup, tell the operator of a sign-in setting that is not used as it is set: `login/@sent-code-minutes` over
/// [`SENT_CODE_MINUTES`].
pub fn log_sign_in_settings(factory: &std::sync::Arc<crate::context::ExecutionContextFactory>) {
    let ctx = factory.new_context();
    let _entered = ctx.enter();
    let asked = asked_code_minutes();
    if asked > SENT_CODE_MINUTES {
        tracing::warn!(
            "user-facade/login@sent-code-minutes is {asked}: a sent code is good for {SENT_CODE_MINUTES} minutes at most, \
             so it is used as {SENT_CODE_MINUTES}"
        );
    }
}

/// `login/@sent-codes-per-hour` (10): the codes an account may have sent in an hour, to all its addresses and phones,
/// whoever asks (`send#ExternalAuthcCode`).
pub(crate) fn sent_codes_per_hour() -> i64 {
    conf_number("login", "sent-codes-per-hour", 10).max(1)
}

/// `login/@authenticator-drift-steps` (1): how many steps of 30 seconds before and after the present one an
/// authenticator app's code may be of. 0 takes the present step's only, so a code is good for 30 seconds at most (OWASP
/// ASVS v5.0.0-6.5.5) and a phone whose clock is off cannot sign in. Over 1 counts as 1.
pub(crate) fn authenticator_drift_steps() -> u64 {
    u64::try_from(conf_number("login", "authenticator-drift-steps", 1).clamp(0, 1)).unwrap_or(1)
}

/// `login/@phone-codes`: unless `false`, a text message to a phone may be a second factor.
pub(crate) fn phone_codes() -> bool {
    conf_text("login", "phone-codes", "true") != "false"
}

/// `login/@email-codes`: unless `false`, a code sent by email may be a second factor, or confirm an account that has no
/// password (OWASP ASVS v5.0.0-6.3.6).
pub(crate) fn email_codes() -> bool {
    conf_text("login", "email-codes", "true") != "false"
}

/// `login/@reauth-email-codes-per-hour` (5): the re-authentication codes mailed to an account's address in an hour.
pub(crate) fn reauth_email_codes_per_hour() -> i64 {
    conf_number("login", "reauth-email-codes-per-hour", 5).max(0)
}

/// `login/@history-store`: unless `false`, each login leaves a `UserLoginHistory` row.
pub(crate) fn login_history_store() -> bool {
    conf_text("login", "history-store", "true") != "false"
}

/// `login/@sso-linked-service`: the service told of each SSO sign-in that links or confirms an account's provider id
/// (`org.moqui.sso.AuthServices.handle#Callback`); none when empty.
pub(crate) fn sso_linked_service() -> String {
    conf_text("login", "sso-linked-service", "").trim().to_string()
}

fn count_matching(password: &str, pred: impl Fn(char) -> bool) -> i64 {
    i64::try_from(password.chars().filter(|ch| pred(*ch)).count()).unwrap_or(i64::MAX)
}

fn conf_number(child: &str, name: &str, fallback: i64) -> i64 {
    conf_text_opt(child, name)
        .and_then(|text| text.parse().ok())
        .unwrap_or(fallback)
}

fn conf_text(child: &str, name: &str, fallback: &str) -> String {
    conf_text_opt(child, name).unwrap_or_else(|| fallback.to_string())
}

fn conf_text_opt(child: &str, name: &str) -> Option<String> {
    ExecutionContext::with_current(|ctx| ctx.factory().user_facade_attr(child, name)).flatten()
}

#[cfg(test)]
mod tests {
    use super::password_acceptable;

    /// The value `MoquiDefaultConf.xml` gives `attr` on the `user-facade` element `child`.
    fn shipped(conf: &str, child: &str, attr: &str) -> String {
        let at = conf
            .find(&format!("<{child} "))
            .unwrap_or_else(|| panic!("no <{child}> in the conf"));
        let element = &conf[at..at + conf[at..].find('>').unwrap()];
        let start = element
            .find(&format!(" {attr}=\""))
            .unwrap_or_else(|| panic!("no {child}@{attr}"))
            + attr.len()
            + 3;
        element[start..start + element[start..].find('"').unwrap()].to_string()
    }

    /// ASVS v5.0.0-6.5.5: a sent code lasts at most ten minutes, whatever the conf says.
    #[test]
    fn a_sent_code_never_lasts_longer_than_ten_minutes() {
        for (set, minutes) in [("3", 3), ("10", 10), ("60", 10), ("0", 1), ("-5", 1)] {
            let ctx = crate::context::ExecutionContextFactory::test_context_with_conf(&format!(
                "<moqui-conf><user-facade><login sent-code-minutes=\"{set}\"/></user-facade></moqui-conf>"
            ));
            let _entered = ctx.enter();
            assert_eq!(super::sent_code_minutes(), minutes, "{set}");
        }
    }

    /// ASVS v5.0.0-6.5.5: with the drift at 0 an authenticator's code is taken in its own 30 seconds only.
    #[test]
    fn an_authenticator_code_is_taken_with_the_drift_the_conf_accepts() {
        let key = b"12345678901234567890";
        for (set, before_and_after) in [("0", false), ("1", true), ("9", true)] {
            let ctx = crate::context::ExecutionContextFactory::test_context_with_conf(&format!(
                "<moqui-conf><user-facade><login authenticator-drift-steps=\"{set}\"/></user-facade></moqui-conf>"
            ));
            let _entered = ctx.enter();
            let taken = |time| super::super::totp::matches(key, "287082", time, super::authenticator_drift_steps());
            assert!(taken(59) && taken(30), "{set}: its own step");
            assert_eq!((taken(29), taken(60)), (before_and_after, before_and_after), "{set}");
            assert!(!taken(120), "{set}: never two steps after");
        }
    }

    /// Each fallback the code uses when an attribute is missing (no execution context, here) is the default the
    /// shipped conf writes, so a missing attribute never means another policy: `change-weeks` was 12 in the code and the
    /// XSD and 104 in the conf (SEC-WEB-92).
    #[test]
    fn the_policy_fallbacks_are_the_shipped_conf_defaults() {
        let conf = include_str!("../../../../runtime/components/base/framework/conf/MoquiDefaultConf.xml");
        let xsd = include_str!("../../../../runtime/components/base/framework/xsd/mr-moqui-conf.xsd");
        let rules = super::password_rules();
        let numbers = [
            ("password", "min-length", rules.min_length),
            ("password", "min-digits", rules.min_digits),
            ("password", "min-others", rules.min_others),
            ("password", "history-limit", super::history_limit()),
            ("password", "change-weeks", super::change_weeks()),
            ("password", "email-expire-hours", super::email_expire_hours()),
            (
                "password",
                "argon2-memory-kib",
                i64::from(super::argon2_cost().memory_kib),
            ),
            ("password", "argon2-passes", i64::from(super::argon2_cost().passes)),
            ("login", "max-failures", super::max_failures()),
            ("login", "disable-minutes", super::disable_minutes()),
            ("login", "sent-code-minutes", super::sent_code_minutes()),
            ("login", "sent-codes-per-hour", super::sent_codes_per_hour()),
            (
                "login",
                "authenticator-drift-steps",
                i64::try_from(super::authenticator_drift_steps()).unwrap(),
            ),
            (
                "login",
                "reauth-email-codes-per-hour",
                super::reauth_email_codes_per_hour(),
            ),
        ];
        for (child, attr, fallback) in numbers {
            assert_eq!(shipped(conf, child, attr), fallback.to_string(), "{child}@{attr}");
            let declared = format!("name=\"{attr}\" type=");
            if let Some(at) = xsd.find(&declared) {
                let line = &xsd[at..at + xsd[at..].find('>').unwrap()];
                assert!(
                    line.contains(&format!("default=\"{fallback}\"")),
                    "the XSD default of {child}@{attr}: {line}"
                );
            }
        }
        assert_eq!(
            shipped(conf, "password", "encrypt-hash-type"),
            super::password_hash_type()
        );
        assert_eq!(
            shipped(conf, "login-key", "encrypt-hash-type"),
            super::login_key_hash_type()
        );
        assert_eq!(
            shipped(conf, "login-key", "expire-hours"),
            super::login_key_expire_hours().to_string()
        );
        assert_eq!(
            shipped(conf, "login-key", "device-expire-hours"),
            super::login_key_device_expire_hours().to_string()
        );
        assert_eq!(
            shipped(conf, "password", "email-require-change"),
            super::email_require_change().to_string()
        );
        assert_eq!(
            shipped(conf, "password", "admin-reset-only"),
            super::admin_reset_only().to_string()
        );
        assert_eq!(
            shipped(conf, "login", "history-store"),
            super::login_history_store().to_string()
        );
        assert_eq!(shipped(conf, "login", "phone-codes"), super::phone_codes().to_string());
        assert_eq!(shipped(conf, "login", "email-codes"), super::email_codes().to_string());
        assert_eq!(
            shipped(conf, "password", "screen"),
            super::password_screen().to_string()
        );
        assert_eq!(
            shipped(conf, "password", "refuse-words"),
            super::password_refuse_words()
        );
    }

    /// ASVS v5.0.0-6.2.1 and 6.2.5: by default only the length is asked, of any characters.
    #[test]
    fn password_acceptable_asks_a_length_and_no_kind_of_character() {
        let short = password_acceptable("secret").unwrap_err();
        assert!(short.to_string().contains("shorter"), "{short}");
        password_acceptable("onlysmallletters").unwrap();
        password_acceptable("Secret1!").unwrap();
        password_acceptable("<<<<>>>>").unwrap();
    }
}
