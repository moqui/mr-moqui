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

//! The model registry (plan 4.2): the endpoints, models and feature bindings of the `llm-facade` conf merged with the
//! `LlmEndpoint`, `LlmModel` and `LlmFeatureBinding` rows, and the resolution of a feature, a tier or a model id to a
//! [`Target`] (an endpoint and a model) a provider call goes to.
//!
//! A row overrides the conf entry with the same id field by field: each field the row sets replaces the conf's, and an
//! empty one keeps it, so a row may only add prices to a conf model. A row with no conf entry is an entry of its own. A
//! row that does not read (a bad protocol, a reasoning patch that is not a JSON object) is left out or keeps the conf's
//! value, and is named in [`Registry::problems`]; the others still apply.
//!
//! The capability verdicts of `probe#Model` are `LlmModelCapability` rows: [`capabilities`], [`store_verdict`].

use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::conf::{
    json_object, parse_screen_size, BindConf, CacheTtl, EndpointConf, LlmConf, ModelConf, PromptVariant, ProtocolId,
    ReasoningLevel, ReasoningReplay, Secret, Tier, ToolMode,
};
use super::{decimal_of, flag_of, int_of, text_of};
use moqui_core::context::ErrorKind;
use moqui_core::entity::{EntityFacade, EntityValue};

const LLM_ENDPOINT: &str = "moqui.llm.LlmEndpoint";
const LLM_MODEL: &str = "moqui.llm.LlmModel";
const LLM_FEATURE_BINDING: &str = "moqui.llm.LlmFeatureBinding";
const LLM_MODEL_CAPABILITY: &str = "moqui.llm.LlmModelCapability";

/// Where an entry of the registry came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Conf,
    Database,
    /// A conf entry a row overrides.
    Both,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Conf => "conf",
            Source::Database => "database",
            Source::Both => "conf and database",
        }
    }

    fn with_row(self) -> Self {
        match self {
            Source::Conf | Source::Both => Source::Both,
            Source::Database => Source::Database,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Endpoint {
    pub conf: EndpointConf,
    pub source: Source,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub conf: ModelConf,
    pub source: Source,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub conf: BindConf,
    pub source: Source,
}

/// Why a model cannot take a call, and the kind of answer that is when a caller named the model ([`Registry::resolve_model`],
/// MD5-5): a model that is not there is `NotFound` and one turned off (disabled, or not local where only a local one will
/// do) `Conflict`, refusals a client does not retry; a configuration left incomplete (no provider model name, an endpoint
/// that is not configured or has no url) is a fault for an administrator to fix. A model a binding, a tier, a fallback or
/// an agent's conf names is the configuration's, so every reason it cannot take a call is a fault ([`Registry::resolve`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unusable {
    pub kind: ErrorKind,
    pub reason: String,
}

impl Unusable {
    fn of(kind: ErrorKind, reason: String) -> Self {
        Self { kind, reason }
    }

    fn fault(reason: String) -> Self {
        Self::of(ErrorKind::General, reason)
    }

    /// The reason as an error of its kind: a model the caller named.
    #[track_caller]
    fn error(self) -> Error {
        if self.kind == ErrorKind::General {
            Error::new(self.reason)
        } else {
            crate::refused(self.kind, self.reason)
        }
    }

    /// The reason as a fault: a model the configuration named.
    fn fault_error(self) -> Error {
        Error::new(self.reason)
    }
}

impl std::fmt::Display for Unusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

/// Where a provider call goes: the endpoint, the model on it and the reasoning level, and for a feature, the feature and
/// the model it fell back from.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub endpoint: EndpointConf,
    pub model: ModelConf,
    pub reasoning: ReasoningLevel,
    pub feature: Option<String>,
    /// The bound model, when it could not be used and this is its fallback.
    pub fell_back_from: Option<String>,
}

/// What a caller asks the registry for: a model id first, then a feature's binding, then a tier.
#[derive(Clone, Debug, Default)]
pub struct Want<'a> {
    pub model: Option<&'a str>,
    pub feature: Option<&'a str>,
    pub tier: Option<Tier>,
    /// Replaces the binding's level.
    pub reasoning: Option<ReasoningLevel>,
    /// Only endpoints marked local (an agent that handles sensitive data). A feature bound as local only is kept to
    /// them whatever this says ([`Registry::local_only`]).
    pub local_only: bool,
}

