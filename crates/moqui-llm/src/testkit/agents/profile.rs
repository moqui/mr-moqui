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

//! The model a run of the harness talks to. A live profile ([`Profile`]) is a model of the registry (the `llm-facade`
//! conf merged with the `LlmModel` rows) that must be there to answer (an endpoint's key and a TCP connect to its host
//! and port, a built-in model's files), or the run is skipped ([`live`]); the agent's feature is bound to it with an
//! `LlmFeatureBinding` row. A mix names a model for each of several features, an agent's and its workers', and binds
//! them all. A replay binds the feature to a model
//! of the scripted `fake` protocol on an endpoint of its own, with the recorded model's settings (prompt variant,
//! result cap, list limit, screen size), so the tools answer as they did ([`Rows::replay_model`]). `--seed` goes to a
//! Chat Completions model or native Glimmer or Qwen4 through its row's `apiConfigJson` beside the conf's own patch.
//! Every row written is put back as it was when the run ends ([`Rows::restore`]).

use std::collections::BTreeMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use serde_json::{json, Map, Value as Json};

use crate::conf::{EndpointConf, ModelConf, PromptVariant, ProtocolId, ReasoningLevel, ReasoningReplay, ToolMode};
use crate::run::model::{feature_of, worker_feature};
use crate::run::{self, in_tx, quietly, AgentDef, Started};
use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{EntityFacade, EntityValue};

/// The endpoint and model a replay's fake answers on.
pub const REPLAY_MODEL: &str = "agent-eval-replay";

const ENDPOINT: &str = "moqui.llm.LlmEndpoint";
const MODEL: &str = "moqui.llm.LlmModel";
const BINDING: &str = "moqui.llm.LlmFeatureBinding";
const AGENT: &str = "moqui.agent.AgentDefinition";
const QUOTA: &str = "moqui.llm.LlmQuota";
/// The quota row a live run puts in for its users (`ALL_USERS`), with no limit, and takes out after.
const EVAL_QUOTA: &str = "AGENT_EVAL_NO_LIMIT";

/// The `LlmModel` fields a recording's model settings may set on the replay model.
const SETTINGS: [&str; 15] = [
    "tier",
    "contextWindow",
    "maxOutput",
    "toolMode",
    "parallelToolCalls",
    "promptVariant",
    "resultCapChars",
    "screenSize",
    "listLimit",
    "catalogSize",
    "maxToolCalls",
    "reasoningReplay",
    "intentPrefilter",
    "compactHighPercent",
    "imageMaxSide",
];

/// How long the endpoint's host has to take a connection.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// What a live run talks to: `--llm-profile`, and `--mix-name` with several models.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Profile {
    /// A model by id, for the feature of each spec's agent.
    One(String),
    /// A model for each feature named. The feature of each spec's agent must be one of them.
    Mix { name: String, models: Vec<Bound> },
}

/// A feature of a mix and its model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    pub feature: String,
    pub model: String,
    /// The level of the feature's binding; none keeps the one it has.
    pub reasoning: Option<ReasoningLevel>,
}

impl Profile {
    /// Read `text`: a model id, or `feature=model[:reasoning],...` with the `name` of the mix.
    ///
    /// # Errors
    ///
    /// Says what does not read.
    pub fn parse(text: &str, name: Option<&str>) -> Result<Self, String> {
        if !text.contains('=') {
            return match name {
                None => Ok(Self::One(text.trim().to_string())),
                Some(_) => Err("--mix-name goes with --llm-profile feature=model,...".to_string()),
            };
        }
        let name =
            name.ok_or("--llm-profile feature=model,... needs --mix-name, which names its reports and baseline")?;
        let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        if name.is_empty() || !name.chars().all(safe) {
            return Err("--mix-name is letters, digits, -, _ and .".to_string());
        }
        let mut models: Vec<Bound> = Vec::new();
        for part in text.split(',') {
            let (feature, model) = part
                .split_once('=')
                .map(|(feature, model)| (feature.trim(), model.trim()))
                .filter(|(feature, model)| !feature.is_empty() && !model.is_empty())
                .ok_or_else(|| format!("--llm-profile: {part:?} is not feature=model"))?;
            if models.iter().any(|bound| bound.feature == feature) {
                return Err(format!("--llm-profile names feature {feature} twice"));
            }
            let (model, reasoning) = match model.rsplit_once(':') {
                Some((id, level)) => match ReasoningLevel::parse(level) {
                    Some(level) => (id, Some(level)),
                    None => (model, None),
                },
                None => (model, None),
            };
            models.push(Bound {
                feature: feature.to_string(),
                model: model.to_string(),
                reasoning,
            });
        }
        Ok(Self::Mix {
            name: name.to_string(),
            models,
        })
    }

