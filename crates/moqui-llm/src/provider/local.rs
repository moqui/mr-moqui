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

//! The `local` protocol: chat on the built-in engine (plans/Machine-Learning.md §2.2, D12). It opens in this process,
//! as [`super::fake`] does. Chat on the engine comes with built-in chat models (M11), so until then a chat request to a
//! model on the local endpoint is refused with the code `notBuiltIn`, not retried; a fake model (`fake`, `fake:…`,
//! [`crate::local::is_fake`]) answers as the scripted fake does, scripts queued for the local endpoint's id included.
//! Embeddings, classification and speech do not come through here: the facade calls [`crate::local`] for them.

use std::time::Duration;

use moqui_lib::error::Error;
use serde_json::json;

use super::fake::{Fake, FakeDecoder};
use super::{Decoder, HttpCall, ModelRequest, Protocol, ProviderError};
use crate::registry::Target;
use moqui_core::outbound::OpenResponse;

pub struct Local;

/// The status of a refused chat request: Not Implemented.
const NOT_BUILT_IN_STATUS: u16 = 501;

impl Protocol for Local {
    fn id(&self) -> &'static str {
        "local"
    }

    fn encode(&self, request: &ModelRequest, target: &Target) -> Result<HttpCall, Error> {
        let mut call = Fake.encode(request, target)?;
        call.url = format!("local://{}", target.endpoint.id);
        Ok(call)
    }

    fn decoder(&self) -> Box<dyn Decoder> {
        Box::new(FakeDecoder::default())
    }

    fn classify(&self, status: u16, headers: &[(String, String)], body: &str) -> ProviderError {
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
        if crate::local::is_fake(&target.model.name) {
            return Fake.open(call, target, timeout, abort);
        }
        let body = json!({"error": {
            "code": "notBuiltIn",
            "message": format!(
                "model {} is on the built-in engine, which does not chat yet; bind a chat feature to a model on another endpoint",
                target.model.id
            ),
        }})
        .to_string();
        Ok(OpenResponse {
            status: NOT_BUILT_IN_STATUS,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            length: Some(body.len() as u64),
            reader: Box::new(std::io::Cursor::new(body.into_bytes())),
        })
    }
}
