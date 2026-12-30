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

//! Token cost per run (plan 18 §2, §7).
//!
//! 1. The broker records each model call it routes as an `LlmCall` row with source `broker` ([`record_call`]).
//! 2. The row is priced at the `AgentCostRate` in effect at the call time. The row keeps that `costRateId`, so a later
//!    price change does not change its cost.
//! 3. A call with no rate has no cost and the basis `unknown`. A call with estimated usage has the basis `estimate`.
//! 4. [`run_cost`] sums the calls of a run. [`write_run_cost`] keeps the sum as the `AgentRunCost` row.
//!
//! The price formula is the one of `moqui_llm::usage::cost`: plain input, cache reads and cache writes at their rates
//! (the input rate when they have none) and output at the output rate, per million tokens. This crate does not link
//! moqui-llm (decision row 101), so the formula is here again and a test holds the two the same.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use rust_decimal::Decimal;

use crate::support::{int_of, now_millis, stamp, text_of};

pub(crate) const RATE: &str = "moqui.agent.code.AgentCostRate";
pub(crate) const RUN_COST: &str = "moqui.agent.code.AgentRunCost";
pub(crate) const LLM_CALL: &str = "moqui.llm.LlmCall";

/// The `LlmCall.source` of a call the agent broker routed.
pub const BROKER_SOURCE: &str = "broker";

/// How sure a cost is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Basis {
    /// The provider's usage at a pinned rate.
    Api,
    /// Some usage was the gateway's estimate.
    Estimate,
    /// Some call had no rate.
    Unknown,
}

impl Basis {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Estimate => "estimate",
            Self::Unknown => "unknown",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Api, Self::Estimate, Self::Unknown]
            .into_iter()
            .find(|basis| basis.name() == name)
    }
}

/// The tokens of one call, as `moqui_llm::usage::Usage` counts them: `input` is the whole prompt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub cached_input: u64,
    pub cache_write: u64,
    pub output: u64,
    pub reasoning: u64,
}

impl Tokens {
    pub fn add(&mut self, other: &Tokens) {
        self.input = self.input.saturating_add(other.input);
        self.cached_input = self.cached_input.saturating_add(other.cached_input);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.output = self.output.saturating_add(other.output);
        self.reasoning = self.reasoning.saturating_add(other.reasoning);
    }
}

/// A token rate: per million tokens, in `currency`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rate {
    pub rate_id: String,
    pub input: Option<Decimal>,
    pub cached_input: Option<Decimal>,
    pub cache_write: Option<Decimal>,
    pub output: Option<Decimal>,
    pub currency: String,
}

impl Rate {
    /// The cost of `tokens`. `None` when the rate has no price at all.
    #[must_use]
    pub fn price(&self, tokens: &Tokens) -> Option<Decimal> {
        if self.input.is_none() && self.output.is_none() && self.cached_input.is_none() && self.cache_write.is_none() {
            return None;
        }
        let input = self.input.unwrap_or_default();
        let cached = self.cached_input.unwrap_or(input);
        let write = self.cache_write.unwrap_or(input);
        let output = self.output.unwrap_or_default();
        let plain = tokens
            .input
            .saturating_sub(tokens.cached_input)
            .saturating_sub(tokens.cache_write);
        let part = |count: u64, price: Decimal| Decimal::from(count).checked_mul(price).unwrap_or_default();
        let total = part(plain, input)
            + part(tokens.cached_input, cached)
            + part(tokens.cache_write, write)
            + part(tokens.output, output);
        Some((total / Decimal::from(1_000_000)).round_dp(8).normalize())
    }
}

pub(crate) fn decimal_of(row: &EntityValue, field: &str) -> Option<Decimal> {
    row.get(field)
        .filter(|value| !value.is_null())
        .and_then(|value| match value {
            Value::Decimal(d) => Some(*d),
            other => to_plain_string(other).trim().parse().ok(),
        })
}

fn decimal_value(amount: Option<Decimal>) -> Value {
    amount.map_or(Value::Null, Value::Decimal)
}

fn count_value(count: u64) -> Value {
    Value::I64(i64::try_from(count).unwrap_or(i64::MAX))
}

fn count_of(row: &EntityValue, field: &str) -> u64 {
    int_of(row, field).and_then(|n| u64::try_from(n).ok()).unwrap_or(0)
}

