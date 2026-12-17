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
//! The model that judges, loaded before it is needed where it is a built-in one of this server: a load takes longer than a
//! judgment may. [`begin`] starts it in the background as a run begins to work in Auto-approve and as its user turns the
//! mode on. [`wait`] has a judgment wait for it. The model is the one [`judge::target`] names, the load is the engine's
//! one for all ([`crate::local::LocalEngine::load`]), by the rules of room a call has, and the model stays for its usual
//! idle time.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_core::context::{framework_thread, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_lib::sync::lock;
use serde_json::json;

use super::judge;
use crate::local::{self, Call, LocalEngine, LocalError};
use crate::registry::{Registry, Target};
use crate::run::context::TurnContext;
use crate::run::model::of_run;
use crate::run::{last_run, quietly, AgentDef, RunRow};

/// The models a load was begun for here that has not ended.
static BEGUN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// One of [`BEGUN`], until it is dropped.
struct Begun(String);

impl Drop for Begun {
    fn drop(&mut self) {
        lock(&BEGUN).remove(&self.0);
    }
}

/// The engine of `target`, a built-in model of this server that is not in memory.
fn out_of_memory(target: &Target) -> Option<&'static dyn LocalEngine> {
    let engine = local::is_local(target)
        .then(|| local::engine_for(&target.model).ok())
        .flatten()?;
    (!engine.in_memory(&target.model)).then_some(engine)
}

/// Begin to load the model that judges the acts of `run`, a run of `agent` that works with the model `own`. Nothing waits for
/// it, and a failure is a line in the log. Not where it would take the place of `own`, which the run needs first.
pub(crate) fn begin(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    registry: &Registry,
    run: &RunRow,
    agent: &AgentDef,
    own: &Target,
) {
    // why there is none is said as it judges
    let Ok((target, _)) = judge::target(facade, registry, run, agent) else {
        return;
    };
    if !local::is_local(&target) || !lock(&BEGUN).insert(target.model.name.clone()) {
        return;
    }
    let begun = Begun(target.model.name.clone());
    let beside = local::is_local(own) && own.model.name != target.model.name;
    let within = Duration::from_secs(u64::from(
        crate::facade(factory).conf().auto_approve.load_timeout_seconds.max(1),
    ));
    let body = framework_thread(move || {
        let _begun = begun;
        let Some(engine) = out_of_memory(&target) else {
            return;
        };
        if beside && !engine.fits_beside(&target.model) {
            return;
        }
        if let Err(error) = engine.load(&target.model, &Call::within(within)) {
            tracing::warn!("the model that judges in Auto-approve did not load ahead: {error}");
        }
    });
    if let Err(error) = std::thread::Builder::new()
        .name("llm-judge-load".to_string())
        .spawn(body)
    {
        tracing::warn!("the model that judges in Auto-approve did not load ahead: {error}");
    }
}

/// [`begin`] for a conversation of `agent` that was put in Auto-approve, by its last run; one with none yet begins it with
/// its first.
pub(crate) fn begin_for(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    conversation_id: &str,
    agent: &AgentDef,
) {
    let Ok(Some(last)) = quietly(|| last_run(facade, conversation_id)) else {
        return;
    };
    let registry = crate::facade(factory).registry(facade);
    if let Ok((own, _)) = of_run(&registry, facade, agent, &last) {
        begin(factory, facade, &registry, &last, agent, &own);
    }
}

/// Wait until `target` is in memory, at most `seconds`, its user told meanwhile (`auto.loading`).
///
/// # Errors
///
/// Why it cannot judge: it still loads.
pub(super) fn wait(ctx: &mut TurnContext<'_>, target: &Target, seconds: u32) -> Result<(), String> {
    let Some(engine) = out_of_memory(target) else {
        return Ok(());
    };
    let tell = |ctx: &mut TurnContext<'_>, loading: bool| {
        let told = json!({"toolCallId": ctx.call.tool_call_id, "loading": loading});
        ctx.events.live("auto.loading", told);
    };
    tell(ctx, true);
    let cancel = ctx.cancel.clone();
    let within = Duration::from_secs(u64::from(seconds.max(1)));
    let call = Call::new(Some(std::time::Instant::now() + within), Some(&cancel));
    let loaded = engine.load(&target.model, &call);
    tell(ctx, false);
    match loaded {
        Err(LocalError::Timeout(_)) => Err(format!(
            "the model that judges was still loading after {seconds} seconds"
        )),
        Err(LocalError::Canceled(_)) => Err("the run was stopped".to_string()),
        // the call itself says what is wrong
        _ => Ok(()),
    }
}
