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

/// Each step takes the proofs meant for it: a sign-in's password finishes a sign-in or a password change, an old or
/// mailed reset password a password change alone, and a key or provider neither.
#[test]
fn each_step_takes_the_proofs_meant_for_it() {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let account = ada(&facade);
    let takes = |step| pre_authenticated(step).unwrap().map(|waiting| waiting.proof);
    assert_eq!(takes(Step::SignIn), None);
    for (proof, sign_in, change) in [
        (Proof::SignIn, true, true),
        (Proof::Password, false, true),
        (Proof::ResetPassword, false, true),
        (Proof::Credential, false, false),
    ] {
        note(&account, proof).unwrap();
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
