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

//! Budgets and reservations (plan 18 §5): reserve before each paid effect, dispatch only with the current fence and
//! a reservation, settle once.
//!
//! - [`reserve`]: lock every applicable budget in key order in one transaction. Count settled charges and open
//!   holds. Hold the priced maximum on all of them, or on none. A replay of the same key returns the same hold.
//! - [`dispatch`]: commit `dispatched` before send. No reservation, a stale fence or a reservation in another state
//!   refuses the dispatch.
//! - [`lost`]: a lost outcome becomes `unknown`. Unknown spend stays held.
//! - [`settle`]: final evidence with a proof reference moves the hold to `settled` (a charge) or `released` (proof of
//!   no effect). A replay returns the same terminal result. A charge over the held bound stops the budgets.
//! - [`max_output_tokens`]: the provider-side cap a hosted adapter binds to the held amount.
//!
//! Time is the server's clock in milliseconds, passed in.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use rust_decimal::Decimal;

use crate::cost::{decimal_of, Rate, Tokens};
use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

pub(crate) const BUDGET: &str = "moqui.agent.code.AgentBudget";
pub(crate) const RESERVATION: &str = "moqui.agent.code.AgentCostReservation";

/// The share of a limit that raises a warning: 80%.
pub const WARN_PERCENT: i64 = 80;

/// What a reservation pays for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charge {
    Tokens,
    Compute,
}

impl Charge {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tokens => "tokens",
            Self::Compute => "compute",
        }
    }
}

/// The canonical reservation key `(originInstanceId, effectId, physicalAttemptSeq, chargeKind, currency)`. A
/// fallback or a retry to another provider is a new physical attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub origin: String,
    pub effect: String,
    pub attempt: i64,
    pub charge: Charge,
    pub currency: String,
}

impl Key {
    fn find(&self, facade: &EntityFacade, lock: bool) -> Result<Option<EntityValue>, Error> {
        facade
            .find(RESERVATION)?
            .eq("originInstanceId", Value::string(&self.origin))
            .eq("effectId", Value::string(&self.effect))
            .eq("physicalAttemptSeq", Value::I64(self.attempt))
            .eq("chargeKind", Value::string(self.charge.as_str()))
            .eq("currencyUomId", Value::string(&self.currency))
            .for_update(lock)
            .disable_authz()
            .one()
    }
}

/// A reservation state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Reserved,
    Dispatched,
    Unknown,
    Settled,
    Released,
}

impl State {
    pub const ALL: [Self; 5] = [
        Self::Reserved,
        Self::Dispatched,
        Self::Unknown,
        Self::Settled,
        Self::Released,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "reserved",
            Self::Dispatched => "dispatched",
            Self::Unknown => "unknown",
            Self::Settled => "settled",
            Self::Released => "released",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == text)
    }

    /// Whether the hold still counts against its budgets.
    #[must_use]
    pub const fn held(self) -> bool {
        matches!(self, Self::Reserved | Self::Dispatched | Self::Unknown)
    }
}

/// A budget scope.
#[derive(Debug, Clone)]
pub struct BudgetSpec<'a> {
    /// `user`, `group`, `project` or `run`.
    pub scope_type: &'a str,
    pub scope_id: &'a str,
    pub currency: &'a str,
    pub limit: Decimal,
    pub period_start: i64,
    pub period_end: i64,
}

/// Create a budget. Returns its ID.
///
/// # Errors
///
/// A database error.
pub fn create_budget(facade: &EntityFacade, spec: &BudgetSpec<'_>) -> Result<String, Error> {
    in_tx(facade, BUDGET, || {
        let mut row = facade.make_value(BUDGET)?;
        row.set_sequenced_id_primary(facade)?;
        let id = text_of(&row, "budgetId").ok_or_else(|| Error::new("no budget ID"))?;
        row.set("scopeType", Value::string(spec.scope_type));
        row.set("scopeId", Value::string(spec.scope_id));
        row.set("currencyUomId", Value::string(spec.currency));
        row.set("limitAmount", Value::Decimal(spec.limit));
        row.set("heldAmount", Value::Decimal(Decimal::ZERO));
        row.set("settledAmount", Value::Decimal(Decimal::ZERO));
        row.set("periodStartDate", stamp(spec.period_start));
        row.set("periodEndDate", stamp(spec.period_end));
        row.set("statusId", Value::string("open"));
        row.create(facade)?;
        Ok(id)
    })
}

