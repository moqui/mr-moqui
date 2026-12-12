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
//! The model list (`GET /v1/models`, `GET /v1/models/{id}`) in OpenAI's shape.

use serde_json::{json, Value as Json};

/// A model of the list: its id and owner, and a chat model's `context_length` when it is known.
pub fn entry(id: &str, owned_by: &str, context_length: Option<u64>) -> Json {
    let mut model = json!({"id": id, "object": "model", "created": 0, "owned_by": owned_by});
    if let Some(context) = context_length {
        model["context_length"] = json!(context);
    }
    model
}

/// The list of `entries`.
pub fn list(entries: Vec<Json>) -> Json {
    json!({"object": "list", "data": entries})
}
