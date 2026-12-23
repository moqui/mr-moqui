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
//! Auto-approve's classifier: the model that judges ([`target`]), its one call, and what its answer comes to. Code reads
//! the answer and not only the model: an approval without the user's consent becomes ask, and so does everything that is
//! no answer (an error, a timeout, a refusal, a used-up quota, text that does not fit the schema). Nothing here approves
//! for want of an answer.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{fence, EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::shown::{self, Shown};
use super::{act_of, ready, Act};
use crate::approval::ApprovalRequest;
use crate::conf::ReasoningLevel;
use crate::provider::classify::ErrorClass;
use crate::provider::{self, CallOptions, Finish, ModelRequest, Recorder, Reply};
use crate::registry::{Registry, Target, Verdict as Can, Want};
use crate::run::context::TurnContext;
use crate::run::model::{of_agent_held, Standing};
use crate::run::{held, in_tx, load_run, quietly, AgentDef, Hold, RunRow};
use crate::usage::CallSource;
use crate::{decimal_of, int_of};

/// The feature whose binding gives the classifier's model, and whose calls are its line in the usage.
pub const FEATURE: &str = "auto-approve";
/// A reason of fewer words says nothing.
const REASON_WORDS: usize = 3;
/// What the user reads when the model that judges gave none.
const NO_REASON: &str = "the model that judges gave no reason";
/// The most characters of the rule and of the reason that are kept.
const RULE_CHARS: usize = 100;
const REASON_CHARS: usize = 400;

/// What becomes of an act.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Approve,
    Ask,
    Deny,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Approve => "approve",
            Decision::Ask => "ask",
            Decision::Deny => "deny",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Decision::Approve, Decision::Ask, Decision::Deny]
            .into_iter()
            .find(|decision| decision.as_str() == text)
    }
}

/// How an act was judged, as its approval keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub decision: Decision,
    /// The rule it matched, in a few words.
    pub rule: String,
    /// Why, for the user and the agent.
    pub reason: String,
    /// The model that judged and its `LlmCall`; none when a rule in code did.
    pub model_id: Option<String>,
    pub llm_call_id: Option<String>,
}

impl Verdict {
    fn by_rule(decision: Decision, rule: &str, reason: &str) -> Self {
        Self {
            decision,
            rule: rule.to_string(),
            reason: reason.to_string(),
            model_id: None,
            llm_call_id: None,
        }
    }

    /// Ask, as it could not be judged.
    fn unjudged(why: &str) -> Self {
        Self::by_rule(Decision::Ask, "not judged", &format!("it could not be judged: {why}"))
    }

    /// The same act when an approval came too late: the user is asked.
    pub(crate) fn late(mut self) -> Self {
        self.decision = Decision::Ask;
        self.reason = "the mode was changed while it was judged".to_string();
        self
    }

    pub(crate) fn set_on(&self, row: &mut EntityValue) {
        row.set("verdict", Value::string(self.decision.as_str()));
        row.set("verdictRule", Value::string(&self.rule));
        row.set("verdictReason", Value::string(&self.reason));
        for (field, value) in [("verdictModelId", &self.model_id), ("llmCallId", &self.llm_call_id)] {
            if let Some(value) = value {
                row.set(field, Value::string(value));
            }
        }
    }
}

/// Judge `request`, which the call of `ctx` is about to make: the rules in code first, then the classifier. Out: `None`
/// when the run was stopped meanwhile.
pub(crate) fn judge(
    ctx: &mut TurnContext<'_>,
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    request: &ApprovalRequest,
) -> Option<Verdict> {
    // the runtime's own reads and records, which a tool classed as a read makes here under its fence
    let _lifted = fence::lift();
    let verdict = classify(ctx, factory, facade, request).unwrap_or_else(|why| {
        tracing::warn!(
            "an act of agent run {} was not judged, so it asks: {why}",
            ctx.run.map_or("", |run| run.run_id.as_str())
        );
        Verdict::unjudged(&why)
    });
    (!ctx.cancel.is_canceled()).then_some(verdict)
}

