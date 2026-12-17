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

//! What a run spent by model, its workers' runs included: the calls of the log (`LlmCall`), where the side calls of a run
//! (a summary, the judge of Auto-approve) are too, else the run's steps (a run an external harness works logs none).

use std::collections::BTreeMap;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use rust_decimal::Decimal;

use super::RUN;
use crate::{decimal_of, int_of, text_of};

/// What the calls of one model spent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spend {
    pub calls: u64,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// At the prices of the model's row; 0 for a model with none.
    pub cost: Decimal,
}

impl Spend {
    /// `other`'s added.
    pub fn add(&mut self, other: &Spend) {
        self.calls += other.calls;
        self.input += other.input;
        self.cached += other.cached;
        self.output += other.output;
        self.cost += other.cost;
    }

    fn of(row: &EntityValue) -> Self {
        let count = |field: &str| int_of(row, field).and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
        Self {
            calls: 1,
            input: count("inputTokens"),
            cached: count("cachedInputTokens"),
            output: count("outputTokens"),
            cost: decimal_of(row, "cost").unwrap_or_default(),
        }
    }
}

/// What `run_id` and its workers' runs spent, by model id.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn by_model(facade: &EntityFacade, run_id: &str) -> Result<BTreeMap<String, Spend>, Error> {
    let mut runs = vec![run_id.to_string()];
    runs.extend(
        facade
            .find(RUN)?
            .eq("parentRunId", Value::string(run_id))
            .disable_authz()
            .list()?
            .values()
            .iter()
            .filter_map(|row| text_of(row, "agentRunId")),
    );
    let mut spent: BTreeMap<String, Spend> = BTreeMap::new();
    for entity in ["moqui.llm.LlmCall", "moqui.agent.AgentRunStep"] {
        if runs.is_empty() {
            break;
        }
        let ids = runs.iter().map(Value::string).collect();
        let rows = facade
            .find(entity)?
            .condition(Condition::is_in("agentRunId", ids))
            .disable_authz()
            .list()?;
        for row in rows.values() {
            if let Some(model) = text_of(row, "modelId") {
                spent.entry(model).or_default().add(&Spend::of(row));
            }
        }
        runs.retain(|run| {
            !rows
                .values()
                .iter()
                .any(|row| text_of(row, "agentRunId").as_ref() == Some(run))
        });
    }
    Ok(spent)
}
