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
//! judgment may. [`begin`] starts it as a step of a run in Auto-approve begins and as its user turns the mode on, and
//! [`wait`] has a judgment wait for it. The load is always in a thread of its own, so a judgment that waits keeps its limit and
//! stops with its run. It ends with the model warm: the opening of every judgment ([`Opening`]) has run on it, so what a GPU does
//! at a model's first call is done and the prompt that long is in the cache. The model is the one [`judge::target`] names, the load is the engine's one for all
//! ([`crate::local::LocalEngine::load`]), by the rules of room a call has, and the model stays for its usual idle time.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{framework_thread, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::user::as_user;
use moqui_lib::error::Error;
use moqui_lib::sync::{lock, wait_timeout};
use serde_json::json;

use super::{judge, shown};
use crate::conf::ReasoningLevel;
use crate::local::{self, Call, LocalEngine};
use crate::provider::{self, CallOptions, CancelToken, Finish};
use crate::registry::{Registry, Target};
use crate::run::context::TurnContext;
use crate::run::model::of_run;
use crate::run::{last_run, quietly, AgentDef, RunRow};
use crate::usage::CallSource;

/// How long after a load failed none is begun ahead.
const AGAIN_AFTER: Duration = Duration::from_secs(300);
/// How often a judgment that waits looks whether its run was stopped.
const POLL: Duration = Duration::from_millis(50);

/// The loads of this process, by model.
struct Loads {
    /// Those that run.
    begun: BTreeSet<String>,
    /// When one last failed, where none succeeded since.
    failed: BTreeMap<String, Instant>,
}

static LOADS: Mutex<Loads> = Mutex::new(Loads {
    begun: BTreeSet::new(),
    failed: BTreeMap::new(),
});
/// One of [`Loads::begun`] ended.
static ENDED: Condvar = Condvar::new();

/// One of [`Loads::begun`], until it is dropped.
struct Begun(String);

impl Drop for Begun {
    fn drop(&mut self) {
        lock(&LOADS).begun.remove(&self.0);
        ENDED.notify_all();
    }
}

/// The engine of `target`, a built-in model of this server that is not in memory.
fn out_of_memory(target: &Target) -> Option<&'static dyn LocalEngine> {
    let engine = local::is_local(target)
        .then(|| local::engine_for(&target.model).ok())
        .flatten()?;
    (!engine.in_memory(&target.model)).then_some(engine)
}

/// Whether a load of `target` runs.
fn running(target: &Target) -> bool {
    lock(&LOADS).begun.contains(&target.model.name)
}

/// What the judgments of a conversation begin with ([`shown::opening`]), run as its user: what a model keeps of a prompt is
/// one user's.
pub(super) struct Opening {
    factory: Arc<ExecutionContextFactory>,
    conversation_id: String,
    user_id: String,
    reasoning: ReasoningLevel,
}

impl Opening {
    pub(super) fn of(
        factory: &Arc<ExecutionContextFactory>,
        run: &RunRow,
        user_id: &str,
        reasoning: ReasoningLevel,
    ) -> Self {
        Self {
            factory: Arc::clone(factory),
            conversation_id: run.conversation_id.clone(),
            user_id: user_id.to_string(),
            reasoning,
        }
    }

    /// Run it on `target` until `until`: no judgment, so in no one's quota and with no `LlmCall`. One that fails leaves
    /// the first judgment slower, no more.
    fn run(&self, target: &Target, until: Instant) {
        let ctx = self.factory.new_context();
        let _entered = ctx.enter();
        let reply = as_user(&self.user_id, || -> Result<Finish, Error> {
            let llm = crate::facade(&self.factory);
            let conf = llm.conf();
            let environment = conf.auto_approve.environment.as_deref();
            let place = shown::place(&self.conversation_id, &self.user_id, environment);
            let Some(mut asked) = shown::opening(&shown::policy(&self.factory)?, place, self.reasoning) else {
                return Ok(Finish::Stop);
            };
            asked.cache_key = Some(judge::cache_key(&self.conversation_id));
            let mut options = CallOptions::new(CallSource::Agent);
            options.deadline = Some(until);
            options.length_retry = false;
            options.max_attempts = 1;
            Ok(provider::call(target, &asked, &mut options).finish)
        });
        match reply {
            Some(Ok(finish)) if finish.error().is_none() => {}
            Some(Err(error)) => tracing::warn!("the opening of Auto-approve's judgments did not run: {error}"),
            other => tracing::warn!("the opening of Auto-approve's judgments did not run: {other:?}"),
        }
    }
}

