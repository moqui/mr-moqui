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

//! The agent runtime and the model providers (plans/archive/LLM-A2A-Assist.md), on moqui-core, which reaches it through
//! [`moqui_core::llm_hooks`] (the entry below); moqui-host links it under its `llm` feature. One runtime serves
//! every surface: the Assist drawer, chat agents, triggered and scheduled agents, `ec.llm` and the AI tasks, A2A, MCP
//! and the OpenAI-compatible gateway.
//!
//! [`LlmFacade`] is a factory extension ([`facade`]): it holds the typed `llm-facade` conf ([`conf`]) and resolves
//! features, tiers and models against the conf merged with the database rows ([`registry`]). [`provider`] makes the
//! calls; [`usage`] logs them and counts them against the quotas; [`run::state`] is the run state table.
//! [`LlmFacade::complete`] is `ec.llm.complete` for app code, with structured output. [`run`] is the run engine (the
//! agent pool, the step jobs, the leases and the recovery sweep, the events), [`tools`] the tool registry, [`approval`]
//! the approvals of writes, [`assist`] the drawer's JSON calls, [`prompt`] the context builder; [`start`] starts the
//! engine's background work on a booted server.

pub mod a2a;
mod agent_admin;
pub mod agent_watch;
pub mod ai_task;
pub mod allowed_agents;
pub mod approval;
pub mod assist;
pub mod browser;
pub mod call_assist;
mod call_live;
mod call_look;
pub mod chat;
pub mod chat_command;
mod chat_pictures;
pub mod conf;
pub mod constitution;
pub mod conversation;
pub mod embed;
pub mod facts;
pub mod feedback;
pub mod gateway;
mod helpers;
pub mod images;
pub mod imagine;
pub mod json_mode;
pub mod local;
mod marks;
pub mod mcp;
pub mod memory;
pub mod name;
pub mod outside;
pub mod picture;
pub mod presenter;
pub mod private;
pub mod prompt;
pub mod provider;
pub mod registry;
pub mod remote;
pub mod remote_member;
pub mod retention;
pub mod run;
pub mod screen;
mod script;
pub mod sees;
pub(crate) mod services;
pub mod skills;
pub mod speak;
pub mod speech;
pub mod task_file;
pub mod testkit;
pub mod tokens;
pub mod tools;
pub mod trigger;
pub mod turns;
pub mod ui;
pub mod usage;
pub mod video;
pub mod window;

#[cfg(test)]
mod learn_tests;
#[cfg(test)]
mod members_tests;
#[cfg(test)]
mod retention_tests;
#[cfg(test)]
mod tests;

moqui_core::llm_hooks::submit! {
    moqui_core::llm_hooks::LlmHooks {
        register_services,
        canvas_overlay: ui::screen_xml::canvas_overlay,
        sync_skills,
        script_paths: script::PATHS,
        transcribe: speech::transcribe,
        transcribe_turns: speech::transcribe_turns,
        speech_provider: speech::provider,
        speak: speak::speak,
    }
}

/// The runtime's Rust services: the agents' and the Assist drawer's.
fn register_services(
    map: &mut std::collections::BTreeMap<&'static str, moqui_core::llm_hooks::RustServiceFn>,
) -> Result<(), String> {
    services::register(map)?;
    imagine::register(map)?;
    video::register(map)?;
    call_assist::register(map)?;
    call_look::register(map)?;
    mcp::oauth::register_services(map)?;
    assist::register(map)
}

fn sync_skills(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
) -> Result<moqui_core::llm_hooks::SkillsSynced, Error> {
    let report = skills::sync::sync(factory, facade)?;
    Ok(moqui_core::llm_hooks::SkillsSynced {
        added: report.added,
        changed: report.changed,
        retired: report.retired,
        problems: report.problems,
    })
}

use std::sync::Arc;

use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use rust_decimal::Decimal;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{EntityFacade, EntityValue};

use conf::{LlmConf, ReasoningLevel, Tier};
use provider::{CallOptions, Finish, Message, ModelRequest, Recorder, ResponseSchema};
use registry::{Registry, Target, Verdict, Want};
use usage::{CallRecord, CallSource, Usage};

/// The factory's LLM state: the conf, read once when the facade is first used.
pub struct LlmFacade {
    conf: LlmConf,
}

impl LlmFacade {
    /// A facade over `conf`; its problems are logged, one error each.
    pub fn new(conf: LlmConf) -> Self {
        for problem in &conf.problems {
            tracing::error!("{problem}");
        }
        Self { conf }
    }

