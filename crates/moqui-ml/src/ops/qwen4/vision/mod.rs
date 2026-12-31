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

//! Qwen4's vision tower (plans/archive/Assist-Upgrades.md part F): an image prepared as llama.cpp prepares it, encoded by
//! the `mmproj` file beside the model's GGUF, and given to the decoder in place of its image tokens.
//!
//! [`mod@prepare`] makes an image's pixels ready, and [`tower`] encodes them; [`held`] is a model's tower where the plan
//! put it.
//!
//! What the tower and the decoder agree on is here. A prompt is token ids, with the image token once for each of an
//! image's embeddings between the vision start and end tokens, and [`ImageSpan`]s that say which image each run of them
//! is. What a context holds is its tokens and its images' hashes: the tokens alone are the same for every image of a
//! size, so nothing may be found by them alone.

pub mod body;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod budget;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod decode;
#[cfg(any(target_os = "android", target_os = "ios"))]
#[path = "decode_off.rs"]
mod decode;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod frame;
pub mod held;
pub mod prepare;
pub mod tower;

pub use body::Body;
pub(crate) use held::Pace;
pub use held::{Vision, Work};
pub use prepare::{prepare, prepare_rgb, ImageLimits, Prepared};
pub use tower::{Tower, TowerOptions};

use std::ops::Range;
use std::sync::Arc;

use super::positions::{HeldImage, Layout};
use crate::error::{Error, OpContext, Result};
use crate::tensor::Tensor;

const OP: &str = "qwen4.vision";

/// An image decoded: `width * height` pixels of 8 bit RGB.
struct Pixels {
    rgb: Vec<u8>,
    width: usize,
    height: usize,
}

/// An image as the decoder takes it.
#[derive(Debug, Clone)]
pub struct EncodedImage {
    /// The image's identity everywhere: the SHA-256 of its prepared pixels, their size, and the tower that encoded them.
    pub hash: [u8; 32],
    /// How its tokens lie: the tower's are rows and columns, each 32 by 32 prepared pixels.
    pub layout: Layout,
    /// One row for each token that has an embedding, a grid's left to right and top to bottom: `(rows * cols, d)`, `d`
    /// the decoder's width.
    pub embeds: Tensor,
}

impl EncodedImage {
    /// An encoded image, its embeddings one row for each token of its grid.
    pub fn new(hash: [u8; 32], grid: (usize, usize), embeds: Tensor) -> Result<Self> {
        Self::laid_out(hash, Layout::Grid(grid.0, grid.1), embeds)
    }

    /// An encoded image or sound, its embeddings one row for each token of `layout` that has one.
    pub fn laid_out(hash: [u8; 32], layout: Layout, embeds: Tensor) -> Result<Self> {
        let (rows, _) = embeds.dims2().op(OP, &[("embeds", &embeds)])?;
        if rows == 0 || layout.embedded() != rows {
            let message = match &layout {
                Layout::Grid(rows, cols) => format!("a grid of {rows} by {cols} tokens does not match"),
                Layout::Placed(_) => format!("{} tokens with an embedding do not match", layout.embedded()),
            };
            return Err(Error::op(OP, &[("embeds", &embeds)], message));
        }
        Ok(EncodedImage { hash, layout, embeds })
    }

    /// The tokens it takes in a prompt.
    pub fn tokens(&self) -> usize {
        self.layout.tokens()
    }
}

/// Where an image is in a prompt: its tokens are `start..start + image.tokens()`.
#[derive(Debug, Clone)]
pub struct ImageSpan {
    pub start: usize,
    pub image: Arc<EncodedImage>,
}

impl ImageSpan {
    /// The positions of the image's tokens. A `start` near `usize::MAX`, which no prompt has, saturates.
    pub fn range(&self) -> Range<usize> {
        self.start..self.start.saturating_add(self.image.tokens())
    }
}

/// Checks `spans` against the prompt `ids` they belong to: in order and apart, inside the prompt, the image tokens those
/// their embeddings are for, and none outside them.
pub fn check_spans(ids: &[u32], spans: &[ImageSpan], image_token: u32) -> Result<()> {
    let held: Vec<HeldImage> = spans.iter().map(HeldImage::from).collect();
    check_held(ids, &held, image_token)
}

/// [`check_spans`] for images by their names and layouts alone.
pub fn check_held(ids: &[u32], spans: &[HeldImage], image_token: u32) -> Result<()> {
    let refuse = |message: String| Err(Error::invalid(OP, message));
    // an image token in a stretch no span covers
    let stray = |from: usize, to: usize| ids[from..to].iter().position(|&t| t == image_token).map(|i| from + i);
    let mut at = 0;
    for (n, span) in spans.iter().enumerate() {
        let range = span.start..span.end();
        if range.start < at {
            return refuse(format!("image {n} begins at {}, before {at}", range.start));
        }
        if range.end > ids.len() {
            return refuse(format!(
                "image {n} ends at {}, past the prompt's {} tokens",
                range.end,
                ids.len()
            ));
        }
        if let Some(i) = stray(at, range.start) {
            return refuse(format!("the image token at {i} belongs to no image"));
        }
        // where the last run of image tokens ended
        let mut past = range.start;
        for run in span.layout.runs() {
            let (from, to) = (range.start + run.start, range.start + run.end);
            if let Some(i) = stray(past, from) {
                return refuse(format!("the image token at {i} has no embedding in image {n}"));
            }
            if let Some(i) = ids[from..to].iter().position(|&t| t != image_token) {
                return refuse(format!(
                    "image {n} has {} image tokens from {from}, but {} is not one",
                    run.len(),
                    from + i
                ));
            }
            past = to;
        }
        if let Some(i) = stray(past, range.end) {
            return refuse(format!("the image token at {i} has no embedding in image {n}"));
        }
        at = range.end;
    }
    match stray(at, ids.len()) {
        Some(i) => refuse(format!("the image token at {i} belongs to no image")),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
