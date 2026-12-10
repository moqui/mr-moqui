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

//! DE1 durable cutover bridge (`IP-2.5`, plan 28 §6 `DE-CUTOVER`).
//!
//! Atomically binds an `AgentRun` to a `moqui.service.job.ServiceJobRun` via `EntityStore` (`moqui-core`), stamping
//! `AgentRun.durableJobRunId` so [`super::lease::claim`] permanently refuses to claim the run under the legacy
//! non-durable lease path (zero dual execution).

use moqui_core::entity::EntityFacade;
use moqui_core::service::durable::{canonical_hash, utc_day, NewRun, Receipt, Refusal, Reuse, StartRequest, Store};
use moqui_core::service::durable_entity::EntityStore;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::Value as Json;

use super::{is_terminal, RUN};
use crate::support::{in_tx, text_of};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindError {
    MissingRun,
    TerminalRun,
    AlreadyBound(String),
    DurableRefused(Refusal),
    Db(String),
}

#[derive(Debug, Clone)]
pub struct DurableBindSpec<'a> {
    pub origin_cell: &'a str,
    pub run_id: &'a str,
    pub service_name: &'a str,
    pub coordinator_digest: &'a str,
    pub scope: &'a str,
    pub request_key: &'a str,
    pub params: Json,
    pub now_ms: i64,
}

/// Bind an `AgentRun` to a durable `ServiceJobRun` (`DE-CUTOVER`).
///
/// 1. Starts (or idempotently reuses by `request_key`) the durable run in `EntityStore`.
/// 2. Locks `AgentRun` and records `durableJobRunId` so legacy `run::lease::claim` can never claim it.
pub fn bind_durable_run(facade: &EntityFacade, spec: DurableBindSpec<'_>) -> Result<Receipt, BindError> {
    let mut store = EntityStore::new(facade.clone(), spec.origin_cell);
    store.set_clock(spec.now_ms);
    let key_day = spec
        .request_key
        .split_once(':')
        .map_or_else(|| utc_day(spec.now_ms), |(d, _)| d.to_owned());
    let input_hash = canonical_hash(&spec.params);
    let new_run = NewRun {
        request: StartRequest {
            service: spec.service_name.to_owned(),
            scope: spec.scope.to_owned(),
            business_key: spec.run_id.to_owned(),
            request_key: spec.request_key.to_owned(),
            params: spec.params,
            deadline: None,
            retry_base_ms: None,
            reuse: Reuse::FailedOnly,
        },
        digest: spec.coordinator_digest.to_owned(),
        input_hash,
        key_day,
        parent: None,
        continued_from: None,
    };
    let receipt = store.start(new_run).map_err(BindError::DurableRefused)?;

    in_tx(facade, RUN, || {
        let Some(mut row) = facade
            .find(RUN)?
            .eq("runId", Value::string(spec.run_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(BindError::MissingRun));
        };
        if is_terminal(&text_of(&row, "statusId").unwrap_or_default()) {
            return Ok(Err(BindError::TerminalRun));
        }
        if let Some(existing) = text_of(&row, "durableJobRunId") {
            if existing != receipt.job_run_id {
                return Ok(Err(BindError::AlreadyBound(existing)));
            }
            return Ok(Ok(receipt.clone()));
        }
        row.set("durableJobRunId", Value::string(&receipt.job_run_id));
        row.update(facade)?;
        Ok(Ok(receipt.clone()))
    })
    .map_err(|e| BindError::Db(e.to_string()))?
}

/// Returns the bound `ServiceJobRun.jobRunId`, if this `AgentRun` has been cut over to durable execution.
pub fn durable_job_run_id(facade: &EntityFacade, run_id: &str) -> Result<Option<String>, Error> {
    let Some(row) = facade
        .find(RUN)?
        .eq("runId", Value::string(run_id))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    Ok(text_of(&row, "durableJobRunId"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{lease, WORKING};
    use crate::shell::CONVERSATION;
    use moqui_core::service::durable::utc_day;
    use serde_json::json;

    #[test]
    fn de_cutover_binds_durable_run_and_excludes_legacy_lease() {
        let facade = crate::state_lease::tests::facade();

        let mut conv = facade.make_value(CONVERSATION).unwrap();
        conv.set("conversationId", Value::string("conv-de1"));
        conv.set("title", Value::string("DE1 cutover test"));
        conv.create(&facade).unwrap();

        let mut run = facade.make_value(RUN).unwrap();
        run.set("runId", Value::string("run-de1"));
        run.set("conversationId", Value::string("conv-de1"));
        run.set("statusId", Value::string(WORKING));
        run.create(&facade).unwrap();

        let now = 1_800_000_000_000;
        let req_key = format!("{}:cutover-1", utc_day(now));
        let receipt = bind_durable_run(
            &facade,
            DurableBindSpec {
                origin_cell: "cell-lab",
                run_id: "run-de1",
                service_name: "org.moqui.code.AgentRunServices.run#AgentTurn",
                coordinator_digest: "sha256:coord-v1",
                scope: "project:p1",
                request_key: &req_key,
                params: json!({"runId": "run-de1"}),
                now_ms: now,
            },
        )
        .unwrap();

        assert_eq!(
            durable_job_run_id(&facade, "run-de1").unwrap().as_deref(),
            Some(receipt.job_run_id.as_str())
        );

        // Idempotent retry with the same request key returns the exact same receipt.
        let receipt2 = bind_durable_run(
            &facade,
            DurableBindSpec {
                origin_cell: "cell-lab",
                run_id: "run-de1",
                service_name: "org.moqui.code.AgentRunServices.run#AgentTurn",
                coordinator_digest: "sha256:coord-v1",
                scope: "project:p1",
                request_key: &req_key,
                params: json!({"runId": "run-de1"}),
                now_ms: now + 1_000,
            },
        )
        .unwrap();
        assert_eq!(receipt, receipt2);

        // Legacy non-durable lease claim MUST refuse this run (zero dual execution).
        assert_eq!(lease::claim(&facade, "run-de1", "node-a", 60_000, now).unwrap(), None);
    }
}