/// The totals of one budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Totals {
    pub limit: Decimal,
    pub held: Decimal,
    pub settled: Decimal,
    pub stopped: bool,
}

/// Load the totals of one budget.
///
/// # Errors
///
/// A database error, or no such budget.
pub fn totals(facade: &EntityFacade, budget_id: &str) -> Result<Totals, Error> {
    let row = facade
        .find(BUDGET)?
        .eq("budgetId", Value::string(budget_id))
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new(format!("no budget {budget_id}")))?;
    Ok(totals_of(&row))
}

fn totals_of(row: &EntityValue) -> Totals {
    Totals {
        limit: decimal_of(row, "limitAmount").unwrap_or_default(),
        held: decimal_of(row, "heldAmount").unwrap_or_default(),
        settled: decimal_of(row, "settledAmount").unwrap_or_default(),
        stopped: text_of(row, "statusId").as_deref() == Some("stopped"),
    }
}

/// One hold, as the caller sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    pub state: State,
    pub held: Decimal,
    pub settled: Option<Decimal>,
    pub proof: Option<String>,
    pub fence: i64,
    pub budgets: Vec<String>,
    /// A budget is at or over 80% of its limit after this reservation.
    pub warn: bool,
}

fn hold_of(row: &EntityValue, warn: bool) -> Hold {
    Hold {
        state: text_of(row, "status")
            .and_then(|s| State::parse(&s))
            .unwrap_or(State::Unknown),
        held: decimal_of(row, "heldAmount").unwrap_or_default(),
        settled: decimal_of(row, "settledAmount"),
        proof: text_of(row, "proofRef"),
        fence: int_of(row, "fenceGeneration").unwrap_or(0),
        budgets: text_of(row, "budgetIds")
            .map(|t| t.split('\n').map(str::to_owned).collect())
            .unwrap_or_default(),
        warn,
    }
}

/// Why a reservation was refused. The caller pauses before dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReserveRefusal {
    /// This budget has less than the amount left.
    Exhausted(String),
    /// A charge went over its bound; a person must reopen the budget.
    Stopped(String),
    /// The budget is in another currency.
    Currency(String),
    /// The dispatch time is outside the budget period.
    Period(String),
    /// The worst case cannot be priced: no verified maximum rate.
    NoBound,
    /// No budget applies. A paid effect needs at least one.
    NoBudget,
    UnknownBudget(String),
}

fn lock_budgets(facade: &EntityFacade, ids: &[String]) -> Result<Result<Vec<EntityValue>, ReserveRefusal>, Error> {
    let mut rows = Vec::new();
    for id in ids {
        match facade
            .find(BUDGET)?
            .eq("budgetId", Value::string(id))
            .for_update(true)
            .disable_authz()
            .one()?
        {
            Some(row) => rows.push(row),
            None => return Ok(Err(ReserveRefusal::UnknownBudget(id.clone()))),
        }
    }
    Ok(Ok(rows))
}

