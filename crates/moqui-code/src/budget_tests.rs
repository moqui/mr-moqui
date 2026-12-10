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

//! CO-BUDGET and CO-ADAPTER (plan 18 §8): one reserve wins a race, a replay keeps the key, unknown spend stays
//! held, no dispatch without a reservation and the current fence, and the hosted cap stays within the hold.

use std::path::PathBuf;
use std::str::FromStr;

use moqui_core::entity::EntityFacade;
use rust_decimal::Decimal;

use crate::budget::{
    create_budget, dispatch, lost, max_output_tokens, reopen, reserve, settle, totals, worst_case, BudgetSpec, Charge,
    DispatchRefusal, Evidence, Key, ReserveRefusal, SettleRefusal, State,
};
use crate::cost::Rate;

const T0: i64 = 1_765_270_800_000;
const DAY: i64 = 86_400_000;

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn usd(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn budget(f: &EntityFacade, scope: &str, limit: &str) -> String {
    create_budget(
        f,
        &BudgetSpec {
            scope_type: "project",
            scope_id: scope,
            currency: "USD",
            limit: usd(limit),
            period_start: T0 - DAY,
            period_end: T0 + DAY,
        },
    )
    .unwrap()
}

fn key(effect: &str, attempt: i64) -> Key {
    Key {
        origin: "cell-1".into(),
        effect: effect.into(),
        attempt,
        charge: Charge::Tokens,
        currency: "USD".into(),
    }
}

fn rate() -> Rate {
    Rate {
        rate_id: "r1".into(),
        input: Some(usd("3")),
        cached_input: None,
        cache_write: None,
        output: Some(usd("15")),
        currency: "USD".into(),
    }
}

/// CO-BUDGET: race two $1 calls with $1 left. One reserve wins. The memory test driver keeps snapshots and has no
/// row locks, so the two reserves run one after the other here. On Postgres, `SELECT ... FOR UPDATE` on the budget
/// rows serializes them the same way (decision 320).
#[test]
fn co_budget_two_racing_reserves_one_wins() {
    let f = facade();
    let b = budget(&f, "p1", "1");
    let results: Vec<_> = ["e1", "e2"]
        .into_iter()
        .map(|effect| reserve(&f, &key(effect, 1), &[&b], Some(usd("1")), "run-1", 1, T0).unwrap())
        .collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "{results:?}");
    assert_eq!(results[1], Err(ReserveRefusal::Exhausted(b.clone())));
    assert_eq!(totals(&f, &b).unwrap().held, usd("1"));
}

