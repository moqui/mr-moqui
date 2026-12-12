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
//! Embeddings (docs/ai/Gateway.md): a request's `input` (a text or a list of texts; token arrays are refused) and its
//! `encoding_format` read ([`read`]), the vectors' size held to a `dimensions` asked for ([`check_dimensions`]; the
//! built-in engine does not shorten vectors), and OpenAI's list written ([`answer`]: `encoding_format` `base64` gives
//! each vector as base64 of its little-endian 32-bit floats, as OpenAI does).

use serde_json::{json, Value as Json};

use crate::ApiError;

/// What an embeddings request asks.
#[derive(Clone, Debug, PartialEq)]
pub struct EmbedAsk {
    pub texts: Vec<String>,
    /// `encoding_format` `base64`.
    pub base64: bool,
    /// The `dimensions` asked for, as given.
    pub dimensions: Option<Json>,
}

fn refused(message: &str) -> ApiError {
    ApiError::invalid(None, "invalid_value", message)
}

/// An embeddings request's body ([`crate::request::prepare`]'s checked fields, or the body sent on).
///
/// # Errors
///
/// The 400 of an unknown encoding or input that is not text.
pub fn read(body: &Json) -> Result<EmbedAsk, ApiError> {
    let base64 = match body.get("encoding_format").and_then(Json::as_str) {
        None | Some("float") => false,
        Some("base64") => true,
        Some(other) => return Err(refused(&format!("encoding_format {other} is not float or base64"))),
    };
    let texts: Vec<String> = match body.get("input") {
        Some(Json::String(text)) => vec![text.clone()],
        Some(Json::Array(items)) if !items.is_empty() => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<Vec<String>>>()
            .ok_or_else(|| refused("the built-in engine embeds text: input is a string or a list of strings"))?,
        _ => return Err(refused("input is a string or a list of strings")),
    };
    Ok(EmbedAsk {
        texts,
        base64,
        dimensions: body.get("dimensions").filter(|value| !value.is_null()).cloned(),
    })
}

/// The `dimensions` asked for, against the `size` of `model`'s vectors.
///
/// # Errors
///
/// The 400 of dimensions other than the model's own.
pub fn check_dimensions(ask: &EmbedAsk, size: usize, model: &str) -> Result<(), ApiError> {
    match &ask.dimensions {
        Some(asked) if asked.as_u64() != Some(size as u64) => Err(refused(&format!(
            "model {model} gives vectors of {size} dimensions and does not shorten them; dimensions {asked} is refused"
        ))),
        _ => Ok(()),
    }
}

/// OpenAI's list of `vectors` of `model`, with the prompt's tokens.
pub fn answer(model: &str, vectors: Vec<Vec<f32>>, base64: bool, prompt_tokens: u64) -> Json {
    let data: Vec<Json> = vectors
        .into_iter()
        .enumerate()
        .map(|(index, vector)| {
            let embedding = if base64 {
                use base64::Engine as _;
                let bytes: Vec<u8> = vector.iter().flat_map(|value| value.to_le_bytes()).collect();
                Json::String(base64::engine::general_purpose::STANDARD.encode(bytes))
            } else {
                json!(vector)
            };
            json!({"object": "embedding", "index": index, "embedding": embedding})
        })
        .collect();
    json!({
        "object": "list",
        "data": data,
        "model": model,
        "usage": {"prompt_tokens": prompt_tokens, "total_tokens": prompt_tokens},
    })
}

#[cfg(test)]
#[path = "embeddings_tests.rs"]
mod tests;