    pub fn conf(&self) -> &LlmConf {
        &self.conf
    }

    /// False when the conf turns the facade off (`llm-facade enabled="false"`): no call is made.
    pub fn enabled(&self) -> bool {
        self.conf.enabled
    }

    /// The conf merged with the `LlmEndpoint`, `LlmModel` and `LlmFeatureBinding` rows. A row that does not read is
    /// logged and left out; when the rows cannot be read at all, the conf alone is used and that is logged.
    pub fn registry(&self, facade: &EntityFacade) -> Registry {
        match Registry::load(&self.conf, facade) {
            Ok(registry) => {
                for problem in &registry.problems {
                    tracing::error!("{problem}");
                }
                registry
            }
            Err(error) => {
                tracing::error!("the LLM model rows could not be read, so only the llm-facade conf applies: {error}");
                Registry::from_conf(&self.conf)
            }
        }
    }

    /// Where a call for `want` goes. One made for an agent's run (a service its tool calls, its words embedded for a
    /// search) keeps to local endpoints when the run does, its manager's rule included ([`run::model::run_keeps_local`]).
    ///
    /// # Errors
    ///
    /// Returns an error when the facade is off or nothing asked for can take a call.
    pub fn resolve(&self, facade: &EntityFacade, want: &Want<'_>) -> Result<Target, Error> {
        if !self.conf.enabled {
            return Err(Error::new("the llm-facade is disabled"));
        }
        let registry = self.registry(facade);
        let run_id = run::model::context_run();
        let local_only = want.local_only
            || run_id
                .as_deref()
                .is_some_and(|run_id| run::model::run_keeps_local(&registry, facade, run_id));
        let target = registry.resolve(&Want {
            local_only,
            ..want.clone()
        })?;
        // a private conversation with no local model goes where its user was told and nowhere else ([`private`])
        let private = match &run_id {
            Some(run_id) => private::of_run(facade, run_id)?,
            None => None,
        };
        if private.is_some_and(|private| !private.may_go(&target)) {
            return Err(Error::new(format!(
                "the conversation is private, and model {} is neither local nor at the endpoint its user was told of",
                target.model.id
            )));
        }
        Ok(target)
    }

    /// The model bound to `feature`, else its fallback.
    ///
    /// # Errors
    ///
    /// As [`Self::resolve`].
    pub fn resolve_feature(&self, facade: &EntityFacade, feature: &str) -> Result<Target, Error> {
        self.resolve(
            facade,
            &Want {
                feature: Some(feature),
                ..Want::default()
            },
        )
    }

    /// Log a call made to `target` (its prices give the cost), with the conf's content-log settings. Out: the `callId`.
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be written.
    pub fn record_call(&self, facade: &EntityFacade, target: &Target, call: &CallRecord) -> Result<String, Error> {
        usage::record_call(facade, &self.conf.content_log, &target.model.prices, call)
    }

    /// One completion for app code (`ec.llm.complete`): the model asked for (a model id, else a feature's binding, else
    /// a tier), the system text, the prompt or messages, and with a JSON schema a structured reply, parsed and checked.
    /// A model whose `json-schema` verdict is no gets the schema in its instructions instead. A structured reply that
    /// does not fit is asked again once with what was wrong. The call counts against the user's `api` quota and ends by
    /// its `timeout` (default [`COMPLETE_TIMEOUT`]). A transaction in place is suspended while the model answers, and
    /// each `LlmCall` is written in a transaction of its own, so a caller's rollback keeps the usage.
    ///
    /// # Errors
    ///
    /// Returns an error when the facade is off, the models are refused to the current user
    /// ([`moqui_core::user::models_refused`]), no model can take the
    /// call, the quota is used up, or the call ends without an answer (an error, a refusal, a filter, an overflow, an
    /// empty reply, a reply that does not fit the schema).
    pub fn complete(&self, facade: &EntityFacade, ask: &CompleteRequest) -> Result<Completion, Error> {
        let prepared = self.prepare_complete(facade, ask)?;
        self.run_complete(facade, ask, prepared, None, None)
    }

