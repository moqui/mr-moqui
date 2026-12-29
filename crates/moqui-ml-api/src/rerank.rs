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
//! Rerank (`POST /v1/rerank`), which OpenAI's API has none of, in the shape llama.cpp's server and vLLM serve (Jina's
//! and Cohere's; plans/archive/Candle-Vulkan.md §6): a `query` and its `documents` (texts, or objects with a `text`) read
//! ([`read`]), and each document's relevance written best first ([`answer`]), the first `top_n` of them, each with its
//! `index` in the request and, with `return_documents`, its text. The model reads the query beside each document, so
//! the query is bounded on its own ([`MAX_QUERY_CHARS`]) as well as with the documents ([`MAX_PROMPT_CHARS`]).

use serde_json::{json, Map, Value as Json};

use crate::chat::MAX_PROMPT_CHARS;
use crate::request::model_in;
use crate::ApiError;

/// The fields of a rerank request; any other is refused.
pub const FIELDS: [&str; 6] = ["model", "query", "documents", "top_n", "return_documents", "user"];
/// The most documents of a request.
pub const MAX_DOCUMENTS: usize = 1000;
/// The most characters of the query, which the model reads once a document.
pub const MAX_QUERY_CHARS: usize = 4000;

/// A rerank request.
#[derive(Clone, Debug, PartialEq)]
pub struct Rerank {
    /// The model the request names.
    pub model: String,
    pub query: String,
    pub documents: Vec<String>,
    /// The most results given (all when none).
    pub top_n: Option<usize>,
    /// Each result with its document's text.
    pub return_documents: bool,
    /// The characters of the query and the documents.
    pub prompt_chars: usize,
}

fn bad(param: &str, message: &str) -> ApiError {
    ApiError::invalid(Some(param), "invalid_value", message)
}

/// A rerank request's body (as [`crate::request::parse_body`] reads it, or a body of the caller's): a `model`, a
/// `query` that is not blank and at most [`MAX_QUERY_CHARS`], 1 to [`MAX_DOCUMENTS`] documents (texts, or objects with
/// a `text`), within [`MAX_PROMPT_CHARS`] with the query, a `top_n` above 0 and `return_documents`.
///
/// # Errors
///
/// The 400 naming what is wrong.
pub fn read(body: &Json) -> Result<Rerank, ApiError> {
    let Json::Object(fields) = body else {
        return Err(ApiError::invalid(
            None,
            "invalid_json",
            "the request body must be a JSON object",
        ));
    };
    if let Some(field) = fields.keys().find(|key| !FIELDS.contains(&key.as_str())) {
        return Err(ApiError::invalid(
            Some(field),
            "unsupported_parameter",
            &format!("{field} is not a rerank parameter"),
        ));
    }
    let model = model_in(fields)?;
    let query = match fields.get("query") {
        Some(Json::String(query)) if !query.trim().is_empty() => query.clone(),
        _ => return Err(bad("query", "query must be the text the documents are ranked against")),
    };
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(bad("query", &format!("query is at most {MAX_QUERY_CHARS} characters")));
    }
    let documents = documents_of(fields)?;
    let prompt_chars = query.chars().count() + documents.iter().map(|text| text.chars().count()).sum::<usize>();
    if prompt_chars > MAX_PROMPT_CHARS {
        return Err(ApiError::invalid(
            Some("documents"),
            "context_length_exceeded",
            &format!("the query and documents are over {MAX_PROMPT_CHARS} characters"),
        ));
    }
    let top_n = match fields.get("top_n") {
        None | Some(Json::Null) => None,
        Some(value) => match value.as_u64().filter(|n| *n > 0) {
            Some(n) => Some(usize::try_from(n).unwrap_or(usize::MAX)),
            None => return Err(bad("top_n", "top_n must be a whole number above 0")),
        },
    };
    let return_documents = match fields.get("return_documents") {
        None | Some(Json::Null) => false,
        Some(Json::Bool(flag)) => *flag,
        Some(_) => return Err(bad("return_documents", "return_documents must be true or false")),
    };
    Ok(Rerank {
        model,
        query,
        documents,
        top_n,
        return_documents,
        prompt_chars,
    })
}

/// The documents: a list of 1 to [`MAX_DOCUMENTS`] texts, or of objects with a `text` (Cohere's and Jina's).
fn documents_of(fields: &Map<String, Json>) -> Result<Vec<String>, ApiError> {
    let Some(items) = fields
        .get("documents")
        .and_then(Json::as_array)
        .filter(|items| !items.is_empty())
    else {
        return Err(bad("documents", "documents must be a list of at least one text"));
    };
    if items.len() > MAX_DOCUMENTS {
        return Err(bad("documents", &format!("at most {MAX_DOCUMENTS} documents")));
    }
    items
        .iter()
        .enumerate()
        .map(|(at, item)| {
            item.as_str()
                .or_else(|| item.get("text").and_then(Json::as_str))
                .map(str::to_string)
                .ok_or_else(|| {
                    bad(
                        "documents",
                        &format!("documents[{at}] is not a text or an object with a text"),
                    )
                })
        })
        .collect()
}

/// A score as JSON can hold it: an infinity as the largest finite number of its sign, a NaN (no score) as the lowest.
fn finite(score: f32) -> f32 {
    if score.is_nan() {
        f32::MIN
    } else {
        score.clamp(f32::MIN, f32::MAX)
    }
}

/// The answer to `rerank` of `model`: each document's score (`scores`, in the request's order) best first, a NaN after
/// every number, ties in the request's order, the first `top_n`, with the prompt's tokens; each score written finite
/// ([`finite`]).
///
/// # Errors
///
/// A 500 `server_error` when there is not one score for each document (the engine's fault, not the caller's).
pub fn answer(model: &str, rerank: &Rerank, scores: &[f32], prompt_tokens: u64) -> Result<Json, ApiError> {
    if scores.len() != rerank.documents.len() {
        return Err(ApiError::new(
            500,
            "server_error",
            None,
            None,
            &format!(
                "the model gave {} scores for {} documents",
                scores.len(),
                rerank.documents.len()
            ),
        ));
    }
    let mut ranked: Vec<(usize, f32)> = scores.iter().copied().enumerate().collect();
    ranked.sort_by(|a, b| {
        a.1.is_nan()
            .cmp(&b.1.is_nan())
            .then_with(|| {
                if a.1.is_nan() {
                    std::cmp::Ordering::Equal
                } else {
                    b.1.total_cmp(&a.1)
                }
            })
            .then(a.0.cmp(&b.0))
    });
    ranked.truncate(rerank.top_n.unwrap_or(usize::MAX));
    let results: Vec<Json> = ranked
        .into_iter()
        .map(|(index, score)| {
            let mut result = json!({"index": index, "relevance_score": finite(score)});
            if rerank.return_documents {
                if let Some(text) = rerank.documents.get(index) {
                    result["document"] = json!({"text": text});
                }
            }
            result
        })
        .collect();
    Ok(json!({
        "id": crate::new_id("rerank-"),
        "object": "list",
        "model": model,
        "results": results,
        "usage": {"prompt_tokens": prompt_tokens, "total_tokens": prompt_tokens},
    }))
}

#[cfg(test)]
#[path = "rerank_tests.rs"]
mod tests;
