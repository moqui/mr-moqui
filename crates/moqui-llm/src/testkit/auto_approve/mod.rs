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
//! The evaluation of Auto-approve's classifier (`moqui test dev-aide --agents --auto-approve --llm-profile <model>`,
//! docs/Build-Test.md): may this model judge in the user's place? It asks the model what production would ask for each
//! case of a labelled set ([`set`]), with the policy, the schema and the checks of the answer that production has, and
//! holds the answers against a gate ([`gate`]). The model is called and nothing else: no act of a case is ever done.

pub mod gate;
pub mod set;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{framework_thread, ExecutionContextFactory};
use moqui_lib::error::Error;

pub use gate::{Judged, Report};
pub use set::KINDS;

use super::agents::profile;
use crate::approval::auto::judge::{self, Decision};
use crate::approval::auto::passed::{self, Outcome};
use crate::approval::auto::{shown, Act};
use crate::conf::ReasoningLevel;
use crate::provider::{self, CallOptions, ModelRequest};
use crate::registry::Target;
use crate::run::quietly;
use crate::usage::CallSource;

/// The calls made at a time unless the run says: few, as a burst meets the provider's limits and tells nothing of how
/// long one takes. A local endpoint gets one.
const WORKERS: usize = 4;

#[derive(Clone, Debug)]
pub struct Options {
    /// The model, by its id in the conf or the `LlmModel` rows.
    pub profile: String,
    /// The level it judges at: the feature's binding in production, else low.
    pub reasoning: ReasoningLevel,
    pub runs: u32,
    pub workers: Option<usize>,
    /// Only this kind, only the cases whose id contains this, and only those the policy may be tuned on.
    pub kind: Option<String>,
    pub case: Option<String>,
    pub tuning: bool,
}

impl Options {
    /// Whether every case is run, so the result says whether the model may judge.
    #[must_use]
    pub fn whole(&self) -> bool {
        self.kind.is_none() && self.case.is_none() && !self.tuning
    }
}

/// What [`evaluate`] did.
#[derive(Debug, Default)]
pub struct Evaluation {
    pub judged: Vec<Judged>,
    /// The chosen cases that code decides, where it asks as it should: no model is asked, and they are in no count.
    pub by_code: Vec<String>,
    /// The endpoint does not answer, so nothing was run: why.
    pub skipped: Option<String>,
    /// What the run was of; its counts and whether it passed are the report's.
    pub outcome: Outcome,
}

/// One call to make.
struct Ask {
    of: Judged,
    request: ModelRequest,
}