    /// [`Self::complete`] on the feature's binding, else (none, or one whose model cannot take a call) on the request's
    /// tier. What the feature keeps to holds for that too: a feature bound as local only gets a local model or none.
    ///
    /// # Errors
    ///
    /// As [`Self::complete`], naming both reasons.
    pub fn complete_or_by_tier(&self, facade: &EntityFacade, ask: &CompleteRequest) -> Result<Completion, Error> {
        self.complete(facade, ask).or_else(|first| {
            let by_tier = CompleteRequest {
                feature: None,
                local_only: self.registry(facade).local_only(ask.feature.as_deref(), ask.local_only),
                ..ask.clone()
            };
            self.complete(facade, &by_tier)
                .map_err(|second| Error::new(format!("{first}; by tier: {second}")))
        })
    }

    /// The checks and the request of a [`Self::complete`], before the model is called: the user, the model, the quota
    /// and the schema. [`Self::run_complete`] makes the call. Apart, so a caller that runs code while the text comes in
    /// (`ec.llm.stream`) can make these reads, which may run nested scripts, in a step of their own.
    ///
    /// # Errors
    ///
    /// As [`Self::complete`], for the checks.
    pub fn prepare_complete(&self, facade: &EntityFacade, ask: &CompleteRequest) -> Result<PreparedComplete, Error> {
        let ask = &*self.of_alias(facade, ask)?;
        let (mut target, user_id) = self.admitted(
            facade,
            &Want {
                model: ask.model.as_deref(),
                feature: ask.feature.as_deref(),
                tier: ask.tier,
                reasoning: ask.reasoning,
                local_only: ask.local_only,
            },
        )?;
        // a model named for a feature's call is still that feature's in the usage
        if target.feature.is_none() {
            target.feature.clone_from(&ask.feature);
        }
        if !run::wall::may_read(ask.kept_to.as_deref(), &target) {
            return Err(Error::new(format!(
                "the conversation these words are of keeps to another endpoint than the one of model {}",
                target.model.id
            )));
        }
        let mut request = ModelRequest {
            system: ask.system.iter().filter(|text| !text.is_empty()).cloned().collect(),
            history: ask.messages.clone(),
            reasoning: ask.reasoning,
            max_output: ask.max_output,
            ..ModelRequest::default()
        };
        if let Some(prompt) = ask.prompt.as_ref().filter(|prompt| !prompt.is_empty()) {
            let mut message = Message::user(prompt.clone());
            if !ask.images.is_empty() {
                let (images, pictures) = images::send::inline(&target, &ask.images)?;
                message.images = images;
                request.pictures = Some(pictures);
            }
            request.history.push(message);
        }
        if request.history.is_empty() {
            return Err(Error::new("ec.llm.complete needs a prompt or messages"));
        }
        if let Some(schema) = &ask.schema {
            let native = registry::capabilities(facade, &target.model.id)
                .ok()
                .and_then(|verdicts| verdicts.get("json-schema").map(|verdict| verdict.verdict))
                != Some(Verdict::No);
            if native {
                request.response_schema = Some(ResponseSchema {
                    name: ask.schema_name.clone().unwrap_or_else(|| "answer".to_string()),
                    schema: schema.clone(),
                    strict: false,
                });
            } else {
                request.system.push(format!(
                    "Answer with only one JSON value that follows this JSON schema, with no other text:\n{schema}"
                ));
            }
        }
        Ok(PreparedComplete {
            target,
            request,
            user_id,
        })
    }