    /// The models of a mix by feature, as they were asked for: what its baseline is of. Empty for one model, which its
    /// name says.
    pub fn mix(&self) -> BTreeMap<String, String> {
        let Self::Mix { models, .. } = self else {
            return BTreeMap::new();
        };
        models
            .iter()
            .map(|bound| {
                let level = bound
                    .reasoning
                    .map(|level| format!(":{}", level.as_str()))
                    .unwrap_or_default();
                (bound.feature.clone(), format!("{}{level}", bound.model))
            })
            .collect()
    }

    /// Its name in reports and the baseline's file name: the model id, or `mix-<name>`.
    pub fn label(&self) -> String {
        match self {
            Self::One(model) => model.clone(),
            Self::Mix { name, .. } => format!("mix-{name}"),
        }
    }
}

/// The models of a live profile, each found and there to answer.
#[derive(Clone, Debug)]
pub enum Cast {
    One(Target),
    Mix(Vec<(Bound, Target)>),
}

impl Cast {
    /// The model of `feature`; none for a mix that does not name it.
    pub fn of(&self, feature: &str) -> Option<&Target> {
        match self {
            Self::One(target) => Some(target),
            Self::Mix(models) => models
                .iter()
                .find(|(bound, _)| bound.feature == feature)
                .map(|(_, target)| target),
        }
    }

    /// The models, each once.
    pub fn targets(&self) -> Vec<&Target> {
        match self {
            Self::One(target) => vec![target],
            Self::Mix(models) => {
                let mut found: Vec<&Target> = Vec::new();
                for (_, target) in models {
                    if !found.iter().any(|known| known.model_id == target.model_id) {
                        found.push(target);
                    }
                }
                found
            }
        }
    }

    /// Bind each feature of the mix to its model, or `feature`, a spec's agent's, to the one model.
    ///
    /// # Errors
    ///
    /// Returns an error when a row cannot be read or written.
    pub fn bind(&self, rows: &mut Rows, factory: &ExecutionContextFactory, feature: &str) -> Result<(), Error> {
        let mut bind = |feature: &str, target: &Target, given: Option<ReasoningLevel>| -> Result<(), Error> {
            let level = given.unwrap_or_else(|| feature_reasoning(factory, feature));
            rows.bind(factory, feature, &target.model_id, level.as_str())?;
            // an agent's own level comes before its binding's, so the one asked for goes there too
            for agent in given.map(|_| agents_of(factory, feature)).into_iter().flatten() {
                if agent.reasoning.is_some() {
                    rows.agent_reasoning(factory, &agent.agent_id, level)?;
                }
            }
            Ok(())
        };
        match self {
            Self::One(target) => bind(feature, target, None),
            Self::Mix(models) => models
                .iter()
                .try_for_each(|(bound, target)| bind(&bound.feature, target, bound.reasoning)),
        }
    }
}

/// A live profile's model.
#[derive(Clone, Debug)]
pub struct Target {
    pub model_id: String,
    /// The model's settings as `LlmModel` fields, for the transcript's header and a later replay.
    pub settings: Json,
    /// The conf's `api-config` patch when this model takes an evaluation seed.
    pub seed_base: Option<SeedBase>,
    /// Why it is sent no images ([`crate::registry::Target::sees_images`]): a task that attaches one needs them.
    pub blind: Option<String>,
}