/// Load `target` in a thread and run `opening` on it, where `may` (asked there) lets it. False when a load of it runs
/// already.
fn start(
    target: &Target,
    opening: Option<Opening>,
    within: Duration,
    may: impl FnOnce(&dyn LocalEngine) -> bool + Send + 'static,
) -> bool {
    let name = target.model.name.clone();
    if !lock(&LOADS).begun.insert(name.clone()) {
        return false;
    }
    let begun = Begun(name.clone());
    let target = target.clone();
    let body = framework_thread(move || {
        let _begun = begun;
        let Some(engine) = out_of_memory(&target).filter(|engine| may(*engine)) else {
            return;
        };
        let until = Instant::now() + within;
        let loaded = engine.load(&target.model, &Call::new(Some(until), None));
        if let (Ok(()), Some(opening)) = (&loaded, opening) {
            opening.run(&target, until);
        }
        let mut loads = lock(&LOADS);
        match loaded {
            Ok(()) => {
                loads.failed.remove(&name);
            }
            Err(error) => {
                if loads.failed.insert(name, Instant::now()).is_none() {
                    tracing::warn!("the model that judges in Auto-approve did not load: {error}");
                }
            }
        }
    });
    if let Err(error) = std::thread::Builder::new()
        .name("llm-judge-load".to_string())
        .spawn(body)
    {
        tracing::warn!("the model that judges in Auto-approve did not load: {error}");
    }
    true
}

/// Begin to load the model that judges the acts of `run`, a run of `agent` that works with the model `own`. Nothing waits for
/// it; a failure is a line in the log, said once, and it is tried again after [`AGAIN_AFTER`]. Another built-in model that the run
/// works with comes first: it is in memory already, and both fit.
pub(crate) fn begin(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    registry: &Registry,
    run: &RunRow,
    agent: &AgentDef,
    own: &Target,
) {
    // why there is none is said as it judges
    let Ok((target, reasoning)) = judge::target(facade, registry, run, agent) else {
        return;
    };
    if local::is_local(&target) {
        let opening = Opening::of(factory, run, run.acting_user(), reasoning);
        ahead(&target, own, Some(opening), limit(factory));
    }
}

fn ahead(target: &Target, own: &Target, opening: Option<Opening>, within: Duration) {
    let failed = lock(&LOADS).failed.get(&target.model.name).copied();
    if failed.is_some_and(|at| at.elapsed() < AGAIN_AFTER) {
        return;
    }
    let beside = (local::is_local(own) && own.model.name != target.model.name).then(|| own.clone());
    let model = target.model.clone();
    start(target, opening, within, move |engine| {
        beside.is_none_or(|own| out_of_memory(&own).is_none() && engine.fits_beside(&model))
    });
}

fn limit(factory: &ExecutionContextFactory) -> Duration {
    let seconds = crate::facade(factory).conf().auto_approve.load_timeout_seconds;
    Duration::from_secs(u64::from(seconds.max(1)))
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

/// Wait until `target` is in memory and warm, at most `seconds`, its user told meanwhile (`auto.loading`).
///
/// # Errors
///
/// Why it cannot judge: it still loads, or the run was stopped.
pub(super) fn wait(ctx: &mut TurnContext<'_>, target: &Target, opening: Opening, seconds: u32) -> Result<(), String> {
    if !running(target) && out_of_memory(target).is_none() {
        return Ok(());
    }
    let tell = |ctx: &mut TurnContext<'_>, loading: bool| {
        let told = json!({"toolCallId": ctx.call.tool_call_id, "loading": loading});
        ctx.events.live("auto.loading", told);
    };
    tell(ctx, true);
    let waited = load_ended(
        target,
        Some(opening),
        Duration::from_secs(u64::from(seconds.max(1))),
        ctx.cancel,
    );
    tell(ctx, false);
    waited
}

