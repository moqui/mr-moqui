//! Canonical usernames (plans/archive/Sealed-Secrets.md §3.6, §4 S7): the form, the lookup by it, the refusal of a name
//! another account has, and accounts loaded before the form was kept.

use moqui_lib::object::{to_plain_string, Value};

use super::*;
use crate::context::ExecutionContextFactory;

fn open() -> (crate::context::ExecutionContext, EntityFacade) {
    crate::user::session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

/// An account as data from before the rule writes it: a username and no canonical form.
fn account(facade: &EntityFacade, user_id: &str, username: &str) {
    let mut value = facade.make_value(USER_ACCOUNT).unwrap();
    value.set("userId", Value::string(user_id));
    value.set("username", Value::string(username));
    value.create(facade).unwrap();
}

fn form_of(facade: &EntityFacade, user_id: &str) -> String {
    facade
        .find(USER_ACCOUNT)
        .unwrap()
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .one()
        .unwrap()
        .and_then(|row| row.get(CANONICAL).map(to_plain_string))
        .unwrap_or_default()
}

fn found(facade: &EntityFacade, username: &str) -> Option<String> {
    find_account(facade, username, false)
        .unwrap()
        .map(|row| to_plain_string(row.get("userId").unwrap()))
}

#[test]
fn the_canonical_form_is_nfkc_trimmed_and_case_folded() {
    assert_eq!(canonical_username(" Bob "), "bob");
    // full-width letters and a ligature are their compatibility forms
    assert_eq!(canonical_username("ＢＯＢ"), "bob");
    assert_eq!(canonical_username("ﬁona"), "fiona");
    assert_eq!(canonical_username("ÅSA"), canonical_username("a\u{30a}sa"));
    assert!(same_username("Ada.Lovelace", " ada.lovelace"));
    assert!(!same_username("ada", "adam"));
    assert_eq!(canonical_username("   "), "");
}

#[test]
fn a_sign_in_finds_the_account_by_its_canonical_form() {
    let (_ctx, facade) = open();
    let _entered = _ctx.enter();
    account(&facade, "U_ADA", "Ada");
    // found by its exact name before it has a form, which that sign-in gives it
    assert_eq!(found(&facade, "Ada").as_deref(), Some("U_ADA"));
    assert_eq!(form_of(&facade, "U_ADA"), "ada");
    // then by any spelling of the form, as every sign-in path looks it up
    assert_eq!(found(&facade, " ADA ").as_deref(), Some("U_ADA"));
    assert_eq!(found(&facade, "ＡＤＡ").as_deref(), Some("U_ADA"));
    assert_eq!(found(&facade, "adam"), None);
}

#[test]
fn a_name_whose_form_another_account_has_is_refused() {
    let (_ctx, facade) = open();
    let _entered = _ctx.enter();
    account(&facade, "U_BOB", "bob");
    assert_eq!(fill(&facade).filled, 1);
    let refused = claim(&facade, "", "BOB").unwrap_err();
    assert!(refused.message().contains("taken"), "{}", refused.message());
    assert!(claim(&facade, "U_OTHER", "ｂｏｂ").is_err());
    // the account's own name, in any case, is its own
    assert_eq!(claim(&facade, "U_BOB", "Bob").unwrap().as_deref(), Some("bob"));
    assert_eq!(claim(&facade, "", "bobby").unwrap().as_deref(), Some("bobby"));
}

#[test]
fn accounts_whose_names_collide_keep_no_form_and_each_signs_in_by_its_exact_name() {
    let (_ctx, facade) = open();
    let _entered = _ctx.enter();
    // loaded before the form was kept: two names of one form, and one of its own
    account(&facade, "U_CARL_1", "carl");
    account(&facade, "U_CARL_2", "Carl");
    account(&facade, "U_DEE", "Dee");
    let report = fill(&facade);
    assert_eq!((report.filled, report.colliding, report.failed), (1, 2, 0));
    assert_eq!(form_of(&facade, "U_CARL_1"), "");
    assert_eq!(form_of(&facade, "U_CARL_2"), "");
    assert_eq!(form_of(&facade, "U_DEE"), "dee");

    // the old exact lookup serves them, and no third spelling is either account
    assert_eq!(found(&facade, "carl").as_deref(), Some("U_CARL_1"));
    assert_eq!(found(&facade, "Carl").as_deref(), Some("U_CARL_2"));
    assert_eq!(found(&facade, "CARL"), None);
    assert_eq!(
        form_of(&facade, "U_CARL_1"),
        "",
        "a sign-in does not give a colliding account the form"
    );
    let groups = collisions(&facade).unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups["carl"].len(), 2);
    // a new account of the form is refused while they collide
    assert!(claim(&facade, "", "CARL").is_err());

    // once all but one are renamed, the one left gets the form
    let mut renamed = facade.make_value(USER_ACCOUNT).unwrap();
    renamed.set("userId", Value::string("U_CARL_2"));
    renamed.set("username", Value::string("carl.two"));
    renamed.update(&facade).unwrap();
    assert!(collisions(&facade).unwrap().is_empty());
    assert_eq!(fill(&facade).filled, 2);
    assert_eq!(found(&facade, "CARL").as_deref(), Some("U_CARL_1"));
    assert_eq!(found(&facade, "Carl.Two").as_deref(), Some("U_CARL_2"));
}