/// The built-in engine merges these session options into each Generate request. Match
/// the native chat scripts' random seed range so every seed survives the JSON/JS round trip.
#[derive(Clone, Debug)]
pub struct SeedBase {
    options: Map<String, Json>,
    /// A level's patch takes precedence over the model options. Keep all levels,
    /// omitting their seeds for the run, only if one would override the run seed.
    reasoning: Option<String>,
    native: bool,
}

impl SeedBase {
    fn for_model(protocol: ProtocolId, model: &ModelConf) -> Option<Self> {
        let native = protocol == ProtocolId::Local
            && matches!(
                model.name.as_str(),
                "muse-glimmer-1.5-30b-int4"
                    | "nemochonk-nano-95b-a7b-preview-mxfp4_moe"
                    | "nemochonk-nano-95b-a7b-concise-v2-iq1_m"
                    | "nemochonk-nano-95b-a7b-concise-v2-q3_k"
                    | "muse-glimmer-1.5-30b-gsq-rco-iq3_xxs"
                    | "qwen4-35b-a3b-ud-q4_k_xl"
                    | "qwen4-35b-a3b-ud-iq4_nl"
                    | "qwen4-35b-a3b-ud-q3_k_xl"
                    | "qwen4-35b-a3b-gsq-rco-iq3_s"
            );
        if !native && protocol != ProtocolId::ChatCompletions {
            return None;
        }
        let reasoning = model
            .reasoning
            .values()
            .any(|patch| patch.get("seed").is_some())
            .then(|| {
                let mut levels = Map::new();
                for (level, patch) in &model.reasoning {
                    let mut patch = patch.clone();
                    if let Some(fields) = patch.as_object_mut() {
                        fields.remove("seed");
                    }
                    levels.insert(level.as_str().to_string(), patch);
                }
                Json::Object(levels).to_string()
            });
        Some(Self {
            options: model
                .api_config
                .as_ref()
                .and_then(Json::as_object)
                .cloned()
                .unwrap_or_default(),
            reasoning,
            native,
        })
    }

    fn options_for(&self, seed: u64) -> Result<Json, Error> {
        if self.native && seed > u64::from(u32::MAX) {
            return Err(Error::new("Native model evaluation seeds must fit in 32 bits"));
        }
        let mut options = self.options.clone();
        options.insert("seed".to_string(), json!(seed));
        Ok(Json::Object(options))
    }
}

/// What [`live`] or [`cast`] found.
pub enum Live<T> {
    Ready(T),
    /// A model is not there to answer (its endpoint takes no connection or has no key, its files are not here); why.
    Skip(String),
}

/// The models of `profile` ([`live`]); one that is not there to answer skips it all.
///
/// # Errors
///
/// Returns an error when the facade is off or there is no such model.
pub fn cast(factory: &ExecutionContextFactory, profile: &Profile) -> Result<Live<Cast>, Error> {
    let models = match profile {
        Profile::One(model) => {
            return Ok(match live(factory, model)? {
                Live::Ready(target) => Live::Ready(Cast::One(target)),
                Live::Skip(reason) => Live::Skip(reason),
            })
        }
        Profile::Mix { models, .. } => models,
    };
    let mut found = Vec::new();
    for bound in models {
        match live(factory, &bound.model)? {
            Live::Ready(target) => found.push((bound.clone(), target)),
            Live::Skip(reason) => return Ok(Live::Skip(format!("{} of {}: {reason}", bound.model, bound.feature))),
        }
    }
    Ok(Live::Ready(Cast::Mix(found)))
}