fn sorted(budgets: &[&str]) -> Vec<String> {
    let mut ids: Vec<String> = budgets.iter().map(|s| (*s).to_owned()).collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Reserve `amount` on every budget in `budgets` for `key`. `amount` is `None` when the worst case cannot be priced.
///
/// # Errors
///
/// A database error.
pub fn reserve(
    facade: &EntityFacade,
    key: &Key,
    budgets: &[&str],
    amount: Option<Decimal>,
    run_id: &str,
    fence: i64,
    now: i64,
) -> Result<Result<Hold, ReserveRefusal>, Error> {
    in_tx(facade, RESERVATION, || {
        if let Some(row) = key.find(facade, true)? {
            return Ok(Ok(hold_of(&row, false)));
        }
        let Some(amount) = amount.filter(|a| *a >= Decimal::ZERO) else {
            return Ok(Err(ReserveRefusal::NoBound));
        };
        let ids = sorted(budgets);
        if ids.is_empty() {
            return Ok(Err(ReserveRefusal::NoBudget));
        }
        let mut rows = match lock_budgets(facade, &ids)? {
            Ok(rows) => rows,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let mut warn = false;
        for (id, row) in ids.iter().zip(&rows) {
            let t = totals_of(row);
            if t.stopped {
                return Ok(Err(ReserveRefusal::Stopped(id.clone())));
            }
            if text_of(row, "currencyUomId").as_deref() != Some(key.currency.as_str()) {
                return Ok(Err(ReserveRefusal::Currency(id.clone())));
            }
            let start = millis_of(row, "periodStartDate").unwrap_or(i64::MIN);
            let end = millis_of(row, "periodEndDate").unwrap_or(i64::MAX);
            if now < start || now >= end {
                return Ok(Err(ReserveRefusal::Period(id.clone())));
            }
            let used = t.held + t.settled + amount;
            if used > t.limit {
                return Ok(Err(ReserveRefusal::Exhausted(id.clone())));
            }
            warn |= used * Decimal::from(100) >= t.limit * Decimal::from(WARN_PERCENT);
        }
        for row in &mut rows {
            let held = decimal_of(row, "heldAmount").unwrap_or_default() + amount;
            row.set("heldAmount", Value::Decimal(held));
            row.update(facade)?;
        }
        let mut row = facade.make_value(RESERVATION)?;
        row.set("originInstanceId", Value::string(&key.origin));
        row.set("effectId", Value::string(&key.effect));
        row.set("physicalAttemptSeq", Value::I64(key.attempt));
        row.set("chargeKind", Value::string(key.charge.as_str()));
        row.set("currencyUomId", Value::string(&key.currency));
        row.set("budgetId", Value::string(&ids[0]));
        row.set("budgetIds", Value::string(ids.join("\n")));
        row.set("runId", Value::string(run_id));
        row.set("heldAmount", Value::Decimal(amount));
        row.set("fenceGeneration", Value::I64(fence));
        row.set("status", Value::string(State::Reserved.as_str()));
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        Ok(Ok(hold_of(&row, warn)))
    })
}

/// Why a dispatch was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchRefusal {
    NoReservation,
    /// The caller's fence is not the reservation's fence.
    StaleFence,
    /// The reservation is not `reserved`: it was sent, lost or settled.
    NotReserved(State),
    /// The latest restore gate is closed (plan 23 §7.4 rule 12).
    RestoreClosed,
}

/// Commit `dispatched` before send. The caller sends only on `Ok`.
///
/// # Errors
///
/// A database error.
pub fn dispatch(facade: &EntityFacade, key: &Key, fence: i64) -> Result<Result<Hold, DispatchRefusal>, Error> {
    in_tx(facade, RESERVATION, || {
        if !crate::backup::effects_open(facade)? {
            return Ok(Err(DispatchRefusal::RestoreClosed));
        }
        let Some(mut row) = key.find(facade, true)? else {
            return Ok(Err(DispatchRefusal::NoReservation));
        };
        let hold = hold_of(&row, false);
        if hold.fence != fence {
            return Ok(Err(DispatchRefusal::StaleFence));
        }
        if hold.state != State::Reserved {
            return Ok(Err(DispatchRefusal::NotReserved(hold.state)));
        }
        row.set("status", Value::string(State::Dispatched.as_str()));
        row.update(facade)?;
        Ok(Ok(hold_of(&row, false)))
    })
}

/// A dispatched call lost its outcome: the hold becomes `unknown` and stays held.
///
/// # Errors
///
/// A database error, or a reservation that is not `dispatched`.
pub fn lost(facade: &EntityFacade, key: &Key) -> Result<Hold, Error> {
    in_tx(facade, RESERVATION, || {
        let mut row = key.find(facade, true)?.ok_or_else(|| Error::new("no reservation"))?;
        match hold_of(&row, false).state {
            State::Dispatched => {
                row.set("status", Value::string(State::Unknown.as_str()));
                row.update(facade)?;
                Ok(hold_of(&row, false))
            }
            State::Unknown => Ok(hold_of(&row, false)),
            other => Err(Error::new(format!("a {} reservation cannot be lost", other.as_str()))),
        }
    })
}

/// The final evidence for one attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evidence {
    /// The final charge.
    Charged(Decimal),
    /// Proof that the call had no effect: it was never sent, or the provider refused it before work.
    NoEffect,
}

