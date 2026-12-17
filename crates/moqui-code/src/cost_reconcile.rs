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

//! Reconcile and fix (plan 18 §6 steps 3, 4 and 6).
//!
//! - [`daily_token_check`] sums `LlmCall.cost` of one API workspace for one UTC day, per currency, and compares the
//!   sum with the provider's cost API ([`BillingSource`]). A difference over 3% of the bill raises an alert.
//! - [`reconcile`] is the shared step: the daily cloud check (5%) and the split check (5%) call it with their own sums.
//! - Every non-zero difference is upserted as one `AgentCostAdjustment` row, keyed by kind, billing scope, interval,
//!   currency and bill revision. A check run again for the same revision updates that row; a new revision adds a
//!   row and marks the rows of older revisions of that key `supersededDate`, so a reader sums only current rows.
//!   Closed amounts are not changed: the adjustment is a separate line.
//! - The alert is a `cost.recon.alert` change row in the same transaction.
//!
//! The API workspace of a call is its `endpointId`.

use std::collections::BTreeMap;

use moqui_core::entity::EntityFacade;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use rust_decimal::Decimal;
use serde_json::json;

use crate::change::{self, ChangeSpec};
use crate::cost::{decimal_of, LLM_CALL};
use crate::support::{in_tx, stamp, text_of};

pub(crate) const ADJUSTMENT: &str = "moqui.agent.code.AgentCostAdjustment";

/// One UTC day in milliseconds.
pub const DAY_MS: i64 = 86_400_000;

/// The kinds of check, with their alert thresholds in percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Token,
    Cloud,
    Split,
}

impl Check {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::Cloud => "cloud",
            Self::Split => "split",
        }
    }

    /// The alert threshold in percent of the bill.
    #[must_use]
    pub fn threshold(self) -> Decimal {
        match self {
            Self::Token => Decimal::new(3, 0),
            Self::Cloud | Self::Split => Decimal::new(5, 0),
        }
    }
}

/// One line of a provider bill for a scope and interval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillLine {
    pub currency: String,
    pub amount: Decimal,
    /// The bill revision; a corrected bill has a new one.
    pub revision: String,
}

/// A provider cost API (the Anthropic Usage and Cost API, a cloud bill export).
pub trait BillingSource {
    /// The bill lines of `scope` for `[from_ms, thru_ms)`.
    ///
    /// # Errors
    ///
    /// The source is not reachable or refuses.
    fn lines(&self, scope: &str, from_ms: i64, thru_ms: i64) -> Result<Vec<BillLine>, String>;
}

/// The result for one currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub currency: String,
    pub ours: Decimal,
    pub billed: Decimal,
    /// `billed - ours`: the adjustment amount.
    pub difference: Decimal,
    /// The difference in percent of the bill, rounded to 2 places. `None` when the bill is zero.
    pub percent: Option<Decimal>,
    pub alert: bool,
    /// The adjustment row, when the difference is not zero.
    pub adjustment_id: Option<String>,
}

/// The `LlmCall` cost of `scope` (an endpoint) in `[from_ms, thru_ms)`, per currency. Calls with no cost are left out.
///
/// # Errors
///
/// A database error.
pub fn token_sums(
    facade: &EntityFacade,
    scope: &str,
    from_ms: i64,
    thru_ms: i64,
) -> Result<BTreeMap<String, Decimal>, Error> {
    let rows = facade
        .find(LLM_CALL)?
        .eq("llmEndpointId", Value::string(scope))
        .condition(Condition::greater_equal("startDate", stamp(from_ms)))
        .condition(Condition::less("startDate", stamp(thru_ms)))
        .disable_authz()
        .list()?;
    let mut sums = BTreeMap::new();
    for row in rows.iter() {
        let (Some(amount), Some(currency)) = (decimal_of(row, "cost"), text_of(row, "currencyUomId")) else {
            continue;
        };
        *sums.entry(currency).or_insert(Decimal::ZERO) += amount;
    }
    Ok(sums)
}

/// The daily token check of one API workspace for the UTC day that starts at `day_ms`.
///
/// # Errors
///
/// A database error, or the cost API failed (nothing is written then).
pub fn daily_token_check(
    facade: &EntityFacade,
    source: &dyn BillingSource,
    scope: &str,
    day_ms: i64,
    now: i64,
) -> Result<Vec<Finding>, Error> {
    let day = day_ms - day_ms.rem_euclid(DAY_MS);
    let lines = source
        .lines(scope, day, day + DAY_MS)
        .map_err(|e| Error::new(format!("the cost API failed for {scope}: {e}")))?;
    let ours = token_sums(facade, scope, day, day + DAY_MS)?;
    reconcile(facade, Check::Token, scope, (day, day + DAY_MS), &ours, &lines, now)
}