/// The registry's model `profile`, after checking that it is there to answer.
///
/// # Errors
///
/// Returns an error when the facade is off or there is no such model.
pub fn live(factory: &ExecutionContextFactory, profile: &str) -> Result<Live<Target>, Error> {
    let facade = facade(factory)?;
    let llm = crate::facade(factory);
    if !llm.enabled() {
        return Err(Error::new(
            "the llm-facade is disabled, so there is no model to evaluate",
        ));
    }
    let registry = quietly(|| llm.registry(&facade));
    let Some(model) = registry.models.get(profile) else {
        let known: Vec<&str> = registry.models.keys().map(String::as_str).collect();
        return Err(Error::new(format!(
            "there is no model {profile} in the llm-facade conf or the LlmModel rows (models: {}); the commented \
             local-qwen example in MoquiDefaultConf.xml is one to copy",
            known.join(", ")
        )));
    };
    let model = model.conf.clone();
    let endpoint = registry
        .endpoints
        .get(&model.endpoint)
        .map(|endpoint| endpoint.conf.clone())
        .ok_or_else(|| {
            Error::new(format!(
                "model {profile} names endpoint {}, which is not there",
                model.endpoint
            ))
        })?;
    if let Err(reason) = key_is_there(&endpoint)
        .and_then(|()| endpoint_answers(&endpoint))
        .and_then(|()| can_load(&endpoint, &model))
    {
        return Ok(Live::Skip(reason));
    }
    Ok(Live::Ready(Target {
        model_id: model.id.clone(),
        settings: settings(&model),
        seed_base: SeedBase::for_model(endpoint.protocol, &model),
        blind: registry
            .resolve_model(&model.id, ReasoningLevel::None)
            .map_or_else(|error| Some(error.to_string()), |target| why_blind(&target)),
    }))
}

/// Why `target` is sent no images; `None` when it is.
fn why_blind(target: &crate::registry::Target) -> Option<String> {
    if target.sees_images() {
        return None;
    }
    let local = (target.endpoint.protocol == ProtocolId::Local)
        .then(|| crate::local::blind(target))
        .flatten();
    Some(local.unwrap_or_else(|| "its vision is off".to_string()))
}

/// What the evaluation under way changed and started, undone when it ends however it does: at the end of [`Undo`], a
/// panic's unwinding included, and by [`put_back`] when the process is told to stop.
static UNDER_WAY: Mutex<Option<UnderWay>> = Mutex::new(None);

struct UnderWay {
    factory: Arc<ExecutionContextFactory>,
    rows: Rows,
    /// The agent run of the turn under way.
    run_id: Option<String>,
}

/// Undoes an evaluation when dropped.
pub struct Undo(());

impl Undo {
    /// An evaluation on `factory` begins here.
    pub fn begin(factory: &Arc<ExecutionContextFactory>) -> Self {
        put_back();
        *lock(&UNDER_WAY) = Some(UnderWay {
            factory: Arc::clone(factory),
            rows: Rows::default(),
            run_id: None,
        });
        Self(())
    }

    /// Whether the evaluation goes on.
    ///
    /// # Errors
    ///
    /// The process is stopping, and all was undone ([`put_back`]).
    pub fn under_way(&self) -> Result<(), Error> {
        lock(&UNDER_WAY).as_ref().map(|_| ()).ok_or_else(stopping)
    }

    /// Change rows, each kept as it was.
    ///
    /// # Errors
    ///
    /// `change`'s, or that the process is stopping.
    pub fn rows<T>(&self, change: impl FnOnce(&mut Rows) -> Result<T, Error>) -> Result<T, Error> {
        match &mut *lock(&UNDER_WAY) {
            Some(under_way) => change(&mut under_way.rows),
            None => Err(stopping()),
        }
    }

    /// Start a turn's run, which is canceled if the evaluation ends first.
    ///
    /// # Errors
    ///
    /// `start`'s, or that the process is stopping.
    pub fn run(&self, start: impl FnOnce() -> Result<Started, Error>) -> Result<Started, Error> {
        match &mut *lock(&UNDER_WAY) {
            Some(under_way) => {
                let started = start()?;
                under_way.run_id = Some(started.run_id.clone());
                Ok(started)
            }
            None => Err(stopping()),
        }
    }
}

fn stopping() -> Error {
    Error::new("the agent evaluation is stopping")
}