/// The token rate of `model_id` in effect at `at_ms`: `fromDate <= at_ms < thruDate`, the latest `fromDate` first.
///
/// # Errors
///
/// When the find fails.
pub fn rate_at(facade: &EntityFacade, model_id: &str, at_ms: i64) -> Result<Option<Rate>, Error> {
    let rows = facade
        .find(RATE)?
        .eq("kind", Value::string("tokens"))
        .eq("scope", Value::string(model_id))
        .condition(Condition::or(vec![
            Condition::is_null("fromDate"),
            Condition::less_equal("fromDate", stamp(at_ms)),
        ]))
        .condition(Condition::or(vec![
            Condition::is_null("thruDate"),
            Condition::greater("thruDate", stamp(at_ms)),
        ]))
        .order_by("fromDate", true)
        .disable_authz()
        .list()?;
    let rate = rows.iter().next().map(|row| Rate {
        rate_id: text_of(row, "rateId").unwrap_or_default(),
        input: decimal_of(row, "rateInput"),
        cached_input: decimal_of(row, "rateCachedInput"),
        cache_write: decimal_of(row, "rateCacheWrite"),
        output: decimal_of(row, "rateOutput"),
        currency: text_of(row, "currencyUomId").unwrap_or_else(|| "USD".to_string()),
    });
    Ok(rate)
}

/// One model call the broker routed.
#[derive(Debug, Clone, Default)]
pub struct BrokerCall {
    pub run_id: String,
    pub step_seq: Option<i64>,
    pub user_id: Option<String>,
    pub model_id: String,
    pub endpoint_id: String,
    pub provider_model: String,
    pub protocol: String,
    pub start_ms: i64,
    pub duration_ms: i64,
    pub tokens: Tokens,
    /// The tokens are an estimate (the stream was cut before the provider's usage came).
    pub estimated: bool,
}

/// The price of a call: its amount, basis and pinned rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Priced {
    pub amount: Option<Decimal>,
    pub basis: Basis,
    pub rate_id: Option<String>,
    pub currency: Option<String>,
}

/// Price `tokens` at `rate`.
#[must_use]
pub fn price(rate: Option<&Rate>, tokens: &Tokens, estimated: bool) -> Priced {
    let amount = rate.and_then(|rate| rate.price(tokens));
    let basis = match (amount, estimated) {
        (None, _) => Basis::Unknown,
        (Some(_), true) => Basis::Estimate,
        (Some(_), false) => Basis::Api,
    };
    Priced {
        amount,
        basis,
        rate_id: amount.and(rate.map(|rate| rate.rate_id.clone())),
        currency: amount.and(rate.map(|rate| rate.currency.clone())),
    }
}

/// Write `call` as an `LlmCall` row with source `broker`, priced at the rate in effect at its start. Out: the
/// `callId` and the price.
///
/// # Errors
///
/// When the rate find or the write fails.
pub fn record_call(facade: &EntityFacade, call: &BrokerCall) -> Result<(String, Priced), Error> {
    let rate = rate_at(facade, &call.model_id, call.start_ms)?;
    let priced = price(rate.as_ref(), &call.tokens, call.estimated);
    let mut row = facade.make_value(LLM_CALL)?;
    row.set_sequenced_id_primary(facade)?;
    let call_id = text_of(&row, "callId").unwrap_or_default();
    let text = |value: Option<&str>| value.map_or(Value::Null, Value::string);
    row.set("agentRunId", Value::string(&call.run_id));
    row.set("stepSeq", call.step_seq.map_or(Value::Null, Value::I64));
    row.set("userId", text(call.user_id.as_deref()));
    row.set("modelId", Value::string(&call.model_id));
    row.set("llmEndpointId", Value::string(&call.endpoint_id));
    row.set("providerModel", Value::string(&call.provider_model));
    row.set("protocol", Value::string(&call.protocol));
    row.set("source", Value::string(BROKER_SOURCE));
    row.set("startDate", stamp(call.start_ms));
    row.set("durationMs", Value::I64(call.duration_ms));
    row.set("attempt", Value::I64(1));
    row.set("inputTokens", count_value(call.tokens.input));
    row.set("cachedInputTokens", count_value(call.tokens.cached_input));
    row.set("cacheWriteTokens", count_value(call.tokens.cache_write));
    row.set("outputTokens", count_value(call.tokens.output));
    row.set("reasoningTokens", count_value(call.tokens.reasoning));
    row.set("usageEstimated", Value::string(if call.estimated { "Y" } else { "N" }));
    row.set("cost", decimal_value(priced.amount));
    row.set("currencyUomId", text(priced.currency.as_deref()));
    row.set("costBasis", Value::string(priced.basis.name()));
    row.set("costRateId", text(priced.rate_id.as_deref()));
    row.create(facade)?;
    Ok((call_id, priced))
}

