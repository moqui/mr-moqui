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
//! Images to a model (`plans/archive/Assist-Upgrades.md`, part E; docs/ai/Assist.md, Images).
//!
//! A message or a tool's result never holds a picture: it names a stored one ([`ImageRef`]), a part of an
//! `AgentArtifact` with its media type, size in pixels and hash. [`store`] makes and keeps it: once, upright and
//! without metadata, at the largest size any model takes ([`STORED_SIDE`]). [`send`] reads it for a request, scaled
//! for the model, or says in the text why the model is not shown it. [`tokens`] counts it, and says which are left out
//! when a conversation must give room. [`steady`] keeps what a model was sent the same in every later call. [`probe`] asks a
//! model whether it sees.

pub mod probe;
pub mod room;
pub mod send;
pub mod steady;
pub mod store;
pub mod tokens;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};

/// The long side of a stored image, in pixels: the most a model's `image-max-side` may ask for.
pub const STORED_SIDE: u32 = 2576;
/// The long side of an image as sent to a model with no `image-max-side`.
pub const DEFAULT_SIDE: u32 = 1568;
/// The smallest `image-max-side` taken: text in a smaller picture cannot be read.
const LEAST_SIDE: u32 = 256;
/// The images one tool result keeps.
pub const MAX_RESULT_IMAGES: usize = 10;

/// The long side an `image-max-side` gives, within what is stored.
pub fn side_of(setting: Option<u32>) -> u32 {
    setting.unwrap_or(DEFAULT_SIDE).clamp(LEAST_SIDE, STORED_SIDE)
}

/// A stored image a message or a tool result names: the `AgentArtifactPart` that has it, and what a request needs to
/// know of it without reading it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRef {
    pub artifact_id: String,
    pub part_seq: i64,
    /// What it is, for the line that names it: a file's name, or what a screenshot is of.
    pub name: String,
    pub media_type: String,
    pub width: u32,
    pub height: u32,
    /// Its bytes.
    pub size: u64,
    /// The SHA-256 of its bytes, in hex.
    pub sha256: String,
    /// Why it is no longer sent: its message keeps the line that names it. Stored with the message ([`tokens::marks`]),
    /// not with the image.
    #[serde(skip)]
    pub gone: Option<Gone>,
}

/// Why an image of a conversation is no longer sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    /// To give room ([`room`]).
    LeftOut,
    /// There was no room for it when it came, so the model never saw it ([`room`]).
    NoRoom,
    /// Its file is missing or changed, or cannot be scaled ([`steady`]).
    Lost,
}

impl ImageRef {
    /// The name the model reads for it, as an attached file's (`F12`).
    pub fn reference(&self) -> String {
        crate::assist::files::attachment_ref(&self.artifact_id)
    }

    fn key(&self) -> send::Key {
        (self.artifact_id.clone(), self.part_seq)
    }
}

/// An image a tool gives with its result.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolImage {
    /// One stored before, of the same user and conversation: the run checks that ([`store::keep`]).
    Stored(ImageRef),
    /// The bytes of one just taken. The run stores it with the result: a read tool runs under the read fence and
    /// writes nothing itself.
    Taken { name: String, bytes: Arc<[u8]> },
    /// The bytes of one a model made just now ([`crate::imagine`]), stored as a taken one with the file saying so.
    Made {
        name: String,
        bytes: Arc<[u8]>,
        model: String,
        seed: Option<u32>,
    },
}

/// The data of a tool result's part that names its images; `None` for a result with none.
pub fn result_data(images: &[ImageRef]) -> Option<Json> {
    (!images.is_empty()).then(|| json!({"images": images}))
}

/// The images a tool result's part names ([`result_data`]); one that does not read is left out.
pub fn of_result(data: &Map<String, Json>) -> Vec<ImageRef> {
    data.get("images")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(read_ref)
        .collect()
}

/// The image of an attached file, when its part's data names one (`image`).
pub fn of_file(data: &Map<String, Json>) -> Option<ImageRef> {
    data.get("image").and_then(read_ref)
}

fn read_ref(value: &Json) -> Option<ImageRef> {
    ImageRef::deserialize(value)
        .map_err(|error| tracing::error!("a stored message names an image that does not read: {error}"))
        .ok()
}