/// The endpoints, models and bindings in effect.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub(crate) managed: BTreeMap<String, Endpoint>,
    pub(crate) pools: BTreeMap<String, Vec<crate::helpers::pool::Member>>,
    /// The chat models of the `local` endpoint this server's local helper in a container answers now, by model id.
    pub(crate) contained: BTreeMap<String, crate::helpers::pool::Member>,
    pub(crate) non_chat: std::collections::BTreeSet<String>,
    pub endpoints: BTreeMap<String, Endpoint>,
    pub models: BTreeMap<String, Model>,
    pub bindings: BTreeMap<String, Binding>,
    /// The rows that did not read, each named with why.
    pub problems: Vec<String>,
}

impl Registry {
    /// The conf entries alone.
    pub fn from_conf(conf: &LlmConf) -> Self {
        let mut registry = Self::default();
        for endpoint in &conf.endpoints {
            registry.endpoints.insert(
                endpoint.id.clone(),
                Endpoint {
                    conf: endpoint.clone(),
                    source: Source::Conf,
                },
            );
        }
        for model in &conf.models {
            registry.models.insert(
                model.id.clone(),
                Model {
                    conf: model.clone(),
                    source: Source::Conf,
                },
            );
        }
        for bind in &conf.binds {
            registry.bindings.insert(
                bind.feature.clone(),
                Binding {
                    conf: bind.clone(),
                    source: Source::Conf,
                },
            );
        }
        registry
    }

    /// The conf entries with the rows over them, read through the entity cache.
    ///
    /// # Errors
    ///
    /// Returns an error when one of the three entities of them cannot be read at all.
    pub fn load(conf: &LlmConf, facade: &EntityFacade) -> Result<Self, Error> {
        let mut registry = Self::from_conf(conf);
        let rows = |entity: &str| -> Result<Vec<EntityValue>, Error> {
            Ok(facade
                .find(entity)?
                .use_cache(true)
                .disable_authz()
                .list()?
                .values()
                .to_vec())
        };
        registry.apply_endpoint_rows(&rows(LLM_ENDPOINT)?);
        registry.apply_model_rows(&rows(LLM_MODEL)?);
        registry.apply_binding_rows(&rows(LLM_FEATURE_BINDING)?);
        match (rows(crate::helpers::HELPER), rows(crate::helpers::MEMBER)) {
            (Ok(helpers), _) if helpers.is_empty() => {}
            (Ok(helpers), Ok(members)) => crate::helpers::pool::populate(&mut registry, &helpers, &members),
            (Err(error), _) | (_, Err(error)) => registry
                .problems
                .push(format!("Could not load ML helper pool: {error}")),
        }
        // the verdicts only add to the models: without them each has its default
        match rows(LLM_MODEL_CAPABILITY) {
            Ok(rows) => registry.apply_vision_rows(&rows),
            Err(error) => registry.problems.push(format!(
                "the LlmModelCapability rows could not be read, so no vision verdict applies: {error}"
            )),
        }
        Ok(registry)
    }

