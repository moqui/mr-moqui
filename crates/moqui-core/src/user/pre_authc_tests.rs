use moqui_lib::object::Value;

use super::*;
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;

/// The account `ada`, whose password is `Secret1!`.
fn ada(facade: &EntityFacade) -> EntityValue {
    let mut row = facade.make_value("moqui.security.UserAccount").unwrap();
    row.set("userId", Value::string("ada"));
    row.set("username", Value::string("ada"));
    row.set(
        "currentPassword",
        Value::string(super::super::hash_password("Secret1!").unwrap()),
    );
    row.set("passwordHashType", Value::string("argon2"));
    row.create(facade).unwrap();
    row
}

/// A sign-in code of `ada`, open for `left` milliseconds, in place of the one before.
fn code(facade: &EntityFacade, id: &str, left: i64) {
    let _authz = login::without_authz();
    let entity = "moqui.security.UserResetPassword";
    let before = facade.find(entity).unwrap().eq("userId", Value::string("ada"));
    before.delete_all().unwrap();
    let now = login::now_millis();
    let mut row = facade.make_value(entity).unwrap();
    row.set("userResetPasswordId", Value::string(id));
    row.set("userId", Value::string("ada"));
    row.set("fromDate", login::stamp_value(now));
    row.set("expireDate", login::stamp_value(now + left));
    row.set("issuedByUserId", Value::string("bob"));
    row.create(facade).unwrap();
}

/// Each step takes the proofs meant for it: a sign-in's password finishes a sign-in or a password change, an old or
/// mailed reset password a password change alone, as a sign-in code does, and a key or provider neither.
#[test]
fn each_step_takes_the_proofs_meant_for_it() {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let account = ada(&facade);
    code(&facade, "CODE", 60_000);
    let takes = |step| pre_authenticated(step).unwrap().map(|waiting| waiting.proof);
    assert_eq!(takes(Step::SignIn), None);
    for (proof, sign_in, change) in [
        (Proof::SignIn, true, true),
        (Proof::Password, false, true),
        (Proof::ResetPassword, false, true),
        (Proof::SignInCode, false, true),
        (Proof::Credential, false, false),
        (Proof::FactorRecovery, false, false),
    ] {
        match proof {
            Proof::SignInCode => keep_password_proof("ada", proof).unwrap(),
            _ => note(&account, proof).unwrap(),
        }
        assert_eq!(takes(Step::SignIn), sign_in.then_some(proof), "{proof:?}");
        assert_eq!(takes(Step::PasswordChange), change.then_some(proof), "{proof:?}");
        assert_eq!(
            session::session_attribute(PRE_AUTHC_USERNAME).as_deref(),
            Some("ada"),
            "the form still names the user"
        );
    }
    session::reset_session();
}

/// A proof holds for its minutes and for the password it was made with; after either the session holds nothing of it.
#[test]
fn a_proof_ends_with_its_time_and_with_the_password() {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let mut account = ada(&facade);
    let age = |millis: i64| {
        let mut marker = session::session_attribute_values().remove(PRE_AUTHC).unwrap();
        marker["at"] = json!(login::now_millis() - millis);
        session::set_session_attribute_json(PRE_AUTHC, Some(marker));
    };
    note(&account, Proof::SignIn).unwrap();
    age(WAIT_MILLIS - 60_000);
    assert!(pre_authenticated(Step::SignIn).unwrap().is_some());
    age(WAIT_MILLIS + 1_000);
    assert!(pre_authenticated(Step::SignIn).unwrap().is_none());
    assert_eq!(session::session_attribute(PRE_AUTHC_USERNAME), None);

    note(&account, Proof::SignIn).unwrap();
    account.set(
        "currentPassword",
        Value::string(super::super::hash_password("Changed2!").unwrap()),
    );
    account.update(&facade).unwrap();
    assert!(pre_authenticated(Step::SignIn).unwrap().is_none());
    assert_eq!(session::session_attribute(PRE_AUTHC_USERNAME), None);
    session::reset_session();
}