/// An account of a colliding name that gives its own name again (a form that sends every field) is not refused, and
/// keeps no form: the rule leaves it as it is, so the account can still be updated and sign in by its exact name.
#[test]
fn a_colliding_account_given_its_own_name_again_keeps_no_form() {
    let (_ctx, facade) = open();
    let _entered = _ctx.enter();
    account(&facade, "U_EVE_1", "eve");
    account(&facade, "U_EVE_2", "Eve");
    assert_eq!(fill(&facade).colliding, 2);
    assert_eq!(claim(&facade, "U_EVE_1", "eve").unwrap(), None);
    assert_eq!(claim(&facade, "U_EVE_2", "Eve").unwrap(), None);
    // another spelling of the form is still a claim, refused while they collide
    assert!(claim(&facade, "U_EVE_1", "EVE").is_err());
}

/// A sign-in inside a fenced (read-only) render finds the account by its exact name and writes nothing: the form
/// waits for a sign-in that may write.
#[test]
fn a_fenced_sign_in_finds_the_account_and_gives_it_no_form() {
    let (_ctx, facade) = open();
    let _entered = _ctx.enter();
    account(&facade, "U_FAY", "Fay");
    {
        let fence = crate::entity::fence::enter("a fenced render");
        assert_eq!(found(&facade, "Fay").as_deref(), Some("U_FAY"));
        assert!(fence.violations().is_empty(), "no write is tried");
    }
    assert_eq!(form_of(&facade, "U_FAY"), "");
    assert_eq!(found(&facade, "Fay").as_deref(), Some("U_FAY"));
    assert_eq!(form_of(&facade, "U_FAY"), "fay");
}

/// A write of the form alone takes only the username's own form or none, so no account is found by another's name.
#[test]
fn a_form_given_alone_must_be_the_usernames() {
    assert!(assert_form_of("Ada", "ada").is_ok());
    assert!(assert_form_of("Ada", "").is_ok());
    let refused = assert_form_of("mallory", "admin").unwrap_err();
    assert!(refused.message().contains("canonicalUsername"), "{refused}");
}

/// A username beginning with + is a phone number's XMPP address (plans/archive/JMP-Chat.md D-J3): a new or changed one is
/// refused, and an account loaded with one keeps its own name.
#[test]
fn a_username_beginning_with_plus_is_refused_but_an_existing_one_is_kept() {
    let (_ctx, facade) = open();
    let _entered = _ctx.enter();
    let refused = claim(&facade, "", "+15550100001").unwrap_err();
    assert!(refused.message().contains("begins with +"), "{}", refused.message());
    assert!(claim(&facade, "U_EVE", " +eve").is_err(), "trimmed first");
    assert_eq!(
        claim(&facade, "", "eve+1").unwrap().as_deref(),
        Some("eve+1"),
        "a + elsewhere is a name's"
    );
    account(&facade, "U_PLUS", "+15550100002");
    assert!(claim(&facade, "U_PLUS", "+15550100002").is_ok(), "its own name");
    assert!(claim(&facade, "U_PLUS", "+15550100003").is_err(), "not another of them");
}

/// A new or changed username is one its reader sees whole; the joiner that a language writes between two letters is a
/// name's. An account loaded with another keeps its own name, signs in by it, and is listed for an administrator.
#[test]
fn a_new_username_has_no_hidden_characters_and_an_existing_one_is_listed() {
    let (_ctx, facade) = open();
    let _entered = _ctx.enter();
    account(&facade, "U_GUS", "gu\u{200b}s");
    account(&facade, "U_HAL", "hal");
    let refused = claim(&facade, "", "ivy\u{200b}").unwrap_err();
    assert!(refused.message().contains("<U+200B>"), "{}", refused.message());
    let persian = "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}";
    for name in ["ivy", "ivy lane", " ivy\n", "Ren\u{e9}", "\u{738b}\u{82b3}", persian] {
        assert!(claim(&facade, "", name).unwrap().is_some(), "{name}");
    }
    assert!(claim(&facade, "U_GUS", "gu\u{200b}s").is_ok(), "its own name");
    assert_eq!(found(&facade, "gu\u{200b}s").as_deref(), Some("U_GUS"));
    let listed = || hidden_usernames(&facade).unwrap();
    assert_eq!(listed(), [("U_GUS".to_string(), "gu\u{200b}s".to_string())]);
    let mut gus = facade.make_value(USER_ACCOUNT).unwrap();
    gus.set("userId", Value::string("U_GUS"));
    gus.set("username", Value::string("gus"));
    gus.update(&facade).unwrap();
    assert!(listed().is_empty(), "renamed");
}