/// The cost of one run: the sum of its calls.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunCost {
    pub calls: u64,
    /// Calls with no cost. When this is not zero, `amount` is the sum of the priced calls only.
    pub unknown_calls: u64,
    pub tokens: Tokens,
    pub amount: Decimal,
    pub basis: Option<Basis>,
    pub currency: Option<String>,
}

/// Sum the `LlmCall` rows of `run_id`.
///
/// # Errors
///
/// When the find fails, or when the calls of the run are in more than one currency.
pub fn run_cost(facade: &EntityFacade, run_id: &str) -> Result<RunCost, Error> {
    let rows = facade
        .find(LLM_CALL)?
        .eq("agentRunId", Value::string(run_id))
        .disable_authz()
        .list()?;
    let mut sum = RunCost::default();
    for row in rows.iter() {
        sum.calls += 1;
        sum.tokens.add(&Tokens {
            input: count_of(row, "inputTokens"),
            cached_input: count_of(row, "cachedInputTokens"),
            cache_write: count_of(row, "cacheWriteTokens"),
            output: count_of(row, "outputTokens"),
            reasoning: count_of(row, "reasoningTokens"),
        });
        let estimated = text_of(row, "usageEstimated").as_deref() == Some("Y");
        let basis = match decimal_of(row, "cost") {
            Some(amount) => {
                sum.amount += amount;
                let currency = text_of(row, "currencyUomId");
                match (&sum.currency, currency) {
                    (Some(have), Some(got)) if *have != got => {
                        return Err(Error::new(format!("run {run_id} has calls in {have} and in {got}")));
                    }
                    (None, got) => sum.currency = got,
                    _ => {}
                }
                let stored = text_of(row, "costBasis").and_then(|name| Basis::parse(&name));
                stored.unwrap_or(if estimated { Basis::Estimate } else { Basis::Api })
            }
            None => {
                sum.unknown_calls += 1;
                Basis::Unknown
            }
        };
        sum.basis = Some(sum.basis.map_or(basis, |have| have.max(basis)));
    }
    sum.amount = sum.amount.normalize();
    Ok(sum)
}

/// Sum the calls of `run_id` and keep the sum as its `AgentRunCost` row. `closed` marks the run as ended.
///
/// # Errors
///
/// When the sum or the write fails.
pub fn write_run_cost(
    facade: &EntityFacade,
    run_id: &str,
    conversation_id: Option<&str>,
    project_id: Option<&str>,
    closed: bool,
) -> Result<RunCost, Error> {
    let sum = run_cost(facade, run_id)?;
    let text = |value: Option<&str>| value.map_or(Value::Null, Value::string);
    let mut row = facade.make_value(RUN_COST)?;
    row.set("runId", Value::string(run_id));
    row.set("conversationId", text(conversation_id));
    row.set("projectId", text(project_id));
    row.set("callCount", count_value(sum.calls));
    row.set("unknownCalls", count_value(sum.unknown_calls));
    row.set("inputTokens", count_value(sum.tokens.input));
    row.set("cachedInputTokens", count_value(sum.tokens.cached_input));
    row.set("cacheWriteTokens", count_value(sum.tokens.cache_write));
    row.set("outputTokens", count_value(sum.tokens.output));
    row.set("reasoningTokens", count_value(sum.tokens.reasoning));
    row.set("tokenAmount", Value::Decimal(sum.amount));
    row.set("tokenBasis", text(sum.basis.map(Basis::name)));
    row.set("currencyUomId", text(sum.currency.as_deref()));
    row.set("status", Value::string(if closed { "closed" } else { "live" }));
    row.set("updatedDate", stamp(now_millis()));
    row.create_or_update(facade)?;
    Ok(sum)
}

#[cfg(test)]
#[path = "cost_tests.rs"]
mod tests;