/// What waits on a sign-in code ends with that code, though another was made since.
#[test]
fn a_proof_by_a_sign_in_code_ends_with_the_code() {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    ada(&facade);
    let waits = || pre_authenticated(Step::PasswordChange).unwrap().is_some();
    code(&facade, "FIRST", 60_000);
    keep_password_proof("ada", Proof::SignInCode).unwrap();
    assert!(waits());
    code(&facade, "SECOND", 60_000);
    assert!(!waits());
    keep_password_proof("ada", Proof::SignInCode).unwrap();
    assert!(waits());
    code(&facade, "SECOND", -1);
    assert!(!waits());
    session::reset_session();
}

/// The same password hashed again at the conf's cost, as another sign-in of the person does, leaves the proof standing,
/// and so does one of an account that has no password.
#[test]
fn a_proof_stands_over_a_hash_made_again_and_for_an_account_with_no_password() {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let mut account = ada(&facade);
    let old = super::super::password::simple_hash("Secret1!", "salt", "SHA-256", false).unwrap();
    for (name, value) in [
        ("currentPassword", old.as_str()),
        ("passwordSalt", "salt"),
        ("passwordHashType", "SHA-256"),
    ] {
        account.set(name, Value::string(value));
    }
    account.update(&facade).unwrap();
    note(&account, Proof::SignIn).unwrap();
    login::login_user_local("ada", "Secret1!").map(drop).unwrap();
    let now = login::find_user_id(&facade, "ada").unwrap().unwrap();
    assert_eq!(login::text_field(&now, "passwordHashType"), "argon2");
    note(&account, Proof::SignIn).unwrap();
    assert!(pre_authenticated(Step::SignIn).unwrap().is_some());

    for name in ["currentPassword", "passwordSalt", "passwordHashType"] {
        account.set(name, Value::Null);
    }
    account.update(&facade).unwrap();
    note(&account, Proof::Password).unwrap();
    assert!(pre_authenticated(Step::PasswordChange).unwrap().is_some());
    session::reset_session();
}

/// Setting up a new factor is open to a recovery's proof alone, for half an hour, and only a sign-in of that account whose
/// password was right becomes one: with an attempt of its own, and with no code left that could finish the sign-in.
#[test]
fn a_recovery_opens_the_setting_up_of_a_factor_alone() {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let account = ada(&facade);
    assert!(open_enrolment("ada").is_err(), "no password was given");
    note(&account, Proof::Password).unwrap();
    assert!(
        open_enrolment("ada").is_err(),
        "the old password of a change is no sign-in"
    );

    note(&account, Proof::SignIn).unwrap();
    session::set_session_attribute(AUTHC_FACTOR_REQUIRED, Some("true"));
    assert!(open_enrolment("bob").is_err(), "another account");
    assert!(
        pre_authenticated(Step::Enrol).unwrap().is_none(),
        "the password alone sets up nothing"
    );
    let sign_in = attempt().unwrap();
    open_enrolment("ada").unwrap();
    assert!(pre_authenticated(Step::Enrol).unwrap().is_some());
    assert!(pre_authenticated(Step::SignIn).unwrap().is_none());
    assert!(!session::session_attribute_flag(AUTHC_FACTOR_REQUIRED));
    assert_ne!(attempt().unwrap(), sign_in);

    let age = |millis: i64| {
        let mut marker = session::session_attribute_values().remove(PRE_AUTHC).unwrap();
        marker["at"] = json!(login::now_millis() - millis);
        session::set_session_attribute_json(PRE_AUTHC, Some(marker));
    };
    age(ENROL_MILLIS - 60_000);
    assert!(pre_authenticated(Step::Enrol).unwrap().is_some());
    age(ENROL_MILLIS + 1_000);
    assert!(pre_authenticated(Step::Enrol).unwrap().is_none());
    session::reset_session();
}
