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

//! The context a local model server reports it runs a model with (plans/archive/LLM-A2A-Assist2.md AS6), which `probe#Model`
//! shows beside the configured window, since a window larger than the server runs overflows on the server instead of
//! being compacted here. Two servers say it:
//!
//! - llama.cpp: `GET /props`, `default_generation_settings.n_ctx`, the context one request gets (with `--parallel` a
//!   slot's share of the whole).
//! - LM Studio: `GET /api/v1/models`, the model's loaded instance `loaded_instances[].config.context_length`, else its
//!   `max_context_length` (what it can be loaded with).
//!
//! Any other server, an error or an answer of another shape is no report: nothing here is a failure of the probe. The
//! requests carry the endpoint's own auth header and go only to the endpoint's own host, as its model calls do.
//!
//! A model on the built-in engine (the `local` protocol, plans/archive/Machine-Learning.md §2.11) reports as such a
//! server does, through the engine ([`read_local`]): its settings' `contextLength` held to its file's context length,
//! else the file's.

use std::io::Read;
use std::time::Duration;

use serde_json::Value as Json;

use crate::conf::{EndpointConf, ModelConf, ProtocolId};

/// What a server reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reported {
    pub tokens: u64,
    /// The context the model runs with now; false is the most it can be loaded with.
    pub running: bool,
    /// Which server and request said it, for the admin: `llama.cpp /props`, `LM Studio /api/v1/models`.
    pub source: &'static str,
}

/// How long the built-in engine may take to say a model's context (it may load the model).
const LOCAL_TIMEOUT: Duration = Duration::from_secs(120);

/// The context a model on the built-in engine runs with, from the engine ([`crate::local::LocalEngine::context`]).
pub fn read_local(model: &ModelConf) -> Option<Reported> {
    let engine = crate::local::engine_for(model).ok()?;
    let tokens = engine
        .context(model, &crate::local::Call::within(LOCAL_TIMEOUT))
        .filter(|tokens| *tokens > 0)?;
    Some(Reported {
        tokens,
        running: true,
        source: "the built-in engine",
    })
}

/// A body read for a report, at most this long.
const MAX_BODY: u64 = 1 << 20;
const TIMEOUT: Duration = Duration::from_secs(5);

/// llama.cpp's `/props`: `default_generation_settings.n_ctx`.
pub fn from_props(json: &Json) -> Option<Reported> {
    let tokens = json
        .pointer("/default_generation_settings/n_ctx")
        .and_then(Json::as_u64)
        .filter(|tokens| *tokens > 0)?;
    Some(Reported {
        tokens,
        running: true,
        source: "llama.cpp /props",
    })
}

/// LM Studio's `/api/v1/models` for `model` (its key, id or path as the endpoint names it): a loaded instance's
/// `config.context_length`, else `max_context_length`. A model the list does not name is no report, never another's.
pub fn from_lm_studio(json: &Json, model: &str) -> Option<Reported> {
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    let list = json
        .get("models")
        .or_else(|| json.get("data"))
        .and_then(Json::as_array)
        .or_else(|| json.as_array())?;
    let entry = list.iter().find(|entry| {
        ["key", "id", "model", "path", "modelKey"]
            .iter()
            .any(|field| entry.get(*field).and_then(Json::as_str) == Some(model))
    })?;
    let loaded = entry
        .get("loaded_instances")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|instance| instance.pointer("/config/context_length").and_then(Json::as_u64))
        .find(|tokens| *tokens > 0);
    if let Some(tokens) = loaded {
        return Some(Reported {
            tokens,
            running: true,
            source: "LM Studio /api/v1/models",
        });
    }
    let tokens = entry
        .get("max_context_length")
        .and_then(Json::as_u64)
        .filter(|tokens| *tokens > 0)?;
    Some(Reported {
        tokens,
        running: false,
        source: "LM Studio /api/v1/models",
    })
}

/// The root of an endpoint's server: its URL without a trailing `/` or `/v1`.
pub fn server_root(endpoint: &EndpointConf) -> String {
    let url = endpoint.url.trim().trim_end_matches('/');
    url.strip_suffix("/v1").unwrap_or(url).to_string()
}

/// The context the endpoint's server reports for `model` (its provider name), asking llama.cpp's request first and
/// LM Studio's then; None when neither answers with one. An OpenAI-compatible endpoint only: a hosted API of another
/// protocol says no such thing.
pub fn read(endpoint: &EndpointConf, model: &str) -> Option<Reported> {
    if !matches!(endpoint.protocol, ProtocolId::ChatCompletions | ProtocolId::Responses) {
        return None;
    }
    let root = server_root(endpoint);
    if root.is_empty() {
        return None;
    }
    if let Some(reported) = get_json(endpoint, &format!("{root}/props"))
        .as_ref()
        .and_then(from_props)
    {
        return Some(reported);
    }
    get_json(endpoint, &format!("{root}/api/v1/models"))
        .as_ref()
        .and_then(|json| from_lm_studio(json, model))
}

/// The JSON a GET answers with 200, else None (logged at debug: most servers have neither request).
fn get_json(endpoint: &EndpointConf, url: &str) -> Option<Json> {
    let mut headers: Vec<(String, String)> = endpoint.headers.clone();
    if let Some(auth) = endpoint.auth() {
        headers.push(auth);
    }
    headers.push(("Accept".to_string(), "application/json".to_string()));
    let response = moqui_core::outbound::open(moqui_core::outbound::OpenRequest {
        method: moqui_core::outbound::Method::Get,
        url: url.to_string(),
        headers,
        body: None,
        timeout: Some(TIMEOUT),
        follow_redirects: false,
        // the endpoint's own host, as its model calls are (often a local model server)
        deny_internal: false,
        connect_timeout: Some(endpoint.connect_duration()),
    });
    let mut response = match response {
        Ok(response) if response.status == 200 => response,
        Ok(response) => {
            tracing::debug!("{url} answered {} with no context report", response.status);
            return None;
        }
        Err(error) => {
            tracing::debug!("{url} could not be read for a context report: {error}");
            return None;
        }
    };
    let mut body = Vec::new();
    if let Err(error) = response.reader.by_ref().take(MAX_BODY).read_to_end(&mut body) {
        tracing::debug!("{url}'s answer could not be read: {error}");
        return None;
    }
    serde_json::from_slice(&body).ok()
}

#[cfg(test)]
#[path = "reported_tests.rs"]
mod tests;
