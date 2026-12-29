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

//! The `local` protocol: chat on the built-in engine (plans/archive/Machine-Learning.md §2.2, §2.11, D12, D41). It opens in this
//! process, as [`super::fake`] does: the request goes to the engine's `chat` mode ([`crate::local::chat`]: the messages,
//! tools and options a chat script takes), and its text comes back as the fake protocol's events, tool calls read out
//! of it per template family. An engine's refusal is an error of its own code (`notBuiltIn` without the engine or the
//! model, `notDownloaded`, `invalid`), not retried; a failure of the engine is a server error. `fake:chat` is answered
//! by the fake engine's chat through the same path; any other fake model (`fake`, `fake:…`,
//! [`crate::local::is_fake`]) answers as the scripted fake does, scripts queued for the local endpoint's id included.
//! Embeddings, classification and speech do not come through here: the facade calls [`crate::local`] for them.

use std::time::Duration;

use moqui_lib::error::Error;
use serde_json::json;

use super::fake::{Fake, FakeDecoder};
use super::sse::Frame;
use super::{Decoder, HttpCall, ModelRequest, Protocol, ProviderError, ProviderEvent, ReplayItem};
use crate::registry::Target;
use moqui_core::outbound::OpenResponse;

pub struct Local;

/// The status of a refused chat request: Not Implemented.
const NOT_BUILT_IN_STATUS: u16 = 501;

/// Whether a model is answered by the scripted fake protocol: a fake name but the fake engine's chat, `fake:chat`.
fn scripted_fake(name: &str) -> bool {
    crate::local::is_fake(name) && name != "fake:chat"
}

/// The fake protocol's events, and the engine's error (`local_error`) as the error of its code.
#[derive(Debug, Default)]
pub struct LocalDecoder {
    inner: FakeDecoder,
    // Only a template that requests reasoning replay sets this on its reasoning events.
    reasoning: String,
}

impl Decoder for LocalDecoder {
    fn frame(&mut self, frame: &Frame, out: &mut Vec<ProviderEvent>) {
        if let Ok(event) = serde_json::from_str::<serde_json::Value>(&frame.data) {
            let kind = event["type"].as_str();
            if kind == Some("reasoning") && event["replay"] == true {
                self.reasoning.push_str(event["delta"].as_str().unwrap_or_default());
            } else if kind == Some("finish") && !self.reasoning.is_empty() {
                out.push(ProviderEvent::Replay(ReplayItem::ReasoningContent {
                    text: std::mem::take(&mut self.reasoning),
                }));
            } else if kind == Some("local_error") {
                let text = |key: &str| event.get(key).and_then(serde_json::Value::as_str).unwrap_or("");
                let error = crate::local::chat::error_of(text("code"), text("message"));
                // the decoder is done: a finish of the error, and no closing one
                self.inner.body(&serde_json::Value::Null, &mut Vec::new());
                out.push(ProviderEvent::Finish(error.to_provider().into_finish()));
                return;
            }
        }
        self.inner.frame(frame, out);
    }

    fn end(&mut self, out: &mut Vec<ProviderEvent>) {
        self.inner.end(out);
    }

    fn body(&mut self, body: &serde_json::Value, out: &mut Vec<ProviderEvent>) {
        self.inner.body(body, out);
    }
}

impl Protocol for Local {
    fn id(&self) -> &'static str {
        "local"
    }

    fn encode(&self, request: &ModelRequest, target: &Target) -> Result<HttpCall, Error> {
        if scripted_fake(&target.model.name) {
            let mut call = Fake.encode(request, target)?;
            call.url = format!("local://{}", target.endpoint.id);
            return Ok(call);
        }
        Ok(HttpCall {
            url: format!("local://{}", target.endpoint.id),
            headers: Vec::new(),
            body: crate::local::chat::encode(request, target),
        })
    }

    fn decoder(&self) -> Box<dyn Decoder> {
        Box::new(LocalDecoder::default())
    }

    fn classify(&self, status: u16, headers: &[(String, String)], body: &str) -> ProviderError {
        let json: Option<serde_json::Value> = serde_json::from_str(body).ok();
        let code = json
            .as_ref()
            .and_then(|json| json.pointer("/error/code"))
            .and_then(serde_json::Value::as_str);
        let message = json
            .as_ref()
            .and_then(|json| json.pointer("/error/message"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if let Some(code @ ("notBuiltIn" | "notDownloaded" | "invalid" | "failed" | "timeout" | "canceled")) = code {
            let mut error = crate::local::chat::error_of(code, message).to_provider();
            error.status = Some(status);
            return error;
        }
        let mut error = super::classify::classify_http(status, headers, body);
        if status == NOT_BUILT_IN_STATUS {
            error.class = super::ErrorClass::BadRequest;
            error.code = Some("notBuiltIn".to_string());
        }
        error
    }

    fn open(
        &self,
        call: &HttpCall,
        target: &Target,
        timeout: Duration,
        abort: &super::pump::Abort,
    ) -> Result<OpenResponse, Error> {
        if scripted_fake(&target.model.name) {
            return Fake.open(call, target, timeout, abort);
        }
        let engine = match crate::local::engine_for(&target.model) {
            Ok(engine) => engine,
            Err(error) => {
                let status = match error {
                    crate::local::LocalError::NotBuiltIn(_) => NOT_BUILT_IN_STATUS,
                    _ => 400,
                };
                let body = json!({"error": {"code": error.code(), "message": error.message()}}).to_string();
                return Ok(OpenResponse {
                    status,
                    headers: vec![("content-type".to_string(), "application/json".to_string())],
                    length: Some(body.len() as u64),
                    reader: Box::new(std::io::Cursor::new(body.into_bytes())),
                });
            }
        };
        Ok(crate::local::chat::open_stream(
            engine,
            &call.body,
            &target.model,
            timeout,
            abort,
        ))
    }
}