impl Drop for Undo {
    fn drop(&mut self) {
        put_back();
    }
}

/// How long a run that is canceled has to stop.
const STOP_WAIT: Duration = Duration::from_secs(4);

/// Undo the evaluation under way, if there is one: its open run canceled, and its workers' with it, so no other process
/// takes them up on the bindings as they were, then each row put back.
pub fn put_back() {
    let Some(mut under_way) = lock(&UNDER_WAY).take() else {
        return;
    };
    if let Some(run_id) = &under_way.run_id {
        let stopped = run::cancel_run(&under_way.factory, run_id, None).and_then(|state| {
            if state.is_terminal() {
                return Ok(state);
            }
            run::wait_for(&under_way.factory, run_id, STOP_WAIT)
        });
        if let Err(error) = stopped {
            tracing::error!("agent run {run_id} of the evaluation was not canceled: {error}");
        }
    }
    under_way.rows.restore(&under_way.factory);
}

/// The rows the harness wrote, each kept as it was first, to put back.
#[derive(Default)]
pub struct Rows {
    saved: Vec<(&'static str, &'static str, String, Option<EntityValue>)>,
    /// The agents whose reasoning level `--reasoning` set, with the level each had.
    reasoning: Vec<(String, Option<String>)>,
}

impl Rows {
    /// Bind `feature` to `model_id` at `reasoning`.
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be read or written.
    pub fn bind(
        &mut self,
        factory: &ExecutionContextFactory,
        feature: &str,
        model_id: &str,
        reasoning: &str,
    ) -> Result<(), Error> {
        let facade = facade(factory)?;
        quietly(|| {
            self.save(&facade, BINDING, "featureId", feature)?;
            put(
                &facade,
                BINDING,
                &[
                    ("featureId", feature),
                    ("modelId", model_id),
                    ("reasoningLevel", reasoning),
                ],
                false,
            )
        })
    }

    /// No daily token or cost quota for the run's users: an `LlmQuota` row of `ALL_USERS` with no limit, which the
    /// quota takes over the conf's daily limits (the most generous group row wins, and no limit is the largest). Every
    /// task runs as a user of the test database, so without it a live run of many tasks stops at the conf's
    /// `user-daily-tokens` part way through, with each later task failed at once.
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be read or written.
    pub fn lift_quota(&mut self, factory: &ExecutionContextFactory) -> Result<(), Error> {
        let facade = facade(factory)?;
        quietly(|| {
            self.save(&facade, QUOTA, "quotaId", EVAL_QUOTA)?;
            put(
                &facade,
                QUOTA,
                &[("quotaId", EVAL_QUOTA), ("userGroupId", "ALL_USERS"), ("period", "day")],
                true,
            )
        })
    }

    /// The replay model on the fake endpoint, with `recorded`'s settings (a transcript header's `model`); the fields
    /// it does not name are the defaults.
    ///
    /// # Errors
    ///
    /// Returns an error when a row cannot be written.
    pub fn replay_model(&mut self, factory: &ExecutionContextFactory, recorded: &Json) -> Result<(), Error> {
        let facade = facade(factory)?;
        // a recording holds only the steps' replies, so the replay model makes no side call (the intent hint, the
        // compaction summary, the schema repair), which would take the next recorded reply: the deterministic summary
        let mut fields: Vec<(String, String)> = vec![
            ("modelId".to_string(), REPLAY_MODEL.to_string()),
            ("llmEndpointId".to_string(), REPLAY_MODEL.to_string()),
            ("providerModel".to_string(), "replay".to_string()),
            ("sideCalls".to_string(), "N".to_string()),
        ];
        for field in SETTINGS {
            if let Some(value) = recorded.get(field).filter(|value| !value.is_null()) {
                let text = value.as_str().map_or_else(|| value.to_string(), str::to_string);
                fields.push((field.to_string(), text));
            }
        }
        let fields: Vec<(&str, &str)> = fields
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        quietly(|| {
            self.save(&facade, ENDPOINT, "llmEndpointId", REPLAY_MODEL)?;
            self.save(&facade, MODEL, "modelId", REPLAY_MODEL)?;
            put(
                &facade,
                ENDPOINT,
                &[
                    ("llmEndpointId", REPLAY_MODEL),
                    ("protocol", "fake"),
                    ("description", "Agent evaluation replay"),
                    ("isLocal", "Y"),
                ],
                false,
            )?;
            put(&facade, MODEL, &fields, true)
        })
    }

