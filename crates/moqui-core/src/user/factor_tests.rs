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
use crate::user::session;

const DAY: i64 = 24 * 60 * 60 * 1000;

fn open_ctx() -> (ExecutionContext, EntityFacade) {
    session::reset_session();
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

/// When a factor row began, ended and was last written, in days from now.
#[derive(Clone, Copy)]
struct Days {
    from: i64,
    thru: Option<i64>,
    written: i64,
}

fn factor(facade: &EntityFacade, user_id: &str, factor_id: &str, kind: &str, days: Days) {
    let at = |day: i64| {
        let now = super::super::login::value_millis(&now_value()).unwrap();
        basic_convert(&Value::I64(now + day * DAY), "Timestamp").value
    };
    let mut row = facade.make_value(AUTHC_FACTOR).unwrap();
    row.set("factorId", Value::string(factor_id));
    row.set("userId", Value::string(user_id));
    row.set("factorTypeEnumId", Value::string(kind));
    row.set("factorOption", Value::string(totp_secret()));
    row.set("needsValidation", Value::string("N"));
    row.set("fromDate", at(days.from));
    row.set("thruDate", days.thru.map_or(Value::Null, at));
    row.set("lastUpdatedStamp", at(days.written));
    row.create(facade).unwrap();
}

fn ended(facade: &EntityFacade, factor_id: &str) -> bool {
    let row = facade
        .find(AUTHC_FACTOR)
        .unwrap()
        .eq("factorId", Value::string(factor_id))
        .one()
        .unwrap()
        .unwrap();
    row.get("thruDate").is_some_and(|value| !value.is_null())
}

/// A year after it was set up, an authenticator ended with no word to its owner, and the password alone signed in.
#[test]
fn a_factor_that_only_ran_out_still_asks_for_the_second_factor_and_a_removed_one_does_not() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    // set up 400 days ago with the old default end, last used 40 days ago
    let ran_out = Days { from: -400, thru: Some(-35), written: -40 };
    for (user, kind) in [("ada", "UafTotp"), ("eve", "UafEmail"), ("sam", "UafSms"), ("pat", "UafSingleUse")] {
        factor(&facade, user, user, kind, ran_out);
        assert!(second_factor_required(user).unwrap(), "{kind}");
        assert!(!ended(&facade, user), "{kind}: the end date is off, so its code is taken");
    }
    // removed: the end date was written when it came
    factor(&facade, "bob", "bob", "UafTotp", Days { from: -400, thru: Some(-35), written: -35 });
    assert!(!second_factor_required("bob").unwrap());
    assert!(ended(&facade, "bob"));
    session::reset_session();
}

#[test]
fn an_end_somebody_chose_stands_while_another_factor_does_and_printed_codes_return_last() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let chosen = Days { from: -60, thru: Some(-30), written: -60 };
    factor(&facade, "ada", "ADA_OLD", "UafTotp", chosen);
    factor(&facade, "ada", "ADA_NOW", "UafTotp", Days { from: -10, thru: None, written: -10 });
    assert!(second_factor_required("ada").unwrap());
    assert!(ended(&facade, "ADA_OLD"), "another factor stands");

    factor(&facade, "bob", "BOB_OLD", "UafTotp", chosen);
    assert!(second_factor_required("bob").unwrap());
    assert!(!ended(&facade, "BOB_OLD"), "the last factor is never taken by a date");

    let ran_out = Days { from: -400, thru: Some(-35), written: -400 };
    factor(&facade, "cal", "CAL_TOTP", "UafTotp", ran_out);
    factor(&facade, "cal", "CAL_CODE", "UafSingleUse", ran_out);
    assert!(second_factor_required("cal").unwrap());
    assert!(!ended(&facade, "CAL_TOTP"));
    assert!(ended(&facade, "CAL_CODE"), "the authenticator is back, so the old codes stay ended");
    session::reset_session();
}

#[test]
fn a_phone_never_verified_is_no_second_factor() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    factor(&facade, "ada", "ADA_SMS", "UafSms", Days { from: -1, thru: None, written: -1 });
    assert!(second_factor_required("ada").unwrap());
    let mut row = facade
        .find(AUTHC_FACTOR)
        .unwrap()
        .eq("factorId", Value::string("ADA_SMS"))
        .one()
        .unwrap()
        .unwrap();
    row.set("needsValidation", Value::string("Y"));
    row.update(&facade).unwrap();
    assert!(!second_factor_required("ada").unwrap());
    session::reset_session();
}

/// A sent code keeps the digest of what it belongs to; the comparison is compare#UserAuthcFactorCode's. A sign-in that
/// starts again is another attempt, and so is the same person's in another session.
#[test]
fn a_code_belongs_to_the_attempt_it_was_sent_for() {
    use crate::user::pre_authc::{self, Proof};
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", Value::string("ada"));
    account.set("username", Value::string("ada"));
    account.create(&facade).unwrap();
    pre_authc::note(&account, "stored", Proof::SignIn).unwrap();
    let first = code_attempt().unwrap();
    assert_eq!(code_attempt().unwrap(), first);
    let named = pre_authc::attempt().unwrap();
    assert!(!first.contains(&named), "the digest, not the attempt");
    pre_authc::note(&account, "stored", Proof::SignIn).unwrap();
    assert_ne!(code_attempt().unwrap(), first, "the sign-in started again");
    // the terminal's dialog proves the password again to give the code sent before
    pre_authc::resume_attempt(&named);
    assert_eq!(code_attempt().unwrap(), first);
    session::reset_session();
    pre_authc::note(&account, "stored", Proof::SignIn).unwrap();
    assert_ne!(code_attempt().unwrap(), first, "another session");
    // with no attempt it is the session: the same while it lasts, another's not
    session::reset_session();
    let session_of = code_attempt().unwrap();
    assert_eq!(code_attempt().unwrap(), session_of);
    session::reset_session();
    assert_ne!(code_attempt().unwrap(), session_of);
    session::reset_session();
}