/// Compare `ours` with the bill `lines` per currency, upsert adjustments and raise alerts, in one transaction. A
/// currency on only one side counts as zero on the other. Two lines of one currency must share a revision.
///
/// # Errors
///
/// A database error, or bill lines of one currency with two revisions.
pub fn reconcile(
    facade: &EntityFacade,
    check: Check,
    scope: &str,
    interval: (i64, i64),
    ours: &BTreeMap<String, Decimal>,
    lines: &[BillLine],
    now: i64,
) -> Result<Vec<Finding>, Error> {
    let mut billed: BTreeMap<String, (Decimal, String)> = BTreeMap::new();
    for line in lines {
        let entry = billed
            .entry(line.currency.clone())
            .or_insert((Decimal::ZERO, line.revision.clone()));
        if entry.1 != line.revision {
            return Err(Error::new(format!(
                "the bill of {scope} has {} lines in two revisions",
                line.currency
            )));
        }
        entry.0 += line.amount;
    }
    let mut currencies: Vec<&String> = ours.keys().chain(billed.keys()).collect();
    currencies.sort();
    currencies.dedup();
    in_tx(facade, ADJUSTMENT, || {
        let mut out = Vec::new();
        for currency in &currencies {
            let mine = ours.get(*currency).copied().unwrap_or(Decimal::ZERO);
            let (bill, revision) = billed
                .get(*currency)
                .cloned()
                .unwrap_or((Decimal::ZERO, "none".to_owned()));
            let difference = (bill - mine).normalize();
            let percent = (!bill.is_zero()).then(|| (difference.abs() * Decimal::ONE_HUNDRED / bill.abs()).round_dp(2));
            let alert = percent.map_or(!difference.is_zero(), |p| p > check.threshold());
            let adjustment_id = if difference.is_zero() {
                None
            } else {
                Some(upsert(
                    facade, check, scope, interval, currency, &revision, mine, bill, difference, now,
                )?)
            };
            if alert {
                change::append(
                    facade,
                    &ChangeSpec {
                        change_type: "cost.recon.alert".into(),
                        conversation_id: None,
                        project_id: None,
                        user_id: None,
                        payload: json!({
                            "check": check.as_str(),
                            "scope": scope,
                            "fromMs": interval.0,
                            "thruMs": interval.1,
                            "currency": currency,
                            "ours": mine.to_string(),
                            "billed": bill.to_string(),
                            "percent": percent.map(|p| p.to_string()),
                            "adjustmentId": adjustment_id,
                        }),
                    },
                )?;
            }
            out.push(Finding {
                currency: (*currency).clone(),
                ours: mine,
                billed: bill,
                difference,
                percent,
                alert,
                adjustment_id,
            });
        }
        Ok(out)
    })
}

#[allow(clippy::too_many_arguments)]
fn upsert(
    facade: &EntityFacade,
    check: Check,
    scope: &str,
    interval: (i64, i64),
    currency: &str,
    revision: &str,
    ours: Decimal,
    billed: Decimal,
    difference: Decimal,
    now: i64,
) -> Result<String, Error> {
    let found = facade
        .find(ADJUSTMENT)?
        .eq("checkKind", Value::string(check.as_str()))
        .eq("billingScope", Value::string(scope))
        .eq("fromDate", stamp(interval.0))
        .eq("currencyUomId", Value::string(currency))
        .eq("billRevision", Value::string(revision))
        .for_update(true)
        .disable_authz()
        .one()?;
    let (mut row, fresh) = match found {
        Some(row) => (row, false),
        None => {
            let mut row = facade.make_value(ADJUSTMENT)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("checkKind", Value::string(check.as_str()));
            row.set("billingScope", Value::string(scope));
            row.set("fromDate", stamp(interval.0));
            row.set("thruDate", stamp(interval.1));
            row.set("currencyUomId", Value::string(currency));
            row.set("billRevision", Value::string(revision));
            row.set("createdDate", stamp(now));
            (row, true)
        }
    };
    row.set("amount", Value::Decimal(difference));
    row.set("ourAmount", Value::Decimal(ours));
    row.set("billedAmount", Value::Decimal(billed));
    row.set("reason", Value::string(format!("{} check difference", check.as_str())));
    row.set("lastUpdatedDate", stamp(now));
    let id = text_of(&row, "adjustmentId").unwrap_or_default();
    if fresh {
        let older = facade
            .find(ADJUSTMENT)?
            .eq("checkKind", Value::string(check.as_str()))
            .eq("billingScope", Value::string(scope))
            .eq("fromDate", stamp(interval.0))
            .eq("currencyUomId", Value::string(currency))
            .for_update(true)
            .disable_authz()
            .list()?;
        for old in older.iter() {
            if text_of(old, "supersededDate").is_none() {
                let mut old = old.clone();
                old.set("supersededDate", stamp(now));
                old.update(facade)?;
            }
        }
    }
    if fresh {
        row.create(facade)?;
    } else {
        row.update(facade)?;
    }
    Ok(id)
}