    /// Send `seed` to the model: its row's `apiConfigJson` is `base` (the conf's patch) with `seed` set.
    ///
    /// # Errors
    ///
    /// Returns an error when the seed is outside the model's range or the row cannot be written.
    pub fn seed(
        &mut self,
        factory: &ExecutionContextFactory,
        model_id: &str,
        base: &SeedBase,
        seed: u64,
    ) -> Result<(), Error> {
        let facade = facade(factory)?;
        let text = base.options_for(seed)?.to_string();
        let mut fields = vec![("modelId", model_id), ("apiConfigJson", text.as_str())];
        if let Some(levels) = base.reasoning.as_deref() {
            fields.push(("reasoningJson", levels));
        }
        quietly(|| {
            self.save(&facade, MODEL, "modelId", model_id)?;
            put(&facade, MODEL, &fields, false)
        })
    }

    /// Run `agent_id` at `level` (`--reasoning`): the agent's level is what a run uses over its feature's binding, so
    /// this sets the `AgentDefinition`'s, kept to put back. An agent that is not there is left alone.
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be read or written.
    pub fn agent_reasoning(
        &mut self,
        factory: &ExecutionContextFactory,
        agent_id: &str,
        level: ReasoningLevel,
    ) -> Result<(), Error> {
        let facade = facade(factory)?;
        quietly(|| {
            in_tx(&facade, || {
                let Some(mut row) = facade
                    .find(AGENT)?
                    .eq("agentId", Value::string(agent_id))
                    .disable_authz()
                    .one()?
                else {
                    return Ok(());
                };
                if !self.reasoning.iter().any(|(id, _)| id == agent_id) {
                    self.reasoning
                        .push((agent_id.to_string(), crate::text_of(&row, "reasoningLevel")));
                }
                row.set("reasoningLevel", Value::string(level.as_str()));
                row.update(&facade)
            })
        })
    }

    /// Put every row back as it was: a row that was there gets its fields again, one that was not is removed. A row
    /// that cannot be put back is logged and the others go on.
    pub fn restore(&mut self, factory: &ExecutionContextFactory) {
        let Ok(facade) = facade(factory) else {
            return;
        };
        for (agent_id, before) in self.reasoning.drain(..) {
            let done = quietly(|| {
                in_tx(&facade, || {
                    if let Some(mut row) = facade
                        .find(AGENT)?
                        .eq("agentId", Value::string(&agent_id))
                        .disable_authz()
                        .one()?
                    {
                        row.set("reasoningLevel", before.as_deref().map_or(Value::Null, Value::string));
                        row.update(&facade)?;
                    }
                    Ok(())
                })
            });
            if let Err(error) = done {
                tracing::error!(
                    "the reasoning level of agent {agent_id} the agent evaluation changed was not put back: {error}"
                );
            }
        }
        for (entity, key, id, before) in self.saved.drain(..).rev() {
            let done = quietly(|| {
                in_tx(&facade, || {
                    if let Some(now) = facade.find(entity)?.eq(key, Value::string(&id)).disable_authz().one()? {
                        now.delete(&facade)?;
                    }
                    if let Some(row) = &before {
                        row.create(&facade)?;
                    }
                    Ok(())
                })
            });
            if let Err(error) = done {
                tracing::error!("the {entity} row {id} the agent evaluation changed was not put back: {error}");
            }
        }
    }

