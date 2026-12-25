//! The sign-in core's one check and its tables (plans/archive/Sealed-Secrets.md §3.6, §4 S7).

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
    assert!(narrow_allows("ai,gateway", "LlmGatewayUse"), "what both hold");
    assert!(!narrow_allows("ai,terminal", "LlmGatewayUse"));
    assert!(!narrow_allows("terminal", "LlmGatewayUse"));
}

/// Each password path's answer to a waiting second factor comes from its row of the table: the login form and the
/// dialogs ask, SSH, Git and DAV refuse, Basic leaves the request signed out; with no factor waiting each signs in.
#[test]
fn each_password_path_answers_a_waiting_factor_from_its_row() {
    let expected = [
        (path::LOGIN_FORM, AfterPassword::AskCode),
        (path::SSH_DIALOG, AfterPassword::AskCode),
        (path::PASS_ACCOUNT, AfterPassword::AskCode),
        (path::SSH_PASSWORD, AfterPassword::Refused),
        (path::GIT_PASSWORD, AfterPassword::Refused),
        (path::DAV_PASSWORD, AfterPassword::Refused),
        (path::HTTP_BASIC, AfterPassword::SignedOut),
    ];
    for (name, answer) in expected {
        assert!(FACTOR_RULES.iter().any(|(row, _, _)| *row == name), "{name} has no row");
        assert_eq!(after_password(name, true), answer, "{name}");
        assert_eq!(after_password(name, false), AfterPassword::SignedIn, "{name}");
    }
    // a password path never skips a waiting factor, even under a row that skips
    assert_eq!(after_password(path::APP_PASSWORDS, true), AfterPassword::Refused);
}

/// Every password path of the table is read by a path's code by its name, so no path decides its answer apart from
/// the table: each `path::` name of a password row is used outside this module.
#[test]
fn every_password_path_of_the_table_is_read_by_its_code() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut sources = String::new();
    for dir in ["moqui-core/src", "moqui-host/src", "moqui-git/src", "moqui-dav/src"] {
        collect(&root.join(dir), &mut sources);
    }
    for (name, constant) in [
        ("LOGIN_FORM", path::LOGIN_FORM),
        ("SSH_DIALOG", path::SSH_DIALOG),
        ("SSH_PASSWORD", path::SSH_PASSWORD),
        ("GIT_PASSWORD", path::GIT_PASSWORD),
        ("DAV_PASSWORD", path::DAV_PASSWORD),
        ("HTTP_BASIC", path::HTTP_BASIC),
    ] {
        assert!(
            sources.contains(&format!("path::{name}")),
            "no path reads its row {constant:?} by name"
        );
    }
}

fn collect(dir: &std::path::Path, out: &mut String) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.path();
        if file.is_dir() {
            collect(&file, out);
        } else if file.extension().is_some_and(|ext| ext == "rs")
            && !file.ends_with("signin_core.rs")
            && !file.to_string_lossy().ends_with("_tests.rs")
        {
            out.push_str(&std::fs::read_to_string(&file).unwrap_or_default());
        }
    }
}
