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

use moqui_lib::object::{basic_convert, Value};

use super::*;
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;
use crate::user::{now_millis, session};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn open_ctx() -> (ExecutionContext, EntityFacade) {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

/// A factor set up ten days ago with no end, or with one `thru_days` from now.
fn factor(facade: &EntityFacade, user_id: &str, factor_id: &str, kind: &str, thru_days: Option<i64>) {
    let at = |day: i64| basic_convert(&Value::I64(now_millis() + day * DAY), "Timestamp").value;
    let mut row = facade.make_value(AUTHC_FACTOR).unwrap();
    row.set("factorId", Value::string(factor_id));
    row.set("userId", Value::string(user_id));
    row.set("factorTypeEnumId", Value::string(kind));
    row.set("needsValidation", Value::string("N"));
    row.set("fromDate", at(-10));
    row.set("thruDate", thru_days.map_or(Value::Null, at));
    row.create(facade).unwrap();
}

fn set_factor(facade: &EntityFacade, factor_id: &str, field: &str, value: &str) {
    let find = facade.find(AUTHC_FACTOR).unwrap();
    let mut row = find.eq("factorId", Value::string(factor_id)).one().unwrap().unwrap();
    row.set(field, Value::string(value));
    row.update(facade).unwrap();
}

fn account(facade: &EntityFacade, user_id: &str, email: &str) {
    let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", Value::string(user_id));
    account.set("username", Value::string(user_id));
    if !email.is_empty() {
        account.set("emailAddress", Value::string(email));
    }
    account.create(facade).unwrap();
}

/// What a sign-in asks: the factors it takes, and whether a code to the account's email is taken. `None`: the password
/// alone.
fn asks(user_id: &str) -> Option<(Vec<String>, bool)> {
    let factors = sign_in_factors(user_id).unwrap();
    assert_eq!(factors.required, second_factor_required(user_id).unwrap());
    factors.required.then_some((factors.factor_ids, factors.account_email))
}

fn only(factor_id: &str) -> Option<(Vec<String>, bool)> {
    Some((vec![factor_id.to_string()], false))
}

/// ASVS v5.0.0-6.3.3: every kind of factor in date is asked for, and only that; past its end date, whoever chose it, it
/// is not, and a code that was sent is no factor.
#[test]
fn a_factor_counts_while_it_is_in_date() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    for kind in ["UafTotp", "UafEmail", "UafSms", "UafSingleUse"] {
        account(&facade, kind, "own@example.com");
        factor(&facade, kind, &format!("{kind}_ENDED"), kind, Some(-1));
        assert_eq!(asks(kind), None, "{kind} ended");
        factor(&facade, kind, kind, kind, Some(1));
        assert_eq!(asks(kind), only(kind), "{kind}");
    }
    account(&facade, "ada", "own@example.com");
    factor(&facade, "ada", "SENT", "UafSingleUse", Some(1));
    set_factor(&facade, "SENT", "fromFactorId", "UserAccountEmail");
    assert_eq!(asks("ada"), None);
    session::reset_session();
}

/// ASVS v5.0.0-6.6.1 and 6.3.3: a phone nobody confirmed gets no code; a code by email takes its place, and with no
/// address the password signs in alone. A phone while phones are turned off is never let by without a code.
#[test]
fn a_phone_that_cannot_be_used_asks_for_an_emailed_code() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let emailed = Some((vec![], true));
    for (user, email) in [("ada", "own@example.com"), ("ann", "")] {
        account(&facade, user, email);
        factor(&facade, user, user, "UafSms", None);
        set_factor(&facade, user, "needsValidation", "Y");
    }
    assert_eq!(asks("ada"), emailed);
    assert_eq!(asks("ann"), None);
    assert!(sign_in_factors("ann").unwrap().unconfirmed_alone, "logged");
    // with another factor it is that one
    factor(&facade, "ann", "ANN_APP", "UafTotp", None);
    assert_eq!(asks("ann"), only("ANN_APP"));
    // confirmed, it is asked for itself
    set_factor(&facade, "ada", "needsValidation", "N");
    assert_eq!(asks("ada"), only("ada"));

    let off = ExecutionContextFactory::test_context_with_conf(
        "<moqui-conf><user-facade><login phone-codes=\"false\"/></user-facade></moqui-conf>",
    );
    off.factory().set_entity(facade.clone());
    let _off = off.enter();
    account(&facade, "eve", "");
    factor(&facade, "eve", "eve", "UafSms", None);
    assert_eq!(asks("ada"), emailed);
    assert_eq!(asks("eve"), Some((vec![], false)), "no way in until a factor is set up");
    session::reset_session();
}

