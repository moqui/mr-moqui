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

//! Agent Code: the T3 Code workbench on MR Moqui (plans/agent-code/README.md, guide `docs/ai/Agent-Code.md`). This
//! crate holds the parts with no transport: the command pipeline with its receipts ([`command`]), the change feed the
//! shell stream reads ([`change`]), the effect outbox ([`effect`]), the method scopes ([`scopes`]), the shell snapshot
//! ([`shell`]), the settings ([`settings`]), the environment descriptor ([`environment`]) and the `/agentws` frame
//! protocol ([`ws`]). The typed CLI routes an agent calls in place of a credential: [`egress`]. The harness side: the process host ([`host`]) and the engine seam with its drivers ([`driver`]), and the runs with their mirror and supervisor ([`run`]).
//! The host's `/agentws` route (`crates/moqui-host/src/agentws.rs`) carries the frames.
//!
//! Ported from T3 Code (MIT, see `runtime/components/base/agent-code/NOTICE`). The crate is on moqui-core, which reaches
//! it through the [`moqui_core::extension`] entry below; moqui-host links it under its `code` feature.

pub mod account;
pub mod audit;
pub mod automation;
pub mod backup;
pub mod budget;
pub mod change;
pub mod checkpoint;
pub mod command;
pub mod compute;
pub mod cost;
pub mod cost_compute;
pub mod cost_focus;
pub mod cost_reconcile;
pub mod delegate;
pub mod device;
pub mod device_host;
pub mod driver;
pub mod durable;
pub mod durable_archive;
pub mod durable_entity;
#[cfg(test)]
mod durable_sim;
#[cfg(test)]
mod durable_tests;
pub mod effect;
pub mod egress;
pub mod environment;
pub mod exec;
pub mod host;
pub mod improve;
pub mod kube;
pub mod labnotes;
pub mod landing;
pub mod limits;
pub mod link;
pub mod memory;
pub mod native;
pub mod ops;
pub mod order_key;
pub mod person;
pub mod pr;
pub mod preview;
pub mod record_sign;
pub mod reflink;
pub mod rollout;
pub mod run;
mod run_dataset;
pub mod scopes;
pub(crate) mod services;
pub mod settings;
pub mod shell;
pub mod spec_ledger;
pub mod state_lease;
pub(crate) mod support;
pub mod t3;
pub mod t3import;
pub mod taint;
pub mod thread;
pub mod workroot;
pub mod worktree;
pub mod ws;

/// The `/agentws` protocol version (T3 `orchestrationProtocol`). A client sends it as `protocol=<n>`.
pub const PROTOCOL: u32 = 1;

/// The permission to use Agent Code.
pub const USE_PERMISSION: &str = "AgentCodeUse";
/// The permission to run host processes: terminals, files outside project roots, host ports.
pub const HOST_PERMISSION: &str = "AgentCodeHost";
/// The permission to change the environment: provider instances, policies, server settings, diagnostics.
pub const ADMIN_PERMISSION: &str = "AgentCodeAdmin";

/// The endpoint whose `enabled` is the one switch of Agent Code (plans/agent-code/14-Security.md section 1).
pub const ENDPOINT: &str = "/agentws";

/// Whether Agent Code is on for `factory`: the webroot's `/agentws` endpoint `enabled` is `true`, or `dev` (the
/// default) on a dev instance, read from the running conf at each use. The socket and the descriptor answer only while
/// it is on (as an unknown path while it is off), and every remote-callable `org.moqui.code` service refuses while it
/// is off, so the REST resources and MCP tools built on them are off with it.
#[must_use]
pub fn enabled_on(factory: &moqui_core::context::ExecutionContextFactory) -> bool {
    moqui_core::web::endpoint::endpoint_on(factory, ENDPOINT, "dev")
}