    pub fn apply_endpoint_rows(&mut self, rows: &[EntityValue]) {
        for row in rows {
            let Some(id) = text_of(row, "llmEndpointId") else {
                continue;
            };
            let protocol = match text_of(row, "protocol") {
                None => None,
                Some(text) => match ProtocolId::parse(&text) {
                    Some(protocol) => Some(protocol),
                    None => {
                        self.problems.push(format!(
                            "LlmEndpoint {id} protocol {text} is not {}; the row is left out",
                            ProtocolId::names()
                        ));
                        continue;
                    }
                },
            };
            let (mut endpoint, source) = match self.endpoints.remove(&id) {
                Some(known) => (known.conf, known.source.with_row()),
                None => (
                    EndpointConf::new(&id, protocol.unwrap_or(ProtocolId::ChatCompletions), ""),
                    Source::Database,
                ),
            };
            if let Some(protocol) = protocol {
                endpoint.protocol = protocol;
            }
            let row_url = text_of(row, "baseUrl");
            let secrets = row
                .secret_text("apiKey")
                .and_then(|key| Ok((key, row.secret_text("headersJson")?)));
            let (row_key, row_headers) = match secrets {
                Ok(secrets) => secrets,
                Err(problem) => {
                    self.problems.push(format!("LlmEndpoint {id} is left out: {problem}"));
                    continue;
                }
            };
            // the conf's key goes only to the conf's host: a row that moves the endpoint elsewhere brings its own, and an
            // address that does not parse is nobody's
            if let Some(url) = &row_url {
                let keyed = endpoint.api_key.is_some() || endpoint.api_key_env.is_some();
                let (from, to) = (origin(&endpoint.url), origin(url));
                if keyed && row_key.is_none() && (to.is_none() || to != from) {
                    endpoint.api_key = None;
                    endpoint.api_key_env = None;
                    let shown =
                        |origin: Option<String>| origin.unwrap_or_else(|| "an address that is no URL".to_string());
                    self.problems.push(format!(
                        "LlmEndpoint {id} moves the endpoint from {} to {}, so the conf's key is not sent; set a key on the row",
                        shown(from),
                        shown(to)
                    ));
                }
            }
            set_text(&mut endpoint.url, row_url);
            set_some(&mut endpoint.path, text_of(row, "path"));
            if let Some(key) = row_key {
                endpoint.api_key = Some(Secret(key));
                // the row's key wins over a conf property
                endpoint.api_key_env = None;
            }
            set_some(&mut endpoint.auth_header, text_of(row, "authHeader"));
            set_some(&mut endpoint.auth_scheme, text_of(row, "authScheme"));
            if let Some(text) = row_headers {
                match json_object(&text) {
                    Ok(serde_json::Value::Object(map)) => {
                        for (name, value) in map {
                            let value = value.as_str().map_or_else(|| value.to_string(), str::to_string);
                            endpoint.headers.retain(|(known, _)| !known.eq_ignore_ascii_case(&name));
                            endpoint.headers.push((name, value));
                        }
                    }
                    Ok(_) => {}
                    Err(problem) => self.problems.push(format!(
                        "LlmEndpoint {id} headersJson: {problem}; the conf headers are used"
                    )),
                }
            }
            if let Some(seconds) = int_of(row, "connectTimeout").and_then(|n| u64::try_from(n).ok()) {
                endpoint.connect_timeout = seconds;
            }
            if let Some(seconds) = int_of(row, "idleTimeout").and_then(|n| u64::try_from(n).ok()) {
                endpoint.idle_timeout = seconds;
            }
            set_some(&mut endpoint.max_concurrent, positive(row, "maxConcurrent"));
            set_flag(&mut endpoint.allow_private_network, flag_of(row, "allowPrivateNetwork"));
            set_flag(&mut endpoint.local, flag_of(row, "isLocal"));
            set_flag(&mut endpoint.disabled, flag_of(row, "disabled"));
            self.endpoints.insert(id, Endpoint { conf: endpoint, source });
        }
    }