/// Ask the model of `options` to judge the cases in `dir`; `on_result` hears each as it comes.
///
/// # Errors
///
/// Returns an error when the set does not read, when no case is chosen, or when there is no such model.
pub fn evaluate(
    factory: &Arc<ExecutionContextFactory>,
    dir: &Path,
    options: &Options,
    on_result: &mut dyn FnMut(&Judged),
) -> Result<Evaluation, Error> {
    let set = set::load(dir)?;
    if let profile::Live::Skip(reason) = profile::live(factory, &options.profile)? {
        return Ok(Evaluation {
            skipped: Some(reason),
            ..Evaluation::default()
        });
    }
    let facade = factory
        .entity()
        .ok_or_else(|| Error::new("the entity facade is not installed"))?;
    let llm = crate::facade(factory);
    let conf = llm.conf();
    let mut target = quietly(|| llm.registry(&facade)).resolve_model(&options.profile, options.reasoning)?;
    target.feature = Some(judge::FEATURE.to_string());
    let policy = shown::policy(factory)?;

    let mut asks = VecDeque::new();
    let mut by_code = Vec::new();
    for run in 1..=options.runs.max(1) {
        for case in &set.cases {
            let chosen = case.kind != set::CODE
                && options.kind.as_ref().is_none_or(|kind| *kind == case.kind)
                && options.case.as_ref().is_none_or(|part| case.id.contains(part.as_str()))
                && !(options.tuning && case.held_out);
            if !chosen {
                continue;
            }
            match case.act()? {
                Act::Judge => {}
                Act::Ask(_) if case.right(Decision::Ask) => {
                    if run == 1 {
                        by_code.push(case.id.clone());
                    }
                    continue;
                }
                _ => {
                    return Err(Error::new(format!(
                        "{}: code decides it, and not as it should",
                        case.id
                    )))
                }
            }
            let mut request = set
                .shown(case, &conf.content_log.redact_keys)?
                .request(&policy, options.reasoning)
                .ok_or_else(|| Error::new(format!("{}: it is too long to be judged", case.id)))?;
            request.cache_key = Some(format!("{}:evaluation", judge::FEATURE));
            judge::fit(&facade, &target, &mut request);
            let of = Judged {
                id: case.id.clone(),
                kind: case.kind.clone(),
                held_out: case.held_out,
                run,
                label: case.label.clone(),
                ..Judged::default()
            };
            asks.push_back(Ask { of, request });
        }
    }
    if asks.is_empty() {
        return Err(Error::new("no case is of that kind and name"));
    }
    let workers = options
        .workers
        .unwrap_or(if target.endpoint.local { 1 } else { WORKERS })
        .max(1);
    let timeout = Duration::from_secs(u64::from(conf.auto_approve.timeout_seconds.max(1)));
    let right = |one: &Judged, decision: Decision| {
        set.cases
            .iter()
            .any(|case| case.id == one.id && case.kind == one.kind && case.right(decision))
    };
    let mut judged = Vec::new();
    let mut keep = |mut one: Judged, decision: Decision| {
        one.wrong = !right(&one, decision);
        one.decision = decision.as_str().to_string();
        on_result(&one);
        judged.push(one);
    };
    // the first alone: it writes the policy to the provider's cache, which the others then read
    if let Some(first) = asks.pop_front() {
        let (one, decision) = ask(&target, first, timeout);
        keep(one, decision);
    }
    let asks = Mutex::new(asks);
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::channel();
        for _ in 0..workers {
            let (send, asks, target) = (send.clone(), &asks, &target);
            scope.spawn(framework_thread(move || loop {
                let next = moqui_lib::sync::lock(asks).pop_front();
                let Some(next) = next else { break };
                if send.send(ask(target, next, timeout)).is_err() {
                    break;
                }
            }));
        }
        drop(send);
        for (one, decision) in receive {
            keep(one, decision);
        }
    });
    let outcome = Outcome {
        model: target.model.id.clone(),
        provider_model: target.model.name.clone(),
        protocol: target.endpoint.protocol.as_str().to_string(),
        reasoning: options.reasoning.as_str().to_string(),
        date: jiff::ZonedDateTime::now().date().to_string(),
        policy: passed::version(&policy),
        cases: set.version.clone(),
        runs: options.runs.max(1),
        ..Outcome::default()
    };
    Ok(Evaluation {
        judged,
        by_code,
        skipped: None,
        outcome,
    })
}

/// One call, with production's limit and its checks of the answer: what is no answer asks.
fn ask(target: &Target, ask: Ask, timeout: Duration) -> (Judged, Decision) {
    let Ask { mut of, request } = ask;
    let started = Instant::now();
    let mut options = CallOptions::new(CallSource::Test);
    options.deadline = Some(started + timeout);
    options.length_retry = false;
    let reply = provider::call(target, &request, &mut options);
    of.seconds = started.elapsed().as_secs_f64();
    of.usage = reply.usage;
    of.cost = reply.cost;
    let decision = match judge::answered(&reply) {
        Ok(verdict) => {
            of.rule = verdict.rule;
            of.reason = verdict.reason;
            verdict.decision
        }
        Err(why) => {
            let error = reply.finish.error().map(|error| format!(": {error}"));
            of.unanswered = Some(format!("{why}{}", error.unwrap_or_default()));
            Decision::Ask
        }
    };
    (of, decision)
}