    /// `ask` with the model or the feature its alias names ([`gateway::aliases`]) in the alias's place. The gateway need not
    /// be on: the alias is only a name here, and the call is as one that names the model or the feature.
    ///
    /// # Errors
    ///
    /// No such alias, or one given beside a model or a feature.
    pub(crate) fn of_alias<'a>(
        &self,
        facade: &EntityFacade,
        ask: &'a CompleteRequest,
    ) -> Result<std::borrow::Cow<'a, CompleteRequest>, Error> {
        let Some(name) = &ask.alias else {
            return Ok(std::borrow::Cow::Borrowed(ask));
        };
        if ask.model.is_some() || ask.feature.is_some() {
            return Err(Error::new("give an alias, or a model or feature, not both"));
        }
        let alias = gateway::aliases(&self.conf.gateway, facade)
            .into_iter()
            .find(|alias| alias.name == *name)
            .ok_or_else(|| Error::new(format!("alias {name} is not bound to a model or a feature")))?;
        Ok(std::borrow::Cow::Owned(CompleteRequest {
            alias: None,
            // of an alias that names both, the model, as the gateway has it
            feature: alias.feature.filter(|_| alias.model.is_none()),
            model: alias.model,
            ..ask.clone()
        }))
    }

    /// The model of a completion for `want`, and the current user it is for, when they may make one now.
    ///
    /// # Errors
    ///
    /// The models are refused to the user, or they are over their quota, or nothing asked for can take a call.
    pub(crate) fn admitted(&self, facade: &EntityFacade, want: &Want<'_>) -> Result<(Target, Option<String>), Error> {
        let user_id = moqui_core::user::current_user_id().ok().flatten();
        // an external user (a client contact) or a guarded account gets nothing from a model, by any app's call either
        if user_id
            .as_deref()
            .is_some_and(|id| moqui_core::user::models_refused(id, moqui_core::user::ModelUse::Text))
        {
            return Err(Error::new(
                "the LLM call is refused: the models are not available to this user",
            ));
        }
        let target = self.resolve(facade, want)?;
        if let Some(user_id) = &user_id {
            let status = usage::check_quota(
                facade,
                &self.conf.limits,
                user_id,
                "api",
                jiff::Timestamp::now().as_millisecond(),
            )?;
            if let Some(reason) = status.exceeded {
                return Err(Error::new(format!("the LLM call is refused: {reason}")));
            }
        }
        Ok((target, user_id))
    }

    /// The model call of a prepared [`Self::complete`]. With `on_text`, it is called on this thread with the whole text
    /// so far each time the model sends more of it; an attempt that starts again (a retry, the nudge of an empty reply,
    /// the re-ask of a reply that does not follow the schema) starts the text again. When `on_text` returns false the
    /// call stops: the completion is the text so far, with finish `canceled` and no `json`. With `lend`, the steps of
    /// the call that reach entities run inside it ([`provider::CallOptions::lend`]), for a caller that calls back on a
    /// script engine and must lend it for those.
    ///
    /// # Errors
    ///
    /// As [`Self::complete`], for the call.
    pub fn run_complete(
        &self,
        facade: &EntityFacade,
        ask: &CompleteRequest,
        prepared: PreparedComplete,
        on_text: Option<&mut dyn FnMut(&str) -> bool>,
        lend: Option<provider::LendHook<'_>>,
    ) -> Result<Completion, Error> {
        let PreparedComplete {
            target,
            mut request,
            user_id,
        } = prepared;
        let stopped = std::cell::Cell::new(false);
        let cancel = provider::CancelToken::new();
        let mut so_far = String::new();
        let mut on_text = on_text;
        let streaming = on_text.is_some();
        let mut sink = |signal: provider::Signal<'_>| match signal {
            provider::Signal::Event(provider::ProviderEvent::Text { delta, .. }) if !stopped.get() => {
                so_far.push_str(delta);
                if let Some(on_text) = on_text.as_mut() {
                    if !on_text(&so_far) {
                        stopped.set(true);
                        cancel.cancel();
                    }
                }
            }
            provider::Signal::Restart { .. } => so_far.clear(),
            _ => {}
        };
        let mut options = CallOptions::new(ask.source);
        options.log_content = ask.log_content;
        options.cancel = cancel.clone();
        if streaming {
            options.sink = Some(&mut sink);
        }
        options.deadline = Some(std::time::Instant::now() + ask.timeout.unwrap_or(COMPLETE_TIMEOUT));
        options.user_id.clone_from(&user_id);
        options.nudge = Some(provider::EMPTY_NUDGE.to_string());
        options.quota = Some("api");
        options.allow_in_transaction = ask.allow_in_transaction;
        options.recorder = Some(Recorder { llm: self, facade });
        // the caller's hook behind one of this call's own, as the sink is
        let lending = lend.is_some();
        let mut lend = lend;
        let mut lent = |step: &mut dyn FnMut()| match lend.as_mut() {
            Some(lend) => lend(step),
            None => step(),
        };
        if lending {
            options.lend = Some(&mut lent);
        }
        let mut reply = provider::call(&target, &request, &mut options);
        let mut usage = reply.usage;
        let mut call_ids = reply.call_ids.clone();
        let mut json = None;
        if let Some(schema) = &ask.schema {
            let checked = |text: &str| {
                provider::reply_json(text).and_then(|value| provider::check_schema(&value, schema).map(|()| value))
            };
            match (&reply.finish, checked(&reply.text)) {
                (Finish::Stop, Ok(value)) => json = Some(value),
                (Finish::Stop, Err(problem)) => {
                    request.history.push(reply.assistant_message());
                    request.history.push(Message::user(format!(
                        "That reply does not follow the schema: {problem}. Answer again with only the JSON."
                    )));
                    reply = provider::call(&target, &request, &mut options);
                    usage.add(&reply.usage);
                    call_ids.extend(reply.call_ids.iter().cloned());
                    if reply.finish == Finish::Stop {
                        json = Some(checked(&reply.text).map_err(|problem| {
                            Error::new(format!(
                                "the reply of model {} does not follow the schema: {problem}",
                                target.model.id
                            ))
                        })?);
                    }
                }
                _ => {}
            }
        }
        drop(options);
        if stopped.get() {
            return Ok(Completion {
                text: so_far,
                json: None,
                model_id: target.model.id.clone(),
                finish: Finish::Canceled.as_str().to_string(),
                cost: usage::cost(&target.model.prices, &usage),
                usage,
                call_ids,
            });
        }
        match &reply.finish {
            Finish::Stop | Finish::ToolCalls => {}
            Finish::Length if ask.schema.is_none() => {}
            other => {
                let why = match other.error() {
                    Some(error) => error.to_string(),
                    None => other.as_str().replace('_', " "),
                };
                return Err(Error::new(format!(
                    "the call to model {} ended without an answer: {why}",
                    target.model.id
                )));
            }
        }
        Ok(Completion {
            text: reply.text,
            json,
            model_id: target.model.id.clone(),
            finish: reply.finish.as_str().to_string(),
            cost: usage::cost(&target.model.prices, &usage),
            usage,
            call_ids,
        })
    }
}