/// CO-BUDGET: a replay keeps the key; a fallback is a new attempt that needs its own reserve; unknown spend stays
/// held until proof.
#[test]
fn co_budget_replay_fallback_and_unknown_spend() {
    let f = facade();
    let b = budget(&f, "p1", "1");
    let first = reserve(&f, &key("e1", 1), &[&b], Some(usd("0.70")), "run-1", 1, T0)
        .unwrap()
        .unwrap();
    assert_eq!(first.state, State::Reserved);
    // A replay returns the same hold and takes no second one.
    let again = reserve(&f, &key("e1", 1), &[&b], Some(usd("0.70")), "run-1", 1, T0)
        .unwrap()
        .unwrap();
    assert_eq!(again.held, first.held);
    assert_eq!(totals(&f, &b).unwrap().held, usd("0.70"));
    // The call is sent, and its outcome is lost.
    dispatch(&f, &key("e1", 1), 1).unwrap().unwrap();
    assert_eq!(lost(&f, &key("e1", 1)).unwrap().state, State::Unknown);
    // A fallback to another provider is a new attempt. Unknown spend stays held, so it does not fit.
    assert_eq!(
        reserve(&f, &key("e1", 2), &[&b], Some(usd("0.70")), "run-1", 1, T0).unwrap(),
        Err(ReserveRefusal::Exhausted(b.clone()))
    );
    // No settlement without proof. A replay of the lost dispatch is refused.
    assert_eq!(
        settle(&f, &key("e1", 1), &Evidence::NoEffect, " ", T0).unwrap(),
        Err(SettleRefusal::NoProof)
    );
    assert_eq!(
        dispatch(&f, &key("e1", 1), 1).unwrap(),
        Err(DispatchRefusal::NotReserved(State::Unknown))
    );
    // The provider usage record arrives: settle the charge once.
    let (hold, over) = settle(&f, &key("e1", 1), &Evidence::Charged(usd("0.25")), "usage-77", T0)
        .unwrap()
        .unwrap();
    assert_eq!((hold.state, over), (State::Settled, false));
    let t = totals(&f, &b).unwrap();
    assert_eq!((t.held, t.settled), (Decimal::ZERO, usd("0.25")));
    // A replay returns the same terminal result. Other evidence is a conflict.
    assert!(
        settle(&f, &key("e1", 1), &Evidence::Charged(usd("0.25")), "usage-77", T0)
            .unwrap()
            .is_ok()
    );
    assert_eq!(
        settle(&f, &key("e1", 1), &Evidence::NoEffect, "usage-78", T0).unwrap(),
        Err(SettleRefusal::Conflict)
    );
    assert_eq!(totals(&f, &b).unwrap().settled, usd("0.25"), "settled once");
    // Now the fallback fits, and it warns at 80%.
    let fallback = reserve(&f, &key("e1", 2), &[&b], Some(usd("0.60")), "run-1", 1, T0)
        .unwrap()
        .unwrap();
    assert!(fallback.warn);
    // Proof of no effect releases the whole hold.
    settle(&f, &key("e1", 2), &Evidence::NoEffect, "never-sent", T0)
        .unwrap()
        .unwrap();
    assert_eq!(totals(&f, &b).unwrap().held, Decimal::ZERO);
}

/// Every applicable budget is held, or none is.
#[test]
fn co_budget_holds_all_budgets_or_none() {
    let f = facade();
    let project = budget(&f, "p1", "10");
    let run = budget(&f, "run-1", "1");
    assert_eq!(
        reserve(&f, &key("e1", 1), &[&project, &run], Some(usd("2")), "run-1", 1, T0).unwrap(),
        Err(ReserveRefusal::Exhausted(run.clone()))
    );
    assert_eq!(totals(&f, &project).unwrap().held, Decimal::ZERO, "no partial hold");
    // A duplicate budget counts once.
    let hold = reserve(
        &f,
        &key("e2", 1),
        &[&run, &project, &run],
        Some(usd("1")),
        "run-1",
        1,
        T0,
    )
    .unwrap()
    .unwrap();
    assert_eq!(hold.budgets.len(), 2);
    assert_eq!(totals(&f, &run).unwrap().held, usd("1"));
    assert_eq!(totals(&f, &project).unwrap().held, usd("1"));
    // Unpriced, out of period, other currency and no budget are refused.
    assert_eq!(
        reserve(&f, &key("e3", 1), &[&project], None, "run-1", 1, T0).unwrap(),
        Err(ReserveRefusal::NoBound)
    );
    assert_eq!(
        reserve(&f, &key("e3", 1), &[&project], Some(usd("1")), "run-1", 1, T0 + 2 * DAY).unwrap(),
        Err(ReserveRefusal::Period(project.clone()))
    );
    let mut eur = key("e3", 1);
    eur.currency = "EUR".into();
    assert_eq!(
        reserve(&f, &eur, &[&project], Some(usd("1")), "run-1", 1, T0).unwrap(),
        Err(ReserveRefusal::Currency(project.clone()))
    );
    assert_eq!(
        reserve(&f, &key("e3", 1), &[], Some(usd("1")), "run-1", 1, T0).unwrap(),
        Err(ReserveRefusal::NoBudget)
    );
}