    pub fn apply_model_rows(&mut self, rows: &[EntityValue]) {
        for row in rows {
            let Some(id) = text_of(row, "modelId") else {
                continue;
            };
            let (mut model, source) = match self.models.remove(&id) {
                Some(known) => (known.conf, known.source.with_row()),
                None => match text_of(row, "llmEndpointId") {
                    Some(endpoint) => (ModelConf::new(&id, endpoint, ""), Source::Database),
                    None => {
                        self.problems.push(format!(
                            "LlmModel {id} has no endpointId and no conf model; the row is left out"
                        ));
                        continue;
                    }
                },
            };
            set_text(&mut model.endpoint, text_of(row, "llmEndpointId"));
            set_text(&mut model.name, text_of(row, "providerModel"));
            if let Some(text) = text_of(row, "tier") {
                match Tier::parse(&text) {
                    Some(tier) => model.tier = tier,
                    None => self.problems.push(format!(
                        "LlmModel {id} tier {text} is not fast, balanced or thorough; it is left out"
                    )),
                }
            }
            set_some(&mut model.context_window, positive(row, "contextWindow"));
            set_some(&mut model.max_output, positive(row, "maxOutput"));
            set_some(&mut model.prices.input, decimal_of(row, "priceInput"));
            set_some(&mut model.prices.cached_input, decimal_of(row, "priceCachedInput"));
            set_some(&mut model.prices.cache_write, decimal_of(row, "priceCacheWrite"));
            set_some(&mut model.prices.output, decimal_of(row, "priceOutput"));
            set_text(&mut model.prices.currency, text_of(row, "currencyUomId"));
            if let Some(text) = text_of(row, "reasoningJson") {
                match json_object(&text) {
                    Ok(serde_json::Value::Object(levels)) => {
                        for (level_text, patch) in levels {
                            match (ReasoningLevel::parse(&level_text), patch) {
                                (Some(level), patch @ serde_json::Value::Object(_)) => {
                                    model.reasoning.insert(level, patch);
                                }
                                _ => self.problems.push(format!(
                                    "LlmModel {id} reasoningJson {level_text} is not a level with a JSON object; it is left out"
                                )),
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(problem) => self
                        .problems
                        .push(format!("LlmModel {id} reasoningJson: {problem}; it is left out")),
                }
            }
            if let Some(text) = text_of(row, "apiConfigJson") {
                match json_object(&text) {
                    Ok(mut patch) => {
                        if let Some(problem) = crate::conf::take_cache_key_flag(&mut patch) {
                            self.problems.push(format!("LlmModel {id} apiConfigJson: {problem}"));
                        }
                        model.api_config = Some(patch);
                    }
                    Err(problem) => self
                        .problems
                        .push(format!("LlmModel {id} apiConfigJson: {problem}; it is left out")),
                }
            }
            let behavior = &mut model.behavior;
            match text_of(row, "toolMode").as_deref() {
                None => {}
                Some("native") => behavior.tool_mode = ToolMode::Native,
                Some("json") => behavior.tool_mode = ToolMode::Json,
                Some(other) => self
                    .problems
                    .push(format!("LlmModel {id} toolMode {other} is not native or json")),
            }
            set_some(&mut behavior.parallel_tool_calls, flag_of(row, "parallelToolCalls"));
            match text_of(row, "promptVariant").as_deref() {
                None => {}
                Some("standard") => behavior.prompt_variant = PromptVariant::Standard,
                Some("small") => behavior.prompt_variant = PromptVariant::Small,
                Some(other) => self
                    .problems
                    .push(format!("LlmModel {id} promptVariant {other} is not standard or small")),
            }
            set_some(&mut behavior.result_cap_chars, positive(row, "resultCapChars"));
            set_some(
                &mut behavior.screen_size,
                text_of(row, "screenSize").and_then(|text| parse_screen_size(&text)),
            );
            set_some(&mut behavior.list_limit, positive(row, "listLimit"));
            set_some(&mut behavior.catalog_size, positive(row, "catalogSize"));
            match text_of(row, "reasoningReplay").as_deref() {
                None => {}
                Some("none") => behavior.reasoning_replay = ReasoningReplay::None,
                Some("last") => behavior.reasoning_replay = ReasoningReplay::Last,
                Some("all") => behavior.reasoning_replay = ReasoningReplay::All,
                Some(other) => self.problems.push(format!(
                    "LlmModel {id} reasoningReplay {other} is not none, last or all"
                )),
            }
            set_some(
                &mut behavior.temperature,
                decimal_of(row, "temperature").and_then(|value| value.to_string().parse().ok()),
            );
            set_some(&mut behavior.max_tool_calls, positive(row, "maxToolCalls"));
            set_some(&mut behavior.compact_high_percent, positive(row, "compactHighPercent"));
            set_some(&mut behavior.compact_low_percent, positive(row, "compactLowPercent"));
            set_some(&mut behavior.max_concurrency, positive(row, "maxConcurrency"));
            match text_of(row, "intentPrefilter").as_deref() {
                None => {}
                Some("none" | "off") => behavior.intent_hint = false,
                Some("hint") => behavior.intent_hint = true,
                Some(other) => self
                    .problems
                    .push(format!("LlmModel {id} intentPrefilter {other} is not none or hint")),
            }
            if let Some(on) = flag_of(row, "sideCalls") {
                behavior.no_side_calls = !on;
            }
            set_some(&mut behavior.prompt_cache_key, flag_of(row, "promptCacheKey"));
            if let Some(text) = text_of(row, "cacheTtl") {
                match CacheTtl::parse(&text) {
                    Some(ttl) => behavior.cache_ttl = ttl,
                    None => self
                        .problems
                        .push(format!("LlmModel {id} cacheTtl {text} is not 1h or 5m")),
                }
            }
            if let Some(text) = text_of(row, "promptCacheTtl") {
                match super::conf::prompt_cache_ttl(&text) {
                    Some(ttl) => behavior.prompt_cache_ttl = Some(ttl),
                    None => self
                        .problems
                        .push(format!("LlmModel {id} promptCacheTtl {text} is not 30m or 12h")),
                }
            }
            set_some(&mut behavior.image_max_side, positive(row, "imageMaxSide"));
            set_some(
                &mut model.chars_per_token,
                decimal_of(row, "charsPerToken").and_then(|value| value.to_string().parse().ok()),
            );
            set_flag(&mut model.disabled, flag_of(row, "disabled"));
            self.models.insert(id, Model { conf: model, source });
        }
    }

    /// The `vision` verdicts of the models: yes, or partly, is sent images.
    fn apply_vision_rows(&mut self, rows: &[EntityValue]) {
        for row in rows {
            let verdict = text_of(row, "verdict").as_deref().and_then(Verdict::parse);
            let model = text_of(row, "modelId").and_then(|id| self.models.get_mut(&id));
            if let (Some("vision"), Some(verdict), Some(model)) =
                (text_of(row, "capability").as_deref(), verdict, model)
            {
                model.conf.behavior.vision = Some(verdict != Verdict::No);
            }
        }
    }

    pub fn apply_binding_rows(&mut self, rows: &[EntityValue]) {
        for row in rows {
            let Some(feature) = text_of(row, "featureId") else {
                continue;
            };
            let (mut bind, source) = match self.bindings.remove(&feature) {
                Some(known) => (known.conf, known.source.with_row()),
                None => match text_of(row, "modelId") {
                    Some(model) => (
                        BindConf {
                            feature: feature.clone(),
                            model,
                            fallback: None,
                            reasoning: ReasoningLevel::Low,
                            local_only: false,
                        },
                        Source::Database,
                    ),
                    None => {
                        self.problems.push(format!(
                            "LlmFeatureBinding {feature} has no modelId and no conf bind; the row is left out"
                        ));
                        continue;
                    }
                },
            };
            set_text(&mut bind.model, text_of(row, "modelId"));
            set_some(&mut bind.fallback, text_of(row, "fallbackModelId"));
            set_flag(&mut bind.local_only, flag_of(row, "localOnly"));
            if let Some(text) = text_of(row, "reasoningLevel") {
                match ReasoningLevel::parse(&text) {
                    Some(level) => bind.reasoning = level,
                    None => self.problems.push(format!(
                        "LlmFeatureBinding {feature} reasoningLevel {text} is not none, low, medium, high or max; it is left out"
                    )),
                }
            }
            self.bindings.insert(feature, Binding { conf: bind, source });
        }
    }

    /// The model and its endpoint, or why they cannot take a call: an unknown or disabled model, a model with no
    /// provider name, an unknown or disabled endpoint, an endpoint with no URL, or one that is not local when
    /// `local_only`.
    /// The first usable model of exactly `tier` (by id), for a client that chose a tier: none when no model has it.
    pub fn tier_model(&self, tier: Tier, local_only: bool) -> Option<&str> {
        self.models
            .values()
            .find(|model| {
                model.conf.tier == tier && self.chats(&model.conf) && self.usable(&model.conf.id, local_only).is_ok()
            })
            .map(|model| model.conf.id.as_str())
    }

    /// A usable model on an endpoint marked local, of `tier` first, for calls that prefer one to what they are bound to
    /// (a private conversation's, [`crate::private`]).
    pub fn any_local(&self, tier: Tier, reasoning: ReasoningLevel) -> Option<Target> {
        self.tier_model(tier, true)
            .or_else(|| Tier::ALL.into_iter().find_map(|tier| self.tier_model(tier, true)))
            .and_then(|model_id| self.target(model_id, reasoning, true).ok())
    }

    /// Whether a tier or a fallback for an unreachable endpoint may pick `model`: not one on the built-in engine
    /// (protocol `local`), which embeds, classifies and speaks but does not chat yet (plans/archive/Machine-Learning.md
    /// §2.2, M11); such a model is reached by a binding or its id.
    fn chats(&self, model: &ModelConf) -> bool {
        !self.non_chat.contains(&model.id)
            && self
                .endpoints
                .get(&model.endpoint)
                .is_none_or(|endpoint| endpoint.conf.protocol != ProtocolId::Local)
    }

    /// The tiers some usable model has, in order: what a client may choose from.
    pub fn usable_tiers(&self, local_only: bool) -> Vec<Tier> {
        Tier::ALL
            .into_iter()
            .filter(|tier| self.tier_model(*tier, local_only).is_some())
            .collect()
    }

    /// The model `model_id` and its endpoint, when they can take a call.
    ///
    /// # Errors
    ///
    /// Why they cannot, with the kind of refusal that is ([`Unusable`]).
    pub fn usable(&self, model_id: &str, local_only: bool) -> Result<(&Model, &Endpoint), Unusable> {
        let model = self
            .models
            .get(model_id)
            .ok_or_else(|| Unusable::of(ErrorKind::NotFound, format!("model {model_id} is not configured")))?;
        if model.conf.disabled {
            return Err(Unusable::of(
                ErrorKind::Conflict,
                format!("model {model_id} is disabled"),
            ));
        }
        if model.conf.name.is_empty() {
            return Err(Unusable::fault(format!("model {model_id} has no provider model name")));
        }
        if model.conf.endpoint == crate::helpers::pool::POOL {
            let member = self
                .pools
                .get(model_id)
                .and_then(|p| p.iter().find(|m| !local_only || m.endpoint.local));
            let endpoint = member.and_then(|m| self.managed.get(&m.endpoint.id)).ok_or_else(|| {
                Unusable::of(
                    ErrorKind::Conflict,
                    format!(
                        "No available {}helper serves {model_id}",
                        if local_only { "local " } else { "" }
                    ),
                )
            })?;
            return Ok((model, endpoint));
        }
        let endpoint = self.endpoints.get(&model.conf.endpoint).ok_or_else(|| {
            Unusable::fault(format!(
                "model {model_id} names endpoint {}, which is not configured",
                model.conf.endpoint
            ))
        })?;
        if endpoint.conf.disabled {
            return Err(Unusable::of(
                ErrorKind::Conflict,
                format!("endpoint {} of model {model_id} is disabled", endpoint.conf.id),
            ));
        }
        if endpoint.conf.url.is_empty() && !endpoint.conf.protocol.in_process() {
            return Err(Unusable::fault(format!(
                "endpoint {} of model {model_id} has no url",
                endpoint.conf.id
            )));
        }
        if local_only && !endpoint.conf.local {
            return Err(Unusable::of(
                ErrorKind::Conflict,
                format!("endpoint {} of model {model_id} is not local", endpoint.conf.id),
            ));
        }
        if let Some(contained) = self
            .contained
            .get(model_id)
            .and_then(|member| self.managed.get(&member.endpoint.id))
        {
            return Ok((model, contained));
        }
        Ok((model, endpoint))
    }

    fn target(&self, model_id: &str, reasoning: ReasoningLevel, local_only: bool) -> Result<Target, Unusable> {
        let (model, endpoint) = self.usable(model_id, local_only)?;
        let mut endpoint = endpoint.conf.clone();
        if let Some(pool) = self.pools.get(model_id) {
            endpoint.members = pool
                .iter()
                .filter(|m| !local_only || m.endpoint.local)
                .cloned()
                .collect();
        } else if let Some(member) = self.contained.get(model_id) {
            endpoint.members = vec![member.clone()];
        }
        Ok(Target {
            endpoint,
            model: model.conf.clone(),
            reasoning,
            feature: None,
            fell_back_from: None,
        })
    }

    /// A model by id, one a caller named.
    ///
    /// # Errors
    ///
    /// Returns an error saying why the model cannot take a call, of the kind [`Unusable`] gives it.
    pub fn resolve_model(&self, model_id: &str, reasoning: ReasoningLevel) -> Result<Target, Error> {
        self.target(model_id, reasoning, false).map_err(Unusable::error)
    }

    /// Whether a call for `feature` keeps to endpoints marked local: the caller asks for it (`asked`, an agent's
    /// setting), or the feature's binding does.
    pub fn local_only(&self, feature: Option<&str>, asked: bool) -> bool {
        asked
            || feature
                .and_then(|feature| self.bindings.get(feature))
                .is_some_and(|binding| binding.conf.local_only)
    }

    /// The model bound to `feature`, else its fallback.
    ///
    /// # Errors
    ///
    /// Returns an error when the feature has no binding, or when neither model can take a call (naming both reasons).
    pub fn resolve_feature(&self, feature: &str) -> Result<Target, Error> {
        self.resolve(&Want {
            feature: Some(feature),
            ..Want::default()
        })
    }

    /// The first usable model of `tier` by id; with none, a balanced one, then any.
    ///
    /// # Errors
    ///
    /// Returns an error when no model is usable.
    pub fn resolve_tier(&self, tier: Tier) -> Result<Target, Error> {
        self.resolve(&Want {
            tier: Some(tier),
            ..Want::default()
        })
    }

    /// Where a call goes when `target`'s endpoint could not be reached at call time (a connect error or a timeout, not
    /// an answer of the model; plans/archive/Chat-Mesh.md §4.5): its binding's fallback when that is another model that
    /// can take a call, else the first usable model on another endpoint marked `local`, of the same tier first. Its
    /// `fell_back_from` names `target`'s model, or the one that stood in for already. None when there is nowhere else to go.
    pub fn unreachable_fallback(&self, target: &Target, local_only: bool) -> Option<Target> {
        let local_only = self.local_only(target.feature.as_deref(), local_only);
        let to = |model_id: &str| {
            self.target(model_id, target.reasoning, local_only)
                .ok()
                .filter(|next| next.endpoint.id != target.endpoint.id)
                .map(|mut next| {
                    next.feature = target.feature.clone();
                    let first = target.fell_back_from.as_ref().unwrap_or(&target.model.id);
                    next.fell_back_from = Some(first.clone()).filter(|first| *first != next.model.id);
                    next
                })
        };
        let bound = target
            .feature
            .as_deref()
            .and_then(|feature| self.bindings.get(feature))
            .and_then(|binding| binding.conf.fallback.as_deref())
            .filter(|fallback| *fallback != target.model.id)
            .and_then(to);
        if bound.is_some() {
            return bound;
        }
        let local = |same_tier: bool| {
            self.models
                .values()
                .filter(|model| !same_tier || model.conf.tier == target.model.tier)
                .filter(|model| self.chats(&model.conf))
                .filter(|model| {
                    self.endpoints
                        .get(&model.conf.endpoint)
                        .is_some_and(|endpoint| endpoint.conf.local)
                })
                .find_map(|model| to(&model.conf.id))
        };
        local(true).or_else(|| local(false))
    }

    /// What `want` asks for: its model, else its feature's binding (with the fallback), else its tier.
    ///
    /// # Errors
    ///
    /// Returns an error saying why nothing that was asked for can take a call: a fault, as the models it reaches are the
    /// configuration's (a model by an id a caller gave is [`Self::resolve_model`]).
    pub fn resolve(&self, want: &Want<'_>) -> Result<Target, Error> {
        let local_only = self.local_only(want.feature, want.local_only);
        if let Some(model_id) = want.model {
            return self
                .target(model_id, want.reasoning.unwrap_or_default(), local_only)
                .map_err(Unusable::fault_error);
        }
        if let Some(feature) = want.feature {
            let Some(binding) = self.bindings.get(feature) else {
                return match want.tier {
                    Some(_) => self.resolve(&Want {
                        feature: None,
                        ..want.clone()
                    }),
                    None => Err(Error::new(format!("no model is bound to feature {feature}"))),
                };
            };
            let reasoning = want.reasoning.unwrap_or(binding.conf.reasoning);
            let first = match self.target(&binding.conf.model, reasoning, local_only) {
                Ok(mut target) => {
                    target.feature = Some(feature.to_string());
                    return Ok(target);
                }
                Err(reason) => reason,
            };
            if let Some(fallback) = &binding.conf.fallback {
                return match self.target(fallback, reasoning, local_only) {
                    Ok(mut target) => {
                        target.feature = Some(feature.to_string());
                        target.fell_back_from = Some(binding.conf.model.clone());
                        Ok(target)
                    }
                    Err(second) => Err(Error::new(format!(
                        "feature {feature} has no usable model: {first}; fallback {second}"
                    ))),
                };
            }
            return Err(Error::new(format!("feature {feature} has no usable model: {first}")));
        }
        let tier = want.tier.unwrap_or_default();
        let reasoning = want.reasoning.unwrap_or_default();
        let usable = |wanted: Option<Tier>| {
            self.models.values().find(|model| {
                wanted.is_none_or(|tier| model.conf.tier == tier)
                    && self.chats(&model.conf)
                    && self.usable(&model.conf.id, local_only).is_ok()
            })
        };
        let model = usable(Some(tier))
            .or_else(|| usable(Some(Tier::Balanced)))
            .or_else(|| usable(None))
            .ok_or_else(|| Error::new(format!("no usable model for tier {}", tier.as_str())))?;
        self.target(&model.conf.id, reasoning, local_only)
            .map_err(Unusable::fault_error)
    }
}

/// `scheme://host:port` of a URL, lower case, with no user, path or default port: where a key goes, as the HTTP client reads
/// the URL (`moqui_lib::http::host_and_port` reads it by the same parser). `None` for one that does not parse or has no
/// host, where nothing is sent.
pub fn origin(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str().filter(|host| !host.is_empty())?;
    // the parser leaves out the scheme's default port
    let port = parsed.port().map_or_else(String::new, |port| format!(":{port}"));
    Some(format!("{}://{host}{port}", parsed.scheme()))
}

fn set_text(slot: &mut String, value: Option<String>) {
    if let Some(value) = value {
        *slot = value;
    }
}

fn set_some<T>(slot: &mut Option<T>, value: Option<T>) {
    if value.is_some() {
        *slot = value;
    }
}

fn set_flag(slot: &mut bool, value: Option<bool>) {
    if let Some(value) = value {
        *slot = value;
    }
}

fn positive(row: &EntityValue, field: &str) -> Option<u32> {
    int_of(row, field)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n > 0)
}

/// The capabilities `probe#Model` checks.
pub const CAPABILITIES: [&str; 7] = [
    "tools",
    "parallel-tools",
    "json-schema",
    "streaming",
    "reasoning-replay",
    "prompt-caching",
    "vision",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Yes,
    No,
    Partial,
}

impl Verdict {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "yes" => Some(Verdict::Yes),
            "no" => Some(Verdict::No),
            "partial" => Some(Verdict::Partial),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Yes => "yes",
            Verdict::No => "no",
            Verdict::Partial => "partial",
        }
    }
}

