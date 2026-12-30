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

//! Usage (plan 08 §11, P8s): daily token history per host, driver, model and provider account; retention; a
//! summary scoped to the caller's own accounts; and continuation of a run stopped by a usage limit.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{Refusal, PROVIDER_ACCOUNT, RUN, USAGE_DAILY};
use crate::support::{in_tx, int_of, millis_of, text_of};

const DAY_MS: i64 = 86_400_000;
const TOKEN_FIELDS: [&str; 5] = [
    "inputTokens",
    "cachedInputTokens",
    "cacheWriteTokens",
    "outputTokens",
    "reasoningTokens",
];

/// The account key of a provider account: the provider instance and the user it signs in for.
#[must_use]
pub fn account_key(provider_instance_id: &str, user: &str) -> String {
    format!("{provider_instance_id}:{user}")
}

/// One imported day.
#[derive(Debug, Clone)]
pub struct Day<'a> {
    /// `YYYY-MM-DD`.
    pub date: &'a str,
    pub host_instance_id: &'a str,
    pub driver: &'a str,
    pub model: &'a str,
    pub account_key: &'a str,
    /// In the order of [`TOKEN_FIELDS`].
    pub tokens: [i64; 5],
    pub cost: Option<f64>,
}

fn day_millis(text: &str) -> Option<i64> {
    if let Ok(millis) = text.parse::<i64>() {
        return Some(millis);
    }
    let date = moqui_lib::object::parse_date(text)?;
    moqui_lib::object::to_plain_string(&Value::Date(date)).parse().ok()
}

fn row_day(row: &EntityValue) -> Option<i64> {
    text_of(row, "usageDate").and_then(|t| day_millis(&t))
}

fn retention_days(facade: &EntityFacade) -> i64 {
    crate::settings::server_value(facade, "usageHistoryRetentionDays")
        .as_i64()
        .unwrap_or(92)
        .clamp(1, 3650)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub written: usize,
    pub pruned: usize,
}