/// CO-ADAPTER: no unreserved dispatch, the current fence only, and spend over the bound stops new spend.
#[test]
fn co_adapter_no_unreserved_dispatch_and_the_bound_holds() {
    let f = facade();
    let b = budget(&f, "p1", "5");
    assert_eq!(
        dispatch(&f, &key("e1", 1), 1).unwrap(),
        Err(DispatchRefusal::NoReservation)
    );
    reserve(&f, &key("e1", 1), &[&b], Some(usd("1")), "run-1", 3, T0)
        .unwrap()
        .unwrap();
    // A writer with an old fence cannot send.
    assert_eq!(
        dispatch(&f, &key("e1", 1), 2).unwrap(),
        Err(DispatchRefusal::StaleFence)
    );
    dispatch(&f, &key("e1", 1), 3).unwrap().unwrap();
    // A second send of the same attempt is refused.
    assert_eq!(
        dispatch(&f, &key("e1", 1), 3).unwrap(),
        Err(DispatchRefusal::NotReserved(State::Dispatched))
    );
    // The provider reports more than the bound: settle it and stop the budget.
    let (_, over) = settle(&f, &key("e1", 1), &Evidence::Charged(usd("1.20")), "usage-1", T0)
        .unwrap()
        .unwrap();
    assert!(over);
    assert!(totals(&f, &b).unwrap().stopped);
    assert_eq!(
        reserve(&f, &key("e2", 1), &[&b], Some(usd("0.01")), "run-1", 3, T0).unwrap(),
        Err(ReserveRefusal::Stopped(b.clone()))
    );
    // A person reopens it on the control route.
    reopen(&f, &b, None).unwrap();
    assert!(reserve(&f, &key("e2", 1), &[&b], Some(usd("0.01")), "run-1", 3, T0)
        .unwrap()
        .is_ok());
}

/// CO-ADAPTER: the hosted adapter's max_tokens keeps the worst case within the hold.
#[test]
fn co_adapter_provider_cap_stays_within_the_hold() {
    let r = rate();
    // $3/M input, $15/M output. 10,000 input tokens cost $0.03.
    let cap = max_output_tokens(&r, usd("0.18"), 10_000).unwrap();
    assert_eq!(cap, 10_000);
    let worst = worst_case(Some(&r), 10_000, cap).unwrap();
    assert!(worst <= usd("0.18"), "{worst}");
    assert!(worst_case(Some(&r), 10_000, cap + 1).unwrap() > usd("0.18"));
    // The prompt alone is over the hold: no output.
    assert_eq!(max_output_tokens(&r, usd("0.01"), 10_000), Some(0));
    // A rate with no output price cannot bound the call, so the paid route stays absent.
    let mut open = r.clone();
    open.output = None;
    assert_eq!(max_output_tokens(&open, usd("1"), 10), None);
    assert_eq!(worst_case(Some(&open), 10, 10), None);
    assert_eq!(worst_case(None, 10, 10), None);
}

#[test]
fn dispatch_refuses_when_restore_gate_is_closed() {
    let f = facade();
    let b = budget(&f, "p1", "5");
    reserve(&f, &key("e1", 1), &[&b], Some(usd("1")), "run-1", 1, T0)
        .unwrap()
        .unwrap();
    let mut gate = f.make_value(crate::backup::GATE).unwrap();
    gate.set("restoreId", moqui_lib::object::Value::string("rst-1"));
    gate.set("checkedDate", crate::support::stamp(T0));
    gate.set("statusId", moqui_lib::object::Value::string("closed"));
    gate.create(&f).unwrap();
    assert_eq!(
        dispatch(&f, &key("e1", 1), 1).unwrap(),
        Err(DispatchRefusal::RestoreClosed)
    );
    let mut open = f.make_value(crate::backup::GATE).unwrap();
    open.set("restoreId", moqui_lib::object::Value::string("rst-2"));
    open.set("checkedDate", crate::support::stamp(T0 + 1));
    open.set("statusId", moqui_lib::object::Value::string("open"));
    open.create(&f).unwrap();
    assert!(dispatch(&f, &key("e1", 1), 1).unwrap().is_ok());
}