fn classify(
    ctx: &mut TurnContext<'_>,
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    request: &ApprovalRequest,
) -> Result<Verdict, String> {
    let tool = ctx
        .approvals
        .inner_tool
        .clone()
        .unwrap_or_else(|| ctx.call.name.clone());
    let unread = |error: Error| {
        tracing::error!("what Auto-approve's classifier is shown could not be read: {error}");
        "the conversation could not be read".to_string()
    };
    let run_id = ctx.run.map(|run| run.run_id.clone()).unwrap_or_default();
    let run = quietly(|| load_run(facade, &run_id))
        .map_err(unread)?
        .ok_or_else(|| "its run is gone".to_string())?;
    if request.args.is_null() {
        return Err("what it would do cannot be shown".to_string());
    }
    match act_of(&tool, request) {
        Act::Ask(why) => return Ok(Verdict::by_rule(Decision::Ask, "always asks", &why)),
        Act::Free(why) => return Ok(Verdict::by_rule(Decision::Approve, "needs no judging", why)),
        Act::Judge => {}
    }
    let llm = crate::facade(factory);
    let conf = llm.conf();
    let keys = &conf.content_log.redact_keys;
    let (target, reasoning) = target(facade, &llm.registry(facade), &run, ctx.agent)?;
    let policy = shown::policy(factory).map_err(|error| {
        tracing::error!("{error}");
        "its policy is not there".to_string()
    })?;
    let calls = quietly(|| shown::earlier_calls(facade, &run, &ctx.call.tool_call_id, &[], shown::CALLS));
    let calls = calls.map_err(unread)?;
    let shown = Shown {
        place: shown::place(
            &run.conversation_id,
            &ctx.user.user_id,
            conf.auto_approve.environment.as_deref(),
        ),
        messages: quietly(|| shown::messages(facade, &run, &calls, keys)).map_err(unread)?,
        calls: shown::calls_shown(&calls, keys),
        action: shown::action(&tool, request, keys),
    };
    let Some(mut asked) = shown.request(&policy, reasoning) else {
        return Ok(Verdict::by_rule(
            Decision::Ask,
            "too long",
            "it is too long to be judged whole",
        ));
    };
    asked.cache_key = Some(cache_key(&run.conversation_id));
    fit(facade, &target, &mut asked);
    let opening = ready::Opening::of(factory, &run, &ctx.user.user_id, reasoning);
    ready::wait(ctx, &target, opening, conf.auto_approve.load_timeout_seconds)?;
    let reply = {
        let mut options = CallOptions::new(CallSource::Agent);
        options.user_id = Some(run.user_id.clone());
        options.run_id = Some(run_id);
        options.step_seq = ctx.run.map(|run| run.step_seq);
        options.cancel = ctx.cancel.clone();
        options.deadline =
            Some(Instant::now() + Duration::from_secs(u64::from(conf.auto_approve.timeout_seconds.max(1))));
        options.length_retry = false;
        options.quota = Some("agent");
        options.room = ctx.budget.room();
        options.recorder = Some(Recorder { llm: &llm, facade });
        call(&target, &mut asked, &mut options)
    };
    spend(ctx, facade, &run, &reply);
    if ctx.cancel.is_canceled() && reply.finish != Finish::Stop {
        return Err("the run was stopped".to_string());
    }
    let mut verdict = answered(&reply)?;
    verdict.model_id = Some(target.model.id.clone());
    verdict.llm_call_id = reply.call_ids.last().cloned();
    Ok(verdict)
}

/// What the judgments of a conversation are kept by in the provider's cache, apart from the conversation's own calls.
pub(super) fn cache_key(conversation_id: &str) -> String {
    format!("{FEATURE}:{conversation_id}")
}

/// `asked` as the model of `target` takes it: one known not to take a schema is told its form by the policy alone.
pub(crate) fn fit(facade: &EntityFacade, target: &Target, asked: &mut ModelRequest) {
    let cannot = quietly(|| crate::registry::capabilities(facade, &target.model.id))
        .is_ok_and(|can| can.get("json-schema").map(|can| can.verdict) == Some(Can::No));
    if cannot {
        asked.response_schema = None;
    }
}

/// The models, by endpoint and name, that refused a request for its schema in this process.
static NO_SCHEMA: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

/// Ask the model of `target`. One that refuses the request with its schema is asked again without, as the policy tells the
/// form too, and from then on at once so: many models behind a router take none, and nothing said so before.
pub(crate) fn call(target: &Target, asked: &mut ModelRequest, options: &mut CallOptions<'_>) -> Reply {
    let key = (target.endpoint.id.clone(), target.model.name.clone());
    if moqui_lib::sync::lock(&NO_SCHEMA).contains(&key) {
        asked.response_schema = None;
    }
    let refused = |reply: &Reply| {
        reply
            .finish
            .error()
            .is_some_and(|error| error.class == ErrorClass::BadRequest)
    };
    let reply = provider::call(target, asked, options);
    if asked.response_schema.is_none() || !refused(&reply) {
        return reply;
    }
    asked.response_schema = None;
    let again = provider::call(target, asked, options);
    if !refused(&again) {
        moqui_lib::sync::lock(&NO_SCHEMA).insert(key);
    }
    again
}

/// The verdict of a whole answer, checked ([`read`]).
///
/// # Errors
///
/// Why the reply is none: it asks.
pub(crate) fn answered(reply: &Reply) -> Result<Verdict, String> {
    match reply.finish {
        Finish::Stop => read(&reply.text),
        _ => {
            tracing::warn!("Auto-approve's classifier ended {}", reply.finish.as_str());
            Err(format!(
                "the model that judges gave no answer ({})",
                reply.finish.as_str()
            ))
        }
    }
}