/// Write imported days (a repeated day replaces the stored one) and delete days older than the retention.
///
/// # Errors
///
/// A database error.
pub fn import_daily(facade: &EntityFacade, days: &[Day<'_>], now: i64) -> Result<Result<Imported, Refusal>, Error> {
    let cutoff = now - retention_days(facade) * DAY_MS;
    for day in days {
        if moqui_lib::object::parse_date(day.date).is_none() || day.tokens.iter().any(|t| *t < 0) {
            return Ok(Err(Refusal::Invalid("day")));
        }
    }
    in_tx(facade, USAGE_DAILY, || {
        let mut written = 0;
        for day in days.iter().filter(|d| day_millis(d.date).is_some_and(|m| m >= cutoff)) {
            let date = Value::Date(moqui_lib::object::parse_date(day.date).unwrap_or_default());
            let found = facade
                .find(USAGE_DAILY)?
                .eq("usageDate", date.clone())
                .eq("hostInstanceId", Value::string(day.host_instance_id))
                .eq("driverEnumId", Value::string(day.driver))
                .eq("model", Value::string(day.model))
                .eq("accountKey", Value::string(day.account_key))
                .for_update(true)
                .disable_authz()
                .one()?;
            let (mut row, fresh) = match found {
                Some(row) => (row, false),
                None => (facade.make_value(USAGE_DAILY)?, true),
            };
            row.set("usageDate", date);
            row.set("hostInstanceId", Value::string(day.host_instance_id));
            row.set("driverEnumId", Value::string(day.driver));
            row.set("model", Value::string(day.model));
            row.set("accountKey", Value::string(day.account_key));
            for (field, value) in TOKEN_FIELDS.iter().zip(day.tokens) {
                row.set(*field, Value::I64(value));
            }
            match day.cost {
                Some(cost) => {
                    row.set("cost", Value::F64(cost));
                    row.set("costSourceEnumId", Value::string("providerReported"));
                }
                None => {
                    row.set("cost", Value::Null);
                    row.set("costSourceEnumId", Value::string("unpriced"));
                }
            }
            row.set("sourceStatus", Value::string("imported"));
            if fresh {
                row.create(facade)?;
            } else {
                row.update(facade)?;
            }
            written += 1;
        }
        let old = facade.find(USAGE_DAILY)?.disable_authz().list()?.into_values();
        let mut pruned = 0;
        for row in old.into_iter().filter(|r| row_day(r).is_some_and(|m| m < cutoff)) {
            row.delete(facade)?;
            pruned += 1;
        }
        Ok(Ok(Imported { written, pruned }))
    })
}

/// The account keys a user may see.
fn own_accounts(facade: &EntityFacade, user: &str) -> Result<Vec<String>, Error> {
    let rows = facade
        .find(PROVIDER_ACCOUNT)?
        .eq("userId", Value::string(user))
        .disable_authz()
        .list()?
        .into_values();
    Ok(rows
        .iter()
        .filter_map(|r| text_of(r, "providerInstanceId"))
        .map(|p| account_key(&p, user))
        .collect())
}

/// Totals by model since `from_ms`: tokens, cost and the cost per million tokens. A user sees only their own
/// accounts; an admin sees all.
///
/// # Errors
///
/// A database error.
pub fn summary(facade: &EntityFacade, user: &str, admin: bool, from_ms: i64) -> Result<Vec<serde_json::Value>, Error> {
    let accounts = own_accounts(facade, user)?;
    let rows = facade
        .find(USAGE_DAILY)?
        .order_by("model", false)
        .disable_authz()
        .list()?
        .into_values();
    let mut by_model: std::collections::BTreeMap<String, ([i64; 5], f64, bool)> = std::collections::BTreeMap::new();
    for row in rows {
        let key = text_of(&row, "accountKey").unwrap_or_default();
        if !admin && !accounts.contains(&key) {
            continue;
        }
        if row_day(&row).is_none_or(|m| m < from_ms) {
            continue;
        }
        let entry = by_model
            .entry(text_of(&row, "model").unwrap_or_default())
            .or_insert(([0; 5], 0.0, true));
        for (slot, field) in entry.0.iter_mut().zip(TOKEN_FIELDS) {
            *slot += int_of(&row, field).unwrap_or_default();
        }
        match text_of(&row, "cost").and_then(|c| c.parse::<f64>().ok()) {
            Some(cost) => entry.1 += cost,
            None => entry.2 = false,
        }
    }
    Ok(by_model
        .into_iter()
        .map(|(model, (tokens, cost, priced))| {
            let total: i64 = tokens.iter().sum();
            #[allow(clippy::cast_precision_loss)]
            let rate = (priced && total > 0).then(|| cost * 1_000_000.0 / total as f64);
            json!({
                "model": model,
                "inputTokens": tokens[0],
                "cachedInputTokens": tokens[1],
                "cacheWriteTokens": tokens[2],
                "outputTokens": tokens[3],
                "reasoningTokens": tokens[4],
                "cost": priced.then_some(cost),
                "costPerMillionTokens": rate,
            })
        })
        .collect())
}

/// Continue a run that a usage limit stopped, once the limit has reset. The command ID is fixed by the stopped run,
/// so a retry starts one continuation. Returns the new run's ID.
///
/// # Errors
///
/// A database error.
pub fn continuation(
    facade: &EntityFacade,
    user: &str,
    run_id: &str,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    let Some(run) = facade
        .find(RUN)?
        .eq("agentRunId", Value::string(run_id))
        .disable_authz()
        .one()?
    else {
        return Ok(Err(Refusal::NotFound));
    };
    if text_of(&run, "userId").as_deref() != Some(user) {
        return Ok(Err(Refusal::Forbidden));
    }
    let Some(reset) = millis_of(&run, "limitResetDate") else {
        return Ok(Err(Refusal::Invalid("limit")));
    };
    if reset > now {
        return Ok(Err(Refusal::NotYet));
    }
    let command = json!({
        "type": "message.dispatch",
        "commandId": format!("cont-{run_id}"),
        "threadId": text_of(&run, "conversationId"),
        "text": "Continue from where the usage limit stopped you.",
        "dispatchMode": "queue_after_active",
    });
    let receipt = match crate::command::dispatch(facade, user, &command, false) {
        Ok(receipt) => receipt,
        Err(_) => return Ok(Err(Refusal::Conflict)),
    };
    let next = receipt.result["runId"].as_str().unwrap_or_default().to_string();
    in_tx(facade, RUN, || {
        if let Some(mut row) = facade
            .find(RUN)?
            .eq("agentRunId", Value::string(&next))
            .for_update(true)
            .disable_authz()
            .one()?
        {
            if text_of(&row, "continuationOfRunId").is_none() {
                row.set("continuationOfRunId", Value::string(run_id));
                row.set("continuationKindEnumId", Value::string("limitReset"));
                row.update(facade)?;
            }
        }
        Ok(())
    })?;
    Ok(Ok(next))
}