/// Who gave a verdict. An admin's is never replaced by a probe ("a 200 alone proves nothing").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerdictSource {
    Probe,
    Registry,
    Admin,
}

impl VerdictSource {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "probe" => Some(VerdictSource::Probe),
            "registry" => Some(VerdictSource::Registry),
            "admin" => Some(VerdictSource::Admin),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            VerdictSource::Probe => "probe",
            VerdictSource::Registry => "registry",
            VerdictSource::Admin => "admin",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityVerdict {
    pub capability: String,
    pub verdict: Verdict,
    pub source: VerdictSource,
    /// Milliseconds since the epoch.
    pub probe_date: Option<i64>,
    pub evidence: Option<String>,
}

/// The stored verdicts of a model, by capability.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn capabilities(facade: &EntityFacade, model_id: &str) -> Result<BTreeMap<String, CapabilityVerdict>, Error> {
    let mut out = BTreeMap::new();
    for row in facade
        .find(LLM_MODEL_CAPABILITY)?
        .eq("modelId", Value::string(model_id))
        .use_cache(true)
        .disable_authz()
        .list()?
        .iter()
    {
        let (Some(capability), Some(verdict)) = (
            text_of(row, "capability"),
            text_of(row, "verdict").as_deref().and_then(Verdict::parse),
        ) else {
            continue;
        };
        out.insert(
            capability.clone(),
            CapabilityVerdict {
                capability,
                verdict,
                source: text_of(row, "source")
                    .as_deref()
                    .and_then(VerdictSource::parse)
                    .unwrap_or(VerdictSource::Registry),
                probe_date: row.get("probeDate").and_then(super::millis_of),
                evidence: text_of(row, "evidence"),
            },
        );
    }
    Ok(out)
}