/// Why a settlement was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettleRefusal {
    NoReservation,
    /// A settlement needs a proof reference.
    NoProof,
    /// The hold already settled with other evidence.
    Conflict,
}

/// Settle one attempt once. Returns the hold and whether the charge went over the held bound (then every budget of
/// the hold is stopped).
///
/// # Errors
///
/// A database error.
pub fn settle(
    facade: &EntityFacade,
    key: &Key,
    evidence: &Evidence,
    proof: &str,
    now: i64,
) -> Result<Result<(Hold, bool), SettleRefusal>, Error> {
    in_tx(facade, RESERVATION, || {
        let Some(mut row) = key.find(facade, true)? else {
            return Ok(Err(SettleRefusal::NoReservation));
        };
        if proof.trim().is_empty() {
            return Ok(Err(SettleRefusal::NoProof));
        }
        let hold = hold_of(&row, false);
        let charged = match evidence {
            Evidence::Charged(amount) => *amount,
            Evidence::NoEffect => Decimal::ZERO,
        };
        let target = match evidence {
            Evidence::Charged(_) => State::Settled,
            Evidence::NoEffect => State::Released,
        };
        if !hold.state.held() {
            let same = hold.state == target
                && hold.proof.as_deref() == Some(proof)
                && hold.settled.unwrap_or_default() == charged;
            return Ok(if same {
                Ok((hold, false))
            } else {
                Err(SettleRefusal::Conflict)
            });
        }
        let over = charged > hold.held;
        let ids = hold.budgets.clone();
        let rows = match lock_budgets(facade, &ids)? {
            Ok(rows) => rows,
            Err(_) => return Err(Error::new("a reservation names a budget that is gone")),
        };
        for mut budget in rows {
            let held = decimal_of(&budget, "heldAmount").unwrap_or_default() - hold.held;
            let settled = decimal_of(&budget, "settledAmount").unwrap_or_default() + charged;
            budget.set("heldAmount", Value::Decimal(held.max(Decimal::ZERO)));
            budget.set("settledAmount", Value::Decimal(settled));
            if over {
                budget.set("statusId", Value::string("stopped"));
            }
            budget.update(facade)?;
        }
        row.set("status", Value::string(target.as_str()));
        row.set("settledAmount", Value::Decimal(charged));
        row.set("proofRef", Value::string(proof));
        row.set("settledDate", stamp(now));
        row.update(facade)?;
        Ok(Ok((hold_of(&row, false), over)))
    })
}

/// A person reopens a stopped budget on the control route, optionally with a higher limit.
///
/// # Errors
///
/// A database error, or no such budget.
pub fn reopen(facade: &EntityFacade, budget_id: &str, limit: Option<Decimal>) -> Result<(), Error> {
    in_tx(facade, BUDGET, || {
        let mut row = facade
            .find(BUDGET)?
            .eq("budgetId", Value::string(budget_id))
            .for_update(true)
            .disable_authz()
            .one()?
            .ok_or_else(|| Error::new(format!("no budget {budget_id}")))?;
        row.set("statusId", Value::string("open"));
        if let Some(limit) = limit {
            row.set("limitAmount", Value::Decimal(limit));
        }
        row.update(facade)
    })
}

/// The priced worst case of a model call: `input` prompt tokens, none cached, plus `max_output` tokens. `None` when
/// the rate is missing or lacks an input or output price.
#[must_use]
pub fn worst_case(rate: Option<&Rate>, input: u64, max_output: u64) -> Option<Decimal> {
    let rate = rate?;
    rate.input?;
    rate.output?;
    rate.price(&Tokens {
        input,
        output: max_output,
        ..Tokens::default()
    })
}

/// The largest `max_tokens` a hosted adapter may send so that `input` plus the output stays within `held`. `None`
/// when the rate cannot bound the call; then the paid route stays absent.
#[must_use]
pub fn max_output_tokens(rate: &Rate, held: Decimal, input: u64) -> Option<u64> {
    let input_price = rate.input?;
    let output_price = rate.output.filter(|p| *p > Decimal::ZERO)?;
    let million = Decimal::from(1_000_000);
    let left = held * million - Decimal::from(input) * input_price;
    if left < Decimal::ZERO {
        return Some(0);
    }
    u64::try_from((left / output_price).floor()).ok()
}