    /// Keep the row of `entity` with the key `id` as it is now, the first time only.
    fn save(&mut self, facade: &EntityFacade, entity: &'static str, key: &'static str, id: &str) -> Result<(), Error> {
        if self
            .saved
            .iter()
            .any(|(saved, _, saved_id, _)| *saved == entity && saved_id == id)
        {
            return Ok(());
        }
        let row = facade.find(entity)?.eq(key, Value::string(id)).disable_authz().one()?;
        self.saved.push((entity, key, id.to_string(), row));
        Ok(())
    }
}

/// Write the row of `entity` with these fields (the first is its key): over the row there, or anew when `fresh`.
fn put(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)], fresh: bool) -> Result<(), Error> {
    in_tx(facade, || {
        let (key, id) = fields[0];
        let found = facade.find(entity)?.eq(key, Value::string(id)).disable_authz().one()?;
        let mut row = match found {
            Some(row) if fresh => {
                row.delete(facade)?;
                facade.make_value(entity)?
            }
            Some(row) => row,
            None => facade.make_value(entity)?,
        };
        for &(field, value) in fields {
            row.set(field, Value::string(value));
        }
        row.create_or_update(facade)
    })
}

fn facade(factory: &ExecutionContextFactory) -> Result<EntityFacade, Error> {
    factory
        .entity()
        .ok_or_else(|| Error::new("the entity facade is not installed"))
}

/// A model's settings as `LlmModel` fields, for a transcript's header.
pub fn settings(model: &ModelConf) -> Json {
    let behavior = &model.behavior;
    json!({
        "modelId": model.id,
        "endpointId": model.endpoint,
        "providerModel": model.name,
        "tier": model.tier.as_str(),
        "contextWindow": model.context_window,
        "maxOutput": model.max_output,
        "toolMode": match behavior.tool_mode { ToolMode::Native => "native", ToolMode::Json => "json" },
        "parallelToolCalls": behavior.parallel_tool_calls.map(|on| if on { "Y" } else { "N" }),
        "promptVariant": match behavior.prompt_variant { PromptVariant::Standard => "standard", PromptVariant::Small => "small" },
        "resultCapChars": behavior.result_cap_chars,
        "screenSize": behavior.screen_size.map(|(columns, rows)| format!("{columns}x{rows}")),
        "listLimit": behavior.list_limit,
        "catalogSize": behavior.catalog_size,
        "maxToolCalls": behavior.max_tool_calls,
        "reasoningReplay": match behavior.reasoning_replay {
            ReasoningReplay::None => "none",
            ReasoningReplay::Last => "last",
            ReasoningReplay::All => "all",
        },
        "intentPrefilter": if behavior.intent_hint { "hint" } else { "none" },
        "compactHighPercent": behavior.compact_high_percent,
        "imageMaxSide": behavior.image_max_side,
    })
}

/// The agents whose feature `feature` is, on their own or as workers.
fn agents_of(factory: &ExecutionContextFactory, feature: &str) -> Vec<AgentDef> {
    let read = facade(factory).and_then(|facade| quietly(|| facade.find(AGENT)?.disable_authz().list()));
    read.map(|rows| rows.values().iter().map(AgentDef::of).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|agent| worker_feature(agent) == feature || feature_of(agent) == feature)
        .collect()
}

/// The features of the agents that `agent_id` may give tasks to.
pub fn worker_features_of(factory: &ExecutionContextFactory, agent_id: &str) -> Vec<String> {
    let Ok(facade) = facade(factory) else {
        return Vec::new();
    };
    let agent = quietly(|| AgentDef::load(&facade, agent_id)).ok().flatten();
    let workers = agent.map(|agent| crate::tools::tasks::workers_of(&facade, &agent));
    let workers = workers.unwrap_or_default();
    workers
        .iter()
        .map(|worker| worker_feature(worker).to_string())
        .collect()
}