/// Store a verdict. A probe's or the registry's does not replace an admin's; then nothing is written and the result is
/// false.
///
/// # Errors
///
/// Returns an error when the row cannot be read or written.
pub fn store_verdict(
    facade: &EntityFacade,
    model_id: &str,
    capability: &str,
    verdict: Verdict,
    source: VerdictSource,
    evidence: Option<&str>,
) -> Result<bool, Error> {
    let existing = facade
        .find(LLM_MODEL_CAPABILITY)?
        .eq("modelId", Value::string(model_id))
        .eq("capability", Value::string(capability))
        .use_cache(false)
        .disable_authz()
        .one()?;
    if source != VerdictSource::Admin
        && existing
            .as_ref()
            .and_then(|row| text_of(row, "source"))
            .is_some_and(|known| known == VerdictSource::Admin.as_str())
    {
        return Ok(false);
    }
    let mut row = match existing {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(LLM_MODEL_CAPABILITY)?;
            row.set("modelId", Value::string(model_id));
            row.set("capability", Value::string(capability));
            row
        }
    };
    row.set("verdict", Value::string(verdict.as_str()));
    row.set("source", Value::string(source.as_str()));
    row.set("probeDate", moqui_core::user::now_value());
    row.set("evidence", evidence.map_or(Value::Null, Value::string));
    row.create_or_update(facade)?;
    Ok(true)
}