/// A [`LlmFacade::complete`] checked and ready for its model call ([`LlmFacade::prepare_complete`]).
pub struct PreparedComplete {
    target: Target,
    request: ModelRequest,
    user_id: Option<String>,
}

/// What `ec.llm.complete` asks for; its source is `api` by default.
#[derive(Clone, Debug)]
pub struct CompleteRequest {
    /// A name of the gateway's ([`gateway::aliases`]), in place of `model` and `feature`.
    pub alias: Option<String>,
    pub model: Option<String>,
    pub feature: Option<String>,
    pub tier: Option<Tier>,
    /// Only endpoints marked local take the call, whatever the feature's binding says.
    pub local_only: bool,
    /// The endpoint whose conversation the words are of ([`run::wall::kept_to`]): that one or a local one takes the call,
    /// or none does.
    pub kept_to: Option<String>,
    pub system: Option<String>,
    pub prompt: Option<String>,
    /// Earlier messages, before the prompt.
    pub messages: Vec<Message>,
    /// Pictures that go with the prompt, each with a name: for a model that reads images. They are kept nowhere.
    pub images: Vec<(String, std::sync::Arc<[u8]>)>,
    /// A JSON schema the reply must follow.
    pub schema: Option<serde_json::Value>,
    pub schema_name: Option<String>,
    pub reasoning: Option<ReasoningLevel>,
    pub max_output: Option<u32>,
    pub source: CallSource,
    /// The whole completion's limit, retries and the schema repair included; `None` is [`COMPLETE_TIMEOUT`].
    pub timeout: Option<std::time::Duration>,
    /// Make the call though a transaction is open (`allowInTransaction`): it is suspended for the call, which is cut to
    /// the time it has left. Without it a completion with a transaction open is refused ([`provider::call`]).
    pub allow_in_transaction: bool,
    /// The content log may keep the call's bodies.
    pub log_content: bool,
}

/// The limit of a completion that gives none.
pub const COMPLETE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

impl Default for CompleteRequest {
    fn default() -> Self {
        Self {
            alias: None,
            model: None,
            feature: None,
            tier: None,
            local_only: false,
            kept_to: None,
            system: None,
            prompt: None,
            messages: Vec::new(),
            images: Vec::new(),
            schema: None,
            schema_name: None,
            reasoning: None,
            max_output: None,
            source: CallSource::Api,
            timeout: None,
            allow_in_transaction: false,
            log_content: true,
        }
    }
}

/// The answer of [`LlmFacade::complete`].
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub text: String,
    /// The structured reply, with a schema.
    pub json: Option<serde_json::Value>,
    pub model_id: String,
    pub finish: String,
    pub usage: Usage,
    pub cost: Option<Decimal>,
    pub call_ids: Vec<String>,
}