/// The reasoning level a feature's calls are made at: that of `agent_id`, or with none of the agents whose feature it
/// is when they are of one mind, which comes before its binding's ([`feature_reasoning`]).
pub fn level_used(factory: &ExecutionContextFactory, feature: &str, agent_id: Option<&str>) -> ReasoningLevel {
    let mut levels: Vec<Option<ReasoningLevel>> = agents_of(factory, feature)
        .into_iter()
        .filter(|agent| agent_id.is_none_or(|id| agent.agent_id == id))
        .map(|agent| agent.reasoning)
        .collect();
    levels.dedup();
    let own = match levels.as_slice() {
        [level] => *level,
        _ => None,
    };
    own.unwrap_or_else(|| feature_reasoning(factory, feature))
}

/// The reasoning level of the feature's binding, else low.
pub fn feature_reasoning(factory: &ExecutionContextFactory, feature: &str) -> ReasoningLevel {
    let Ok(facade) = facade(factory) else {
        return ReasoningLevel::Low;
    };
    let registry = quietly(|| crate::facade(factory).registry(&facade));
    registry
        .bindings
        .get(feature)
        .map_or(ReasoningLevel::Low, |binding| binding.conf.reasoning)
}

/// Whether the endpoint has the key it needs: one reached over https that is not marked local and sets no header of its
/// own for one, as a provider's is. `Err` says that it has none, for the skip line.
pub fn key_is_there(endpoint: &EndpointConf) -> Result<(), String> {
    let scheme = endpoint.url.trim().split("://").next().unwrap_or_default();
    let names_a_key = |name: &str| {
        let name = name.to_ascii_lowercase();
        ["auth", "key", "token"].iter().any(|word| name.contains(word))
    };
    let keyed = endpoint.resolved_key().is_some() || endpoint.headers.iter().any(|(name, _)| names_a_key(name));
    if keyed || endpoint.local || endpoint.protocol.in_process() || !scheme.eq_ignore_ascii_case("https") {
        return Ok(());
    }
    Err(format!(
        "endpoint {} has no key: set one, or mark it local if it takes none",
        endpoint.id
    ))
}

/// Whether a model of the built-in engine can be loaded here: the engine is in this build, the model's files are in its
/// store, and the helper has the GPU it wants and room for it. `Err` says what is missing, for the skip line.
fn can_load(endpoint: &EndpointConf, model: &ModelConf) -> Result<(), String> {
    if endpoint.protocol != ProtocolId::Local {
        return Ok(());
    }
    let status = crate::local::engine_for(model)
        .map_err(|error| error.message().to_string())?
        .status(model);
    match (status.built_in, status.downloaded) {
        (true, true) => {
            #[cfg(feature = "ml")]
            if let Some(why) = crate::local::admin::cannot_run(&model.name) {
                return Err(why);
            }
            Ok(())
        }
        (true, false) => Err(format!("model {} is not downloaded", model.name)),
        (false, _) => Err(format!("model {} is in no model catalog", model.name)),
    }
}

/// Whether the endpoint takes a connection: the `fake` and `local` protocols always do; another must accept a TCP connection on
/// its URL's host and port within a few seconds. `Err` says why not, for the skip line.
pub fn endpoint_answers(endpoint: &EndpointConf) -> Result<(), String> {
    if endpoint.protocol.in_process() {
        return Ok(());
    }
    let url = endpoint.url.trim();
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("endpoint {} has no URL with a scheme ({url:?})", endpoint.id))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let default_port = if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 };
    let has_port = if authority.starts_with('[') {
        authority.contains("]:")
    } else {
        authority.contains(':')
    };
    let host_port = if has_port {
        authority.to_string()
    } else {
        format!("{authority}:{default_port}")
    };
    let addresses: Vec<_> = host_port
        .to_socket_addrs()
        .map_err(|err| format!("endpoint {} at {url} does not resolve: {err}", endpoint.id))?
        .collect();
    let mut last = format!("endpoint {} at {url} has no address", endpoint.id);
    for address in addresses {
        match TcpStream::connect_timeout(&address, PROBE_TIMEOUT) {
            Ok(_) => return Ok(()),
            Err(err) => last = format!("endpoint {} at {url} does not answer: {err}", endpoint.id),
        }
    }
    Err(last)
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod tests;
