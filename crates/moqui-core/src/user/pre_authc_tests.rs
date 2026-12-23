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

fn stored(account: &EntityValue) -> String {
    login::text_field(account, "currentPassword")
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
        note(&account, &stored(&account), proof).unwrap();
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
    note(&account, &stored(&account), Proof::SignIn).unwrap();
    age(WAIT_MILLIS - 60_000);
    assert!(pre_authenticated(Step::SignIn).unwrap().is_some());
    age(WAIT_MILLIS + 1_000);
    assert!(pre_authenticated(Step::SignIn).unwrap().is_none());
    assert_eq!(session::session_attribute(PRE_AUTHC_USERNAME), None);

    note(&account, &stored(&account), Proof::SignIn).unwrap();
    account.set(
        "currentPassword",
        Value::string(super::super::hash_password("Changed2!").unwrap()),
    );
    account.update(&facade).unwrap();
    assert!(pre_authenticated(Step::SignIn).unwrap().is_none());
    assert_eq!(session::session_attribute(PRE_AUTHC_USERNAME), None);
    session::reset_session();
}