/// ASVS v5.0.0-6.3.6: with emailed codes turned off none is asked for or offered, neither to an email factor nor to the
/// account's address, and nobody who owed a code comes in by the password alone.
#[test]
fn emailed_codes_that_are_turned_off_are_not_asked_for_and_let_nobody_by() {
    let (ctx, facade) = open_ctx();
    let guard = ctx.enter();
    for (user, email) in [
        ("mail", "own@example.com"),
        ("both", ""),
        ("phone", "p@example.com"),
        ("plain", "q@example.com"),
    ] {
        account(&facade, user, email);
    }
    factor(&facade, "mail", "MAIL", "UafEmail", None);
    factor(&facade, "both", "BOTH_MAIL", "UafEmail", None);
    factor(&facade, "both", "BOTH_APP", "UafTotp", None);
    factor(&facade, "phone", "PHONE", "UafSms", None);
    set_factor(&facade, "PHONE", "needsValidation", "Y");
    // the control: the same accounts while they are on
    assert_eq!(asks("mail"), only("MAIL"));
    assert_eq!(asks("both").unwrap().0.len(), 2);
    assert_eq!(asks("phone"), Some((vec![], true)));
    assert_eq!(asks("plain"), None);
    drop(guard);

    let off = ExecutionContextFactory::test_context_with_conf(
        "<moqui-conf><user-facade><login email-codes=\"false\"/></user-facade></moqui-conf>",
    );
    off.factory().set_entity(facade.clone());
    let _off = off.enter();
    let no_way_in = Some((vec![], false));
    assert_eq!(asks("mail"), no_way_in);
    assert_eq!(asks("both"), only("BOTH_APP"));
    assert_eq!(asks("phone"), no_way_in);
    assert_eq!(asks("plain"), None);
    session::reset_session();
}

/// A sent code keeps the digest of what it belongs to; the comparison is compare#UserAuthcFactorCode's. A sign-in that
/// starts again is another attempt, and so is the same person's in another session.
#[test]
fn a_code_belongs_to_the_attempt_it_was_sent_for() {
    use crate::user::pre_authc::{self, Proof};
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    account(&facade, "ada", "");
    let account = facade.find("moqui.security.UserAccount").unwrap();
    let account = account.eq("userId", Value::string("ada")).one().unwrap().unwrap();
    pre_authc::note(&account, Proof::SignIn).unwrap();
    let first = code_attempt().unwrap();
    assert_eq!(code_attempt().unwrap(), first);
    let named = pre_authc::attempt().unwrap();
    assert!(!first.contains(&named), "the digest, not the attempt");
    pre_authc::note(&account, Proof::SignIn).unwrap();
    assert_ne!(code_attempt().unwrap(), first, "the sign-in started again");
    // the terminal's dialog proves the password again to give the code sent before
    pre_authc::resume_attempt(&named);
    assert_eq!(code_attempt().unwrap(), first);
    session::reset_session();
    pre_authc::note(&account, Proof::SignIn).unwrap();
    assert_ne!(code_attempt().unwrap(), first, "another session");
    // with no attempt it is the session: the same while it lasts, another's not
    session::reset_session();
    let session_of = code_attempt().unwrap();
    assert_eq!(code_attempt().unwrap(), session_of);
    session::reset_session();
    assert_ne!(code_attempt().unwrap(), session_of);
    session::reset_session();
}
