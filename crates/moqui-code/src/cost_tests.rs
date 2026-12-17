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

use std::path::PathBuf;
use std::str::FromStr;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use rust_decimal::Decimal;

use super::{price, rate_at, record_call, run_cost, write_run_cost, Basis, BrokerCall, Rate, Tokens, RATE, RUN_COST};
use crate::support::{stamp, text_of};

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn add_rate(
    facade: &EntityFacade,
    rate_id: &str,
    model: &str,
    from: Option<i64>,
    thru: Option<i64>,
    input: &str,
    output: &str,
) {
    let mut row = facade.make_value(RATE).unwrap();
    row.set("rateId", Value::string(rate_id));
    row.set("kind", Value::string("tokens"));
    row.set("scope", Value::string(model));
    row.set("fromDate", from.map_or(Value::Null, stamp));
    row.set("thruDate", thru.map_or(Value::Null, stamp));
    row.set("unit", Value::string("1M-tokens"));
    row.set("rateInput", Value::Decimal(dec(input)));
    row.set("rateCachedInput", Value::Decimal(dec(input) / Decimal::from(10)));
    row.set("rateOutput", Value::Decimal(dec(output)));
    row.set("currencyUomId", Value::string("USD"));
    row.set("source", Value::string("test"));
    row.create(facade).unwrap();
}

fn call(run_id: &str, model: &str, start_ms: i64, tokens: Tokens) -> BrokerCall {
    BrokerCall {
        run_id: run_id.into(),
        model_id: model.into(),
        endpoint_id: "anthropic".into(),
        provider_model: model.into(),
        protocol: "anthropic".into(),
        start_ms,
        duration_ms: 10,
        tokens,
        ..BrokerCall::default()
    }
}

/// A fixed spread of provider usage: no randomness, so a failure repeats.
fn usage(n: u64) -> Tokens {
    let input = 1_000 + n * 37;
    Tokens {
        input,
        cached_input: (n % 3) * input / 4,
        cache_write: if n.is_multiple_of(7) { 120 } else { 0 },
        output: 50 + n * 11,
        reasoning: n % 5 * 9,
    }
}

/// CO-TOKENS: the sum of 100 broker-routed calls equals the provider usage to the token, and the amount equals the
/// sum of the calls priced one by one.
#[test]
fn co_tokens_one_hundred_broker_calls_sum_to_the_provider_usage() {
    let facade = facade();
    add_rate(&facade, "rate_sonnet", "m-sonnet", None, None, "3", "15");
    let start = 1_800_000_000_000;
    let mut want = Tokens::default();
    let mut want_amount = Decimal::ZERO;
    for n in 0..100 {
        let tokens = usage(n);
        want.add(&tokens);
        let (_, priced) = record_call(
            &facade,
            &call("run_100", "m-sonnet", start + i64::try_from(n).unwrap(), tokens),
        )
        .unwrap();
        assert_eq!(priced.basis, Basis::Api);
        assert_eq!(priced.rate_id.as_deref(), Some("rate_sonnet"));
        want_amount += priced.amount.unwrap();
    }
    // a call of another run is not counted
    record_call(&facade, &call("run_other", "m-sonnet", start, usage(3))).unwrap();
    let sum = run_cost(&facade, "run_100").unwrap();
    assert_eq!(sum.calls, 100);
    assert_eq!(sum.tokens, want, "to the token");
    assert_eq!(sum.amount, want_amount.normalize());
    assert_eq!(sum.basis, Some(Basis::Api));
    assert_eq!(sum.unknown_calls, 0);
    assert_eq!(sum.currency.as_deref(), Some("USD"));
    let kept = write_run_cost(&facade, "run_100", Some("c1"), Some("p1"), true).unwrap();
    assert_eq!(kept, sum);
    let row = facade
        .find(RUN_COST)
        .unwrap()
        .eq("runId", Value::string("run_100"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&row, "status").as_deref(), Some("closed"));
    assert_eq!(text_of(&row, "tokenBasis").as_deref(), Some("api"));
    assert_eq!(
        super::int_of(&row, "inputTokens"),
        Some(i64::try_from(want.input).unwrap())
    );
    let source = facade
        .find(super::LLM_CALL)
        .unwrap()
        .eq("agentRunId", Value::string("run_100"))
        .disable_authz()
        .list()
        .unwrap();
    assert!(source
        .iter()
        .all(|row| text_of(row, "source").as_deref() == Some("broker")));
}

/// Plan 18 §2: a call keeps the rate it was priced at; a later price does not change it. A call with no rate is unknown.
#[test]
fn a_call_pins_its_rate_and_a_call_with_no_rate_is_unknown() {
    let facade = facade();
    let change = 1_800_000_100_000;
    add_rate(&facade, "rate_old", "m-pin", None, Some(change), "1", "2");
    add_rate(&facade, "rate_new", "m-pin", Some(change), None, "10", "20");
    let tokens = Tokens {
        input: 1_000_000,
        output: 1_000_000,
        ..Tokens::default()
    };
    let (_, before) = record_call(&facade, &call("run_pin", "m-pin", change - 1, tokens)).unwrap();
    let (_, after) = record_call(&facade, &call("run_pin", "m-pin", change, tokens)).unwrap();
    assert_eq!(
        (before.rate_id.as_deref(), before.amount),
        (Some("rate_old"), Some(dec("3")))
    );
    assert_eq!(
        (after.rate_id.as_deref(), after.amount),
        (Some("rate_new"), Some(dec("30")))
    );
    assert_eq!(
        rate_at(&facade, "m-pin", change + 5).unwrap().unwrap().rate_id,
        "rate_new"
    );
    assert_eq!(run_cost(&facade, "run_pin").unwrap().amount, dec("33"));

    let mut estimated = call("run_pin", "m-pin", change, tokens);
    estimated.estimated = true;
    assert_eq!(record_call(&facade, &estimated).unwrap().1.basis, Basis::Estimate);
    assert_eq!(run_cost(&facade, "run_pin").unwrap().basis, Some(Basis::Estimate));

    let (_, none) = record_call(&facade, &call("run_pin", "m-unpriced", change, tokens)).unwrap();
    assert_eq!(none.basis, Basis::Unknown);
    assert_eq!((none.amount, none.rate_id), (None, None));
    let sum = run_cost(&facade, "run_pin").unwrap();
    assert_eq!(
        sum.basis,
        Some(Basis::Unknown),
        "one unknown call makes the run unknown"
    );
    assert_eq!(sum.unknown_calls, 1);
    assert_eq!(sum.amount, dec("63"), "the priced calls only");
}

/// The formula is the one of `moqui_llm::usage::cost` (decision row 101): fixed cases computed by hand.
#[test]
fn the_price_formula_matches_the_gateway_formula() {
    let rate = Rate {
        rate_id: "r".into(),
        input: Some(dec("3")),
        cached_input: Some(dec("0.3")),
        cache_write: None,
        output: Some(dec("15")),
        currency: "USD".into(),
    };
    // plain 600k at 3, cached 300k at 0.3, write 100k at the input price 3, output 200k at 15
    let tokens = Tokens {
        input: 1_000_000,
        cached_input: 300_000,
        cache_write: 100_000,
        output: 200_000,
        reasoning: 7,
    };
    assert_eq!(rate.price(&tokens), Some(dec("5.19")));
    let empty = Rate {
        input: None,
        cached_input: None,
        output: None,
        ..rate
    };
    assert_eq!(empty.price(&tokens), None);
    assert_eq!(price(Some(&empty), &tokens, false).basis, Basis::Unknown);
    assert_eq!(price(None, &tokens, true).basis, Basis::Unknown);
}