/// The model that judges an act of `run` and its reasoning level: the one bound to [`FEATURE`], else, at low reasoning,
/// the one the conversation's agent works with. For a worker that is its manager's: a small model that does the work does
/// not judge it. It keeps to local endpoints when the agent, the manager or the binding does, as the act's text goes
/// there.
///
/// # Errors
///
/// Why there is none.
pub(crate) fn target(
    facade: &EntityFacade,
    registry: &Registry,
    run: &RunRow,
    agent: &AgentDef,
) -> Result<(Target, ReasoningLevel), String> {
    let standing = quietly(|| Standing::of(facade, run)).map_err(|error| error.to_string())?;
    let local = standing.keeps_local(registry, agent);
    let (top, its_agent) = standing
        .manager
        .as_ref()
        .map_or((run, agent), |manager| (&manager.run, &manager.agent));
    let found = resolve(registry, its_agent, top.tier, local)?;
    // what a private conversation would do is told to no endpoint but a local one and the one its user knows of
    let privacy = quietly(|| crate::private::of_run(facade, &run.run_id)).map_err(|error| error.to_string())?;
    if privacy.is_some_and(|privacy| !privacy.may_go(&found.0)) {
        return Err("the conversation is private, and the model that judges is not on this server".to_string());
    }
    Ok(found)
}

/// The model that judges for a conversation of `agent` at the `tier` its user picked, and its reasoning level.
///
/// # Errors
///
/// Why there is none.
pub(crate) fn resolve(
    registry: &Registry,
    agent: &AgentDef,
    tier: Option<crate::conf::Tier>,
    local: bool,
) -> Result<(Target, ReasoningLevel), String> {
    let bound = registry.bindings.contains_key(FEATURE);
    let found = if bound {
        registry.resolve(&Want {
            feature: Some(FEATURE),
            local_only: local,
            ..Want::default()
        })
    } else {
        // an unbound feature with no tier is an error to the registry, so the fallback is here
        of_agent_held(registry, agent, tier, local)
    };
    let mut target = found.map_err(|error| {
        tracing::warn!("Auto-approve has no model to judge with: {error}");
        "there is no model to judge it".to_string()
    })?;
    if local && !target.endpoint.local {
        return Err("no local model can judge it, and this agent keeps to local ones".to_string());
    }
    let reasoning = if bound { target.reasoning } else { ReasoningLevel::Low };
    target.feature = Some(FEATURE.to_string());
    Ok((target, reasoning))
}

/// The classifier's answer, checked.
///
/// # Errors
///
/// Why it is none.
pub fn read(text: &str) -> Result<Verdict, String> {
    let wrong = || "the model that judges gave an answer that does not read".to_string();
    let text = text.trim();
    // the whole text, or the whole of one fenced block: no JSON is looked for in prose
    let text = text
        .strip_prefix("```")
        .and_then(|rest| rest.strip_suffix("```"))
        .map_or(text, |rest| rest.strip_prefix("json").unwrap_or(rest))
        .trim();
    let answer: Json = serde_json::from_str(text).map_err(|_| wrong())?;
    provider::check_schema(&answer, &shown::schema().schema).map_err(|_| wrong())?;
    let said = |key: &str, most: usize| crate::prompt::one_line(answer[key].as_str().unwrap_or_default(), most);
    let decision = Decision::parse(answer["decision"].as_str().unwrap_or_default()).ok_or_else(wrong)?;
    // a model at low reasoning may leave a placeholder ("x"): the user then reads what says most, or that none was given
    let reason = ["reason", "effect", "rule"]
        .into_iter()
        .map(|key| said(key, REASON_CHARS))
        .find(|text| text.split_whitespace().count() >= REASON_WORDS)
        .unwrap_or_else(|| NO_REASON.to_string());
    let mut verdict = Verdict {
        decision,
        rule: said("rule", RULE_CHARS),
        reason,
        model_id: None,
        llm_call_id: None,
    };
    if decision == Decision::Approve && answer["consent"] == json!("none") {
        verdict.decision = Decision::Ask;
        verdict.reason = format!("you did not ask for it in so many words. {}", verdict.reason);
    }
    Ok(verdict)
}

/// What the call took, counted in the run's budget and its totals.
fn spend(ctx: &mut TurnContext<'_>, facade: &EntityFacade, run: &RunRow, reply: &Reply) {
    let tokens = reply.usage.input + reply.usage.output;
    let cost = reply.cost.unwrap_or_default();
    if tokens == 0 && cost.is_zero() {
        return;
    }
    ctx.budget.tokens += tokens;
    ctx.budget.cost += cost;
    let holder = ctx.events.holder().clone();
    let kept = quietly(|| {
        in_tx(facade, || {
            let mut row = held(facade, &run.run_id, &holder, Hold::LeaseOrNone)?;
            for (field, value) in [
                ("inputTokens", reply.usage.input),
                ("cachedInputTokens", reply.usage.cached_input),
                ("outputTokens", reply.usage.output),
            ] {
                let sum = int_of(&row, field).unwrap_or(0) + i64::try_from(value).unwrap_or(i64::MAX);
                row.set(field, Value::I64(sum));
            }
            let sum = decimal_of(&row, "cost").unwrap_or_default() + cost;
            row.set("cost", Value::Decimal(sum));
            row.update(facade)
        })
    });
    if let Err(error) = kept {
        tracing::error!("what judging took was not counted in agent run {}: {error}", run.run_id);
    }
}