/// [`enabled_on`] for the current execution context's factory; off with no context.
#[must_use]
pub fn switched_on() -> bool {
    moqui_core::context::ExecutionContext::with_current(|ec| enabled_on(ec.factory())).unwrap_or(false)
}

/// The refusal while [`switched_on`] is false.
pub const OFF_MESSAGE: &str = "Agent Code is off on this instance (the webroot endpoint /agentws)";

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: &["code"],
        register_services,
        after_cluster_start,
        before_shutdown,
        terminal_policies,
        ..moqui_core::extension::Extension::EMPTY
    }
}

/// The `thread` terminal kind opens Agent Code threads' work directories (`workroot::TerminalPolicy`).
fn terminal_policies() -> Vec<std::sync::Arc<dyn moqui_core::terminal::ThreadTerminalPolicy>> {
    vec![std::sync::Arc::new(workroot::TerminalPolicy)]
}

fn register_services(
    map: &mut std::collections::BTreeMap<&'static str, moqui_core::extension::RustServiceFn>,
) -> Result<(), String> {
    services::register(map)
}

/// Once the member has its cluster id: name the node for the harness sessions and recover the sessions it left open
/// at a restart (`run::recovery`).
fn after_cluster_start(factory: &moqui_core::context::ExecutionContextFactory) {
    let node = moqui_core::cluster::instance_id(factory).unwrap_or_default();
    run::recovery::set_node(&node);
    let Some(facade) = factory.entity() else {
        return;
    };
    if !moqui_core::entity::info::is_entity_defined(&facade, run::SESSION) {
        return;
    }
    // Only boot may reconcile this node's abandoned sessions. Later ticks must prove
    // lease expiry before recovery, even for a session that belongs to another node.
    factory.service_pools().add_workflow_recovery("agent-code", |factory| {
        if !enabled_on(factory) {
            return;
        }
        let Some(facade) = factory.entity() else {
            return;
        };
        let continue_after = settings::server_value(&facade, "continueThreadsAfterServerUpdate")
            .as_bool()
            .unwrap_or(true);
        let now = moqui_core::cluster::db_now(&facade);
        match run::recovery::recover_expired(&facade, run::recovery::node(), continue_after, now) {
            Ok(report) if report == run::recovery::Report::default() => {}
            Ok(report) => tracing::info!("agent code: expired harness runs recovered: {report:?}"),
            Err(err) => tracing::error!("agent code: expired harness runs could not be recovered: {err}"),
        }
    });
    if !enabled_on(factory) {
        return;
    }
    let continue_after = settings::server_value(&facade, "continueThreadsAfterServerUpdate")
        .as_bool()
        .unwrap_or(true);
    match run::recovery::recover(&facade, &node, continue_after) {
        Ok(report) if report == run::recovery::Report::default() => {}
        Ok(report) => tracing::info!("agent code: harness sessions recovered after the restart: {report:?}"),
        Err(err) => tracing::error!("agent code: the harness sessions were not recovered: {err}"),
    }
}

/// At shutdown: stop the live harness sessions, so no child process outlives the server.
fn before_shutdown(_factory: &moqui_core::context::ExecutionContextFactory) {
    if let Some(supervisor) = run::supervisor::installed() {
        supervisor.stop_all();
    }
}

#[cfg(test)]
mod audit_tests;
#[cfg(test)]
mod backup_tests;
#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod cost_compute_tests;
#[cfg(test)]
mod cost_focus_tests;
#[cfg(test)]
mod cost_reconcile_tests;
#[cfg(test)]
mod device_host_tests;
#[cfg(test)]
mod device_tests;
#[cfg(test)]
mod improve_tests;
#[cfg(test)]
mod landing_tests;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod parity_tests;
#[cfg(test)]
mod preview_tests;
#[cfg(test)]
mod record_sign_tests;
#[cfg(all(test, unix))]
mod reflink_tests;
#[cfg(test)]
mod rollout_tests;
#[cfg(test)]
mod taint_tests;