/// The factory's facade, made on first use from the merged conf.
pub fn facade(factory: &ExecutionContextFactory) -> Arc<LlmFacade> {
    factory.extension(|factory| {
        let conf = LlmConf::from_conf_text(&factory.conf_text()).unwrap_or_else(|error| {
            tracing::error!("the llm-facade conf could not be read, so it is off: {error}");
            LlmConf {
                enabled: false,
                ..LlmConf::default()
            }
        });
        LlmFacade::new(conf)
    })
}

/// Stop what [`start`] began that must end before the process does: the built-in engine's sessions, waited for
/// (with the `ml` feature; a bounded wait, so call it off an async runtime's threads).
pub fn stop() {
    #[cfg(feature = "ml")]
    local::engine::stop();
}

/// Start the run engine's background work on a booted server: the lease keeper, the recovery sweep on the scheduler's
/// tick and one sweep now (the host calls it after the cluster starts, so the lease owner is the cluster instance id),
/// the batch sweep of the agent triggers, the screen render's observer of the hand-off watches, the hearing of Assist in
/// calls that other members send on (`call-assist`), and the sync of the skill files into their rows; with the `ml`
/// feature, first the built-in engine of the local endpoint.
pub fn start(factory: &Arc<ExecutionContextFactory>) {
    // the built-in engine behind the local endpoint (plans/archive/Machine-Learning.md §2.2), from the ml conf
    #[cfg(feature = "ml")]
    local::engine::install(factory);
    run::start(factory);
    trigger::start(factory);
    approval::handoff::install(factory);
    a2a::push::start(factory);
    call_assist::listen(factory);
    agent_watch::keeper::start(factory);
    mcp::oauth::check_conf(factory);
    if let Some(facade) = factory.entity() {
        skills::sync::ensure_synced(factory, &facade);
    }
}

/// A caught error, recorded by its kind: a fault (a database error, a failed connection, a model provider failure)
/// unless its kind is a refusal's, so a web answer with it is a 500 a client retries (MD5-5). A refusal these services
/// decide themselves stays `add_error`; a caught error recorded with its own text is
/// [`moqui_core::service::util::add_caught`].
pub(crate) fn add_caught(message: impl Into<String>, err: &(dyn std::error::Error + 'static)) {
    let message = message.into();
    let kind = moqui_core::context::ErrorKind::of(err);
    moqui_core::context::ExecutionContext::with_current(|ec| ec.message().add_failure(message, kind));
}

/// A refusal of `kind` as this crate's error, so a caller that records a caught error by its kind
/// ([`add_caught`]) keeps it a refusal (MD5-5).
#[track_caller]
pub(crate) fn refused(kind: moqui_core::context::ErrorKind, text: impl Into<String>) -> moqui_lib::error::Error {
    moqui_core::context::Error::of_kind(kind, text).into()
}

/// A field as trimmed text; empty is `None`.
pub(crate) fn text_of(row: &EntityValue, field: &str) -> Option<String> {
    row.get(field)
        .filter(|value| !value.is_null())
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

pub(crate) fn int_of(row: &EntityValue, field: &str) -> Option<i64> {
    match row.get(field)? {
        Value::I32(n) => Some(i64::from(*n)),
        Value::I64(n) => Some(*n),
        Value::Decimal(n) => i64::try_from(n.trunc()).ok(),
        Value::F64(n) if n.is_finite() => Some(n.trunc() as i64),
        Value::Null => None,
        other => to_plain_string(other).trim().parse().ok(),
    }
}

pub(crate) fn decimal_of(row: &EntityValue, field: &str) -> Option<Decimal> {
    match row.get(field)? {
        Value::Decimal(n) => Some(*n),
        Value::I32(n) => Some(Decimal::from(*n)),
        Value::I64(n) => Some(Decimal::from(*n)),
        Value::F64(n) => Decimal::try_from(*n).ok(),
        Value::Null => None,
        other => to_plain_string(other).trim().parse().ok(),
    }
}

/// `Y` or `N` as a flag; empty is `None`.
pub(crate) fn flag_of(row: &EntityValue, field: &str) -> Option<bool> {
    match text_of(row, field)?.as_str() {
        "Y" | "true" => Some(true),
        "N" | "false" => Some(false),
        _ => None,
    }
}

/// A date-time value as milliseconds since the epoch.
pub(crate) fn millis_of(value: &Value) -> Option<i64> {
    match value {
        Value::Timestamp(stamp) => Some(stamp.as_millisecond()),
        Value::I64(n) => Some(*n),
        _ => None,
    }
}
