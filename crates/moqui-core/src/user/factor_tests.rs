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
use crate::user::{session, take_factor_code};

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
    let at = |day: i64| basic_convert(&Value::I64(now_millis() + day * DAY), "Timestamp").value;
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

fn account(facade: &EntityFacade, user_id: &str, email: &str) {
    let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", Value::string(user_id));
    account.set("username", Value::string(user_id));
    if !email.is_empty() {
        account.set("emailAddress", Value::string(email));
    }
    account.create(facade).unwrap();
}

fn row(facade: &EntityFacade, factor_id: &str) -> crate::entity::EntityValue {
    let find = facade.find(AUTHC_FACTOR).unwrap();
    find.eq("factorId", Value::string(factor_id)).one().unwrap().unwrap()
}

fn unverified(facade: &EntityFacade, factor_id: &str) {
    let mut row = row(facade, factor_id);
    let stamp = row.get("lastUpdatedStamp").cloned().unwrap();
    row.set("needsValidation", Value::string("Y"));
    row.set("lastUpdatedStamp", stamp);
    row.update(facade).unwrap();
}

/// Set up 400 days ago with the old default end, last used 40 days ago.
const RAN_OUT: Days = Days {
    from: -400,
    thru: Some(-35),
    written: -40,
};
const IN_DATE: Days = Days {
    from: -10,
    thru: None,
    written: -10,
};

/// What a sign-in asks: the factors it takes, and whether a code to the account's email is taken.
fn asks(user_id: &str) -> Option<(Vec<String>, bool)> {
    let factors = sign_in_factors(user_id).unwrap();
    assert_eq!(factors.required, second_factor_required(user_id).unwrap());
    factors.required.then_some((factors.factor_ids, factors.account_email))
}

fn only(factor_id: &str, email: bool) -> Option<(Vec<String>, bool)> {
    Some((vec![factor_id.to_string()], email))
}

/// A year after it was set up a factor ended with no word to its owner, and the password alone signed in.
#[test]
fn a_factor_that_only_ran_out_is_asked_for_with_an_emailed_code_beside_it() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    for kind in ["UafTotp", "UafEmail", "UafSms", "UafSingleUse"] {
        account(&facade, kind, "own@example.com");
        factor(&facade, kind, kind, kind, RAN_OUT);
        assert_eq!(asks(kind), only(kind, true), "{kind}");
        assert_eq!(sign_in_factors(kind).unwrap().lapsed_ids, [kind]);
        assert!(
            !row(&facade, kind).get("thruDate").unwrap().is_null(),
            "asking writes nothing"
        );
    }
    account(&facade, "ann", "");
    factor(&facade, "ann", "ANN", "UafTotp", RAN_OUT);
    assert_eq!(
        asks("ann"),
        only("ANN", false),
        "no address: the factor is required, an administrator ends it"
    );
    // copied from another system a while after it ran out: not a removal, which writes the end as it happens
    account(&facade, "cam", "own@example.com");
    factor(&facade, "cam", "CAM", "UafTotp", Days { written: -2, ..RAN_OUT });
    assert_eq!(asks("cam"), only("CAM", true));
    session::reset_session();
}

#[test]
fn a_lapsed_factor_is_not_asked_for_while_another_stands() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    account(&facade, "ada", "own@example.com");
    factor(&facade, "ada", "ADA_OLD", "UafTotp", RAN_OUT);
    factor(&facade, "ada", "ADA_NOW", "UafTotp", IN_DATE);
    assert_eq!(asks("ada"), only("ADA_NOW", false));
    assert_eq!(
        sign_in_factors("ada").unwrap().lapsed_ids,
        ["ADA_OLD"],
        "listed, to be removed"
    );
    assert!(!take_factor_code("ADA_OLD", Some(5)).unwrap(), "its code is not taken");
    assert!(take_factor_code("ADA_NOW", Some(5)).unwrap());

    // printed codes are a factor too, and the ones printed later replace the earlier
    account(&facade, "pat", "own@example.com");
    factor(&facade, "pat", "PAT_APP", "UafTotp", RAN_OUT);
    factor(&facade, "pat", "PAT_CODE", "UafSingleUse", IN_DATE);
    assert_eq!(asks("pat"), only("PAT_CODE", false));
    account(&facade, "pru", "");
    factor(
        &facade,
        "pru",
        "PRU_OLD",
        "UafSingleUse",
        Days {
            from: -800,
            thru: Some(-435),
            written: -800,
        },
    );
    factor(&facade, "pru", "PRU_NEW", "UafSingleUse", RAN_OUT);
    assert_eq!(asks("pru"), only("PRU_NEW", false));
    session::reset_session();
}

