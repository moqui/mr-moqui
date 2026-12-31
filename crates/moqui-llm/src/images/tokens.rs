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
//! What the images of a request cost in tokens, and when the older ones are left out.
//!
//! Their tokens are counted apart from the text's: the estimate of a text learns its characters a token from what the
//! provider reports ([`crate::tokens`]), which an image's tokens would skew. So the count an estimate starts from is
//! the reported one less these, and these are added again for the images sent now.
//!
//! An image is left out only by a compaction ([`crate::window::compact`], in the order of [`super::room`]), or when a
//! request would pass what its provider takes ([`super::send::Limits`]): a message that changes loses the provider's cache of all
//! after it. Which were left out is stored with their message ([`mark`], [`marks`]), so the next call sends the same.

use serde_json::{json, Map, Value as Json};

use moqui_core::service::model_image::fitted;

use super::send::Limits;
use super::{side_of, Gone, ImageRef, STORED_SIDE};
use crate::provider::ModelRequest;
use crate::registry::Target;

/// The newest images a compaction keeps as long as it can.
pub const KEEP_IMAGES: usize = 2;
/// The tokens of the line that names an image, about.
const LINE_TOKENS: u64 = 40;
/// The side of Claude's visual tokens, in pixels.
const CLAUDE_PATCH: u32 = 28;
/// The patch other models are counted by: OpenAI's newer models and Qwen take one token for 32 by 32 pixels, and those
/// that count by tiles come near it. An estimate: nothing but the provider's report gives the number.
const OTHER_PATCH: u32 = 32;
/// Claude scales an image down to this many tokens: the models before 4.7, and those since.
const CLAUDE_CAP: u64 = 1568;
const CLAUDE_LARGE_CAP: u64 = 4784;

/// How a model counts images, and how many a request to it may carry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageRule {
    /// Whether the model sees at all; with no sight an image costs its line.
    pub sees: bool,
    side: u32,
    patch: u32,
    /// The most tokens of one image.
    cap: u64,
    /// The built-in engine's own rule, which sizes an image to whole tokens itself.
    engine: bool,
    pub limits: Limits,
}

impl ImageRule {
    pub fn of(target: &Target) -> Self {
        let side = side_of(target.model.behavior.image_max_side);
        let (patch, cap) = if !target.is_claude() {
            (OTHER_PATCH, u64::MAX)
        } else if takes_large(&target.model.name) {
            (CLAUDE_PATCH, CLAUDE_LARGE_CAP)
        } else {
            (CLAUDE_PATCH, CLAUDE_CAP)
        };
        Self {
            sees: target.sees_images(),
            side,
            patch,
            cap,
            engine: crate::local::is_local(target),
            limits: Limits::of(target),
        }
    }

    /// The tokens of `images`, each with the line that names it.
    pub fn tokens<'a>(&self, images: impl IntoIterator<Item = &'a ImageRef>) -> u64 {
        images
            .into_iter()
            .map(|image| {
                if !self.sees || image.gone.is_some() {
                    return LINE_TOKENS;
                }
                let (width, height) = fitted(image.width, image.height, self.side);
                self.patches(width, height) + LINE_TOKENS
            })
            .sum()
    }

    /// The tokens of an image a gateway's client sends as it is: the provider scales it down itself, at most to
    /// [`STORED_SIDE`], the largest any takes.
    pub fn as_sent(&self, width: u32, height: u32) -> u64 {
        if self.engine {
            return self.patches(width, height);
        }
        let (width, height) = fitted(width, height, STORED_SIDE);
        self.patches(width, height)
    }

    fn patches(&self, width: u32, height: u32) -> u64 {
        #[cfg(feature = "ml")]
        if self.engine {
            // with the two tokens around it
            return moqui_ml_proto::image::tokens(width, height) + 2;
        }
        let patches = u64::from(width.div_ceil(self.patch)) * u64::from(height.div_ceil(self.patch));
        patches.min(self.cap)
    }

    /// The tokens of a request's images, and of its sounds.
    pub fn of_request(&self, request: &ModelRequest) -> u64 {
        self.tokens(request.history.iter().flat_map(|message| &message.images))
            + request.sounds.iter().map(|sound| sound.tokens()).sum::<u64>()
    }

    /// Whether `images` are more than a request to the model takes.
    pub fn over_limits(&self, images: &[&ImageRef]) -> bool {
        self.sees && self.limits.newest_that_fit(images) < images.len()
    }
}

/// Whether a Claude model's name says 4.7 or later, in any provider's form of it (`claude-opus-4-7`,
/// `claude-haiku-4-5-20251001`, `claude-3.5-sonnet`, `us.anthropic.claude-sonnet-5-v1:0`). A name with no version is
/// taken as a later one: counting too many tokens only compacts sooner.
fn takes_large(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let after = name.split_once("claude").map_or(name.as_str(), |(_, after)| after);
    // a date is no version
    let number = |word: &str| word.parse::<u32>().ok().filter(|_| word.len() <= 2);
    let mut words = after.split(|ch: char| !ch.is_ascii_alphanumeric());
    let Some(major) = words.by_ref().find_map(number) else {
        return true;
    };
    let minor = words.next().and_then(number).unwrap_or(0);
    (major, minor) >= (4, 7)
}

/// Whether `request` carries more images than `target` takes, so the older ones must go.
pub fn over_limits(request: &ModelRequest, target: &Target) -> bool {
    let shown: Vec<&ImageRef> = request
        .history
        .iter()
        .flat_map(|message| &message.images)
        .filter(|image| image.gone.is_none())
        .collect();
    !shown.is_empty() && ImageRule::of(target).over_limits(&shown)
}

/// The keys, in a message's or a result part's metadata, of the images no longer sent, by why.
const MARKS: [(&str, Gone); 3] = [
    ("imagesLeftOut", Gone::LeftOut),
    ("imagesNoRoom", Gone::NoRoom),
    ("imagesLost", Gone::Lost),
];

fn key(image: &ImageRef) -> String {
    format!("{}:{}", image.artifact_id, image.part_seq)
}

/// Mark the `images` the stored `metadata` says are no longer sent.
pub fn mark(images: &mut [ImageRef], metadata: &Map<String, Json>) {
    for (name, gone) in MARKS {
        let Some(marked) = metadata.get(name).and_then(Json::as_array) else {
            continue;
        };
        for image in images.iter_mut() {
            let key = key(image);
            if marked.iter().any(|known| known.as_str() == Some(&key)) {
                image.gone = Some(gone);
            }
        }
    }
}

/// Put which of `images` are no longer sent in `metadata`, to be stored. Out: whether any is.
pub fn marks(images: &[ImageRef], metadata: &mut Map<String, Json>) -> bool {
    let mut any = false;
    for (name, gone) in MARKS {
        let marked: Vec<String> = images
            .iter()
            .filter(|image| image.gone == Some(gone))
            .map(key)
            .collect();
        if !marked.is_empty() {
            metadata.insert(name.to_string(), json!(marked));
            any = true;
        }
    }
    any
}