/// Wait until `target` is in memory where it is a built-in model, at most `within`: for the test of a judge, whose judgments have
/// production's limit, which no load counts against. One that did not load says so at its first call.
pub(crate) fn loaded(target: &Target, within: Duration) -> Result<(), String> {
    if !local::is_local(target) || (!running(target) && out_of_memory(target).is_none()) {
        return Ok(());
    }
    load_ended(target, None, within, &CancelToken::new())
}

/// Wait for the end of the load of `target` that runs, or of one begun for this. One that failed is no error here: the call
/// itself says what is wrong.
fn load_ended(
    target: &Target,
    mut opening: Option<Opening>,
    within: Duration,
    cancel: &CancelToken,
) -> Result<(), String> {
    let until = Instant::now() + within;
    let mut own = !running(target) && start(target, opening.take(), within, |_| true);
    loop {
        let mut loads = lock(&LOADS);
        while loads.begun.contains(&target.model.name) {
            if cancel.is_canceled() {
                return Err("the run was stopped".to_string());
            }
            if Instant::now() >= until {
                return Err(format!(
                    "the model that judges was still loading after {} seconds",
                    within.as_secs()
                ));
            }
            loads = wait_timeout(&ENDED, loads, POLL).0;
        }
        drop(loads);
        if own || out_of_memory(target).is_none() {
            return Ok(());
        }
        // one begun ahead may have left it
        own = start(target, opening.take(), within, |_| true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conf::{EndpointConf, ModelConf, ProtocolId};
    use crate::local::fake;

    fn model(name: &str, api: &serde_json::Value) -> Target {
        let mut target = Target {
            endpoint: EndpointConf::new("local", ProtocolId::Local, ""),
            model: ModelConf::new(name, "local", name),
            reasoning: ReasoningLevel::Low,
            feature: None,
            fell_back_from: None,
        };
        target.model.api_config = Some(api.clone());
        target
    }

    fn ended(name: &str) {
        while lock(&LOADS).begun.contains(name) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    const LONG: Duration = Duration::from_secs(30);

    /// The model the run works with is loaded first, when it is another: the next step begins the one that judges.
    #[test]
    fn the_runs_own_model_comes_first() {
        let slow = json!({"load_ms": 50});
        let (judge, own) = (model("fake:ready-judge", &slow), model("fake:ready-own", &slow));
        ahead(&judge, &own, None, LONG);
        ended("fake:ready-judge");
        assert!(!fake::load_began("fake:ready-judge"));
        local::engine_for(&own.model)
            .unwrap()
            .load(&own.model, &Call::within(LONG))
            .unwrap();
        ahead(&judge, &own, None, LONG);
        ended("fake:ready-judge");
        assert!(out_of_memory(&judge).is_none());
        // the same one for both is loaded at once
        let both = model("fake:ready-both", &slow);
        ahead(&both, &both, None, LONG);
        ended("fake:ready-both");
        assert!(out_of_memory(&both).is_none());
    }

    /// A judgment that begins the load itself keeps its limit and stops with its run, and the load goes on.
    #[test]
    fn a_judgment_waits_no_longer_than_it_may() {
        let slow = model("fake:ready-slow", &json!({"load_ms": 2_000}));
        let began = Instant::now();
        let late = load_ended(&slow, None, Duration::from_millis(200), &CancelToken::new()).unwrap_err();
        assert!(late.contains("still loading"), "{late}");
        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(load_ended(&slow, None, LONG, &cancel).unwrap_err().contains("stopped"));
        assert!(began.elapsed() < Duration::from_millis(1_500), "{:?}", began.elapsed());
        load_ended(&slow, None, LONG, &CancelToken::new()).unwrap();
        assert!(out_of_memory(&slow).is_none());
    }

    /// A load that failed is not begun ahead again at each step; a judgment tries it.
    #[test]
    fn a_load_that_failed_is_not_tried_at_each_step() {
        let name = "fake:ready-fails";
        let fails = model(name, &json!({"load_ms": 1, "fail_load": true}));
        for _ in 0..3 {
            ahead(&fails, &fails, None, LONG);
            ended(name);
        }
        assert_eq!(fake::load_failures(name), 1);
        load_ended(&fails, None, LONG, &CancelToken::new()).unwrap();
        assert_eq!(fake::load_failures(name), 2);
    }
}