#[test]
fn a_factor_somebody_ended_never_returns() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    account(&facade, "ada", "own@example.com");
    for (name, days) in [
        (
            "removed",
            Days {
                from: -60,
                thru: Some(-30),
                written: -30,
            },
        ),
        (
            "removed on the day its year was over",
            Days {
                from: -400,
                thru: Some(-35),
                written: -35,
            },
        ),
        (
            "given an end for a later day",
            Days {
                from: -60,
                thru: Some(-30),
                written: -60,
            },
        ),
    ] {
        factor(&facade, "ada", name, "UafTotp", days);
        assert_eq!(asks("ada"), None, "{name}");
        assert!(sign_in_factors("ada").unwrap().lapsed_ids.is_empty(), "{name}");
        assert!(!take_factor_code(name, Some(5)).unwrap(), "{name}");
    }
    // printed codes that were used read as removed: the password alone (standing_of says where to change it)
    factor(
        &facade,
        "ada",
        "used",
        "UafSingleUse",
        Days {
            from: -60,
            thru: Some(-30),
            written: -30,
        },
    );
    assert_eq!(asks("ada"), None);
    session::reset_session();
}

#[test]
fn a_factor_never_confirmed_asks_for_an_emailed_code() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let emailed = Some((vec![], true));
    for (kind, days) in [("UafSms", IN_DATE), ("UafSms", RAN_OUT), ("UafTotp", RAN_OUT)] {
        for email in ["own@example.com", ""] {
            let user = format!("{kind}{}{email}", days.from);
            account(&facade, &user, email);
            factor(&facade, &user, &user, kind, days);
            unverified(&facade, &user);
            assert_eq!(
                asks(&user),
                if email.is_empty() { None } else { emailed.clone() },
                "{user}"
            );
            assert_eq!(
                sign_in_factors(&user).unwrap().unconfirmed_alone,
                email.is_empty(),
                "{user}"
            );
        }
    }
    // a confirmed one is asked for itself
    account(&facade, "ada", "own@example.com");
    factor(&facade, "ada", "ADA", "UafSms", IN_DATE);
    assert_eq!(asks("ada"), only("ADA", false));
    session::reset_session();
}

/// The right code shows that the owner still has the factor, so it goes on with no end date.
#[test]
fn a_lapsed_factor_goes_on_when_its_code_is_taken() {
    let (ctx, facade) = open_ctx();
    let _guard = ctx.enter();
    let no_end = |factor_id: &str| row(&facade, factor_id).get("thruDate").is_none_or(Value::is_null);
    account(&facade, "ada", "own@example.com");
    factor(&facade, "ada", "ADA", "UafTotp", RAN_OUT);
    assert!(take_factor_code("ADA", Some(5)).unwrap());
    assert!(no_end("ADA"));
    assert!(!take_factor_code("ADA", Some(5)).unwrap(), "once");
    assert_eq!(asks("ada"), only("ADA", false), "it stands again, and alone");

    // the code sent to a lapsed address ends, and the address goes on
    account(&facade, "eve", "own@example.com");
    factor(&facade, "eve", "EVE", "UafEmail", RAN_OUT);
    factor(
        &facade,
        "eve",
        "EVE_CODE",
        "UafSingleUse",
        Days {
            from: 0,
            thru: Some(1),
            written: 0,
        },
    );
    let mut code = row(&facade, "EVE_CODE");
    code.set("fromFactorId", Value::string("EVE"));
    code.update(&facade).unwrap();
    assert!(take_factor_code("EVE_CODE", None).unwrap());
    assert!(no_end("EVE") && !no_end("EVE_CODE"));

    // a printed code past its year is used up by its use
    account(&facade, "pat", "own@example.com");
    factor(&facade, "pat", "PAT", "UafSingleUse", RAN_OUT);
    assert!(take_factor_code("PAT", None).unwrap());
    assert!(!take_factor_code("PAT", None).unwrap(), "once");
    assert_eq!(asks("pat"), None);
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
