//! The sign-in core's one check and its tables (plans/Sealed-Secrets.md §3.6, §4 S7).

use moqui_lib::object::{basic_convert, Value};

use super::*;

const NOW: i64 = 1_800_000_000_000;
const LOCK_MINUTES: i64 = 5;

fn account(fields: &[(&str, Value)]) -> EntityValue {
    let facade = crate::testing::open();
    let mut value = facade.make_value("moqui.security.UserAccount").unwrap();
    value.set("userId", Value::string("U1"));
    for (name, field) in fields {
        value.set(*name, field.clone());
    }
    value
}

fn stamp(millis: i64) -> Value {
    basic_convert(&Value::I64(millis), "Timestamp").value
}

const EVERY: [Credential; 10] = [
    Credential::Password,
    Credential::FactorCode,
    Credential::FactorFinish,
    Credential::Key,
    Credential::AppPassword,
    Credential::SshKey,
    Credential::Sso,
    Credential::SipDevice,
    Credential::Session,
    Credential::Internal,
];

/// A lock window stops the guessable credentials only: every other credential, an open session and a job go on.
#[test]
fn a_lock_window_stops_only_the_guessable_credentials() {
    let locked = account(&[
        ("disabled", Value::string("Y")),
        ("disabledDateTime", stamp(NOW - 60_000)),
    ]);
    for credential in EVERY {
        let admitted = admit(&locked, credential, NOW, LOCK_MINUTES);
        if credential.guessable() {
            assert_eq!(admitted, Err(Refused::Locked), "{credential:?}");
        } else {
            assert_eq!(admitted, Ok(()), "{credential:?}");
        }
    }
    // the window over, a password is taken again
    assert_eq!(
        admit(&locked, Credential::Password, NOW + LOCK_MINUTES * 60_000, LOCK_MINUTES),
        Ok(())
    );
}

/// Disabled for good and past the end date are refused on every path, read one way.
#[test]
fn disabled_for_good_and_ended_accounts_are_refused_on_every_path() {
    let disabled = account(&[("disabled", Value::string("Y"))]);
    let ended = account(&[("terminateDate", stamp(NOW - 1))]);
    for credential in EVERY {
        assert_eq!(
            admit(&disabled, credential, NOW, LOCK_MINUTES),
            Err(Refused::DisabledForGood),
            "{credential:?}"
        );
        assert_eq!(
            admit(&ended, credential, NOW, LOCK_MINUTES),
            Err(Refused::Ended),
            "{credential:?}"
        );
    }
    assert_eq!(admit(&account(&[]), Credential::Password, NOW, LOCK_MINUTES), Ok(()));
}

/// Only a sign-in that proved the password ends a lock and the count.
#[test]
fn only_a_proved_password_clears_a_lock() {
    for credential in EVERY {
        let expected = matches!(
            credential,
            Credential::Password | Credential::FactorCode | Credential::FactorFinish
        );
        assert_eq!(credential.clears_lock(), expected, "{credential:?}");
    }
}

/// The factor table holds today's answers by path (§2.1).
#[test]
fn the_factor_table_holds_each_paths_answer() {
    assert_eq!(factor_rule("login form, /rest/login"), FactorRule::Ask);
    assert_eq!(factor_rule("SSH password"), FactorRule::Refuse);
    assert_eq!(factor_rule("DAV, account password"), FactorRule::Refuse);
    assert_eq!(
        factor_rule("HTTP Basic, authUsername parameters"),
        FactorRule::LeaveSignedOut
    );
    for (path, credential, rule) in FACTOR_RULES {
        if !credential.guessable() {
            assert_eq!(*rule, FactorRule::Skip, "{path}");
        }
    }
    assert_eq!(factor_rule("a path not listed"), FactorRule::Ask);
}

/// A narrow credential holds a sealed permission only when it is its own scope's (§3.6 "Credential scope"): the gateway
/// key and an app password taken for `ai` the gateway's, a terminal key the command line's and the host's; a git token,
/// a tasks key or an app password for SSH, DAV or XMPP none of them.
#[test]
fn a_narrow_credential_holds_only_its_own_scopes_sealed_permissions() {
    assert!(narrow_allows("gateway", "LlmGatewayUse"));
    assert!(narrow_allows("ai", "LlmGatewayUse"));
    assert!(narrow_allows("terminal", "SSH_SHELL"));
    assert!(narrow_allows("terminal", "TERMINAL_HOST"));
    for scope in ["git", "tasks", "ssh", "dav", "xmpp", ""] {
        for permission in ["LlmGatewayUse", "SSH_SHELL", "TERMINAL_HOST", "CONF_EDIT"] {
            assert!(!narrow_allows(scope, permission), "{scope} {permission}");
        }
    }
    assert!(!narrow_allows("gateway", "SSH_SHELL"));
    assert!(!narrow_allows("terminal", "LlmGatewayUse"));
}
