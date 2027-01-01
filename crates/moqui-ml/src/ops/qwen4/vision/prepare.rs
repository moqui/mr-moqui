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

//! An image as Qwen4's vision tower takes it: decoded to RGB, sized to whole tokens and resampled, as llama.cpp
//! does.
//!
//! Images come from users, so nothing is allocated for one before its bytes, its sides and the memory it takes are within
//! [`ImageLimits`], and all that are read at once share one budget.
//! - PNG, JPEG, GIF (its first frame) and WebP are read. Other formats, HEIC among them, are the caller's to convert.
//! - An image is upright, its EXIF orientation applied, and what is transparent is white. llama.cpp's command line does
//!   neither; a phone's photo would lie on its side there, and a transparent drawing be black on black.
//! - The size rule is the protocol's ([`image::grid`]), since the server counts an image's tokens by it: each side to the
//!   nearest 32 pixels, then both scaled to hold at least the least and at most the most tokens.
//! - The resampling is Pillow's bicubic (a = -0.5, widened when it shrinks, 22 bit fixed-point weights, rows first),
//!   which gives the reference's pixels byte for byte.

use moqui_ml_proto::image;
use rayon::prelude::*;
use sha2::{Digest, Sha256};

use super::decode::decode;
use crate::error::{Error, Result};
use crate::tensor::DType;

pub(super) const OP: &str = "qwen4.vision image";

/// The side of a token in pixels: a 2 by 2 merge of 16 pixel patches.
pub const TOKEN_SIDE: usize = image::TOKEN_SIDE;

/// The most tokens an image may have whatever its limits say: what llama.cpp takes the model to support.
pub const MOST_TOKENS: usize = 4096;

/// What an image may be, and how large it is prepared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimits {
    /// The most bytes of an encoded image.
    pub bytes: usize,
    /// The most pixels it may decode to, and the longest side.
    pub pixels: u64,
    pub side: u32,
    /// The most memory reading it may take, every copy counted, which a small file can ask much of: 8 bytes a pixel for a
    /// 16 bit PNG, up to 15 for an animated WebP.
    pub memory: u64,
    /// The fewest and the most tokens it is sized to; a smaller image is enlarged, a larger one shrunk.
    pub min_tokens: usize,
    pub max_tokens: usize,
}

impl Default for ImageLimits {
    /// The protocol's ([`moqui_ml_proto::image`]), which the server and the helper's API hold an image to too. The tokens
    /// are llama.cpp's defaults for this tower: 8, and 46 by 46, which a 1920 by 1080 screenshot fits whole. The
    /// publisher's own least and most for this model are not known here; Qwen3.5-4B's processor has 64 and 16,384.
    fn default() -> Self {
        ImageLimits {
            bytes: image::MAX_IMAGE_BYTES,
            pixels: image::MAX_PIXELS,
            side: image::MAX_SIDE,
            memory: 512 << 20,
            min_tokens: image::MIN_TOKENS,
            max_tokens: image::MAX_TOKENS,
        }
    }
}

/// An image sized for the tower: 8 bit RGB, its sides multiples of [`TOKEN_SIDE`].
#[derive(Clone, PartialEq, Eq)]
pub struct Prepared {
    pub(super) rgb: Vec<u8>,
    pub(super) width: usize,
    pub(super) height: usize,
}

impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Prepared({} by {})", self.width, self.height)
    }
}

impl Prepared {
    /// The rows and columns of its tokens.
    pub fn grid(&self) -> (usize, usize) {
        (self.height / TOKEN_SIDE, self.width / TOKEN_SIDE)
    }

    /// The tokens it takes in a prompt.
    pub fn tokens(&self) -> usize {
        let (rows, cols) = self.grid();
        rows * cols
    }

    /// Its width and height in pixels, and the pixels, row by row.
    pub fn rgb(&self) -> (usize, usize, &[u8]) {
        (self.width, self.height, &self.rgb)
    }

    /// The image's identity when the tower of the identity `tower` encodes it at `dtype`.
    pub(super) fn hash(&self, tower: &[u8; 32], dtype: DType) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(b"qwen4 image 2 ");
        hasher.update(dtype.as_str());
        hasher.update(tower);
        hasher.update((self.width as u64).to_le_bytes());
        hasher.update((self.height as u64).to_le_bytes());
        hasher.update(&self.rgb);
        hasher.finalize().into()
    }
}

/// The encoded image `bytes` prepared for the tower.
pub fn prepare(bytes: &[u8], limits: &ImageLimits) -> Result<Prepared> {
    // the permit for the memory is held until the prepared image alone is left
    let (pixels, _permit) = decode(bytes, limits)?;
    prepare_rgb(pixels.rgb, pixels.width, pixels.height, limits)
}

/// Pixels already decoded, `width * height` of 8 bit RGB, prepared for the tower.
pub fn prepare_rgb(rgb: Vec<u8>, width: usize, height: usize, limits: &ImageLimits) -> Result<Prepared> {
    check_size(width as u64, height as u64, limits)?;
    if rgb.len() != width * height * 3 {
        let message = format!("{} bytes are not {width} by {height} pixels of RGB", rgb.len());
        return Err(Error::invalid(OP, message));
    }
    let (rows, cols) = target_grid(width, height, limits);
    let (w, h) = (cols * TOKEN_SIDE, rows * TOKEN_SIDE);
    // each pass's input is dropped with its output made
    let mut rgb = rgb;
    if w != width {
        rgb = resize_rows(&rgb, width, w);
    }
    if h != height {
        rgb = resize_columns(&rgb, w, height, h);
    }
    Ok(Prepared {
        rgb,
        width: w,
        height: h,
    })
}

pub(super) fn check_size(width: u64, height: u64, limits: &ImageLimits) -> Result<()> {
    image::check_size_within(width, height, limits.pixels, limits.side).map_err(|why| Error::invalid(OP, why))
}

/// The rows and columns of tokens an image of `width` by `height` pixels is sized to ([`image::grid`]).
pub fn target_grid(width: usize, height: usize, limits: &ImageLimits) -> (usize, usize) {
    image::grid(width, height, limits.min_tokens, limits.max_tokens.min(MOST_TOKENS))
}

/// The fractional bits of a resampling weight.
const BITS: u32 = 22;

/// What one output pixel is made of along a dimension: the first input pixel, and the weight of it and of those after.
struct Taps {
    start: usize,
    weights: Vec<i32>,
}

/// Bicubic weights for `to` pixels out of `from`.
fn taps(from: usize, to: usize) -> Vec<Taps> {
    let cubic = |x: f64| {
        const A: f64 = -0.5;
        let x = x.abs();
        if x < 1.0 {
            ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0
        } else if x < 2.0 {
            (((x - 5.0) * x + 8.0) * x - 4.0) * A
        } else {
            0.0
        }
    };
    let scale = from as f64 / to as f64;
    // a shrink widens the filter, so that every input pixel counts
    let spread = scale.max(1.0);
    let support = 2.0 * spread;
    let one = |i: usize| {
        let center = (i as f64 + 0.5) * scale;
        let start = (center - support + 0.5).max(0.0) as usize;
        let end = ((center + support + 0.5) as usize).min(from);
        let weights: Vec<f64> = (start..end)
            .map(|x| cubic((x as f64 - center + 0.5) * (1.0 / spread)))
            .collect();
        let sum: f64 = weights.iter().sum();
        let fixed = |w: &f64| {
            let w = if sum == 0.0 { *w } else { w / sum };
            // away from zero at a half, as Pillow rounds
            (w * f64::from(1u32 << BITS) + if w < 0.0 { -0.5 } else { 0.5 }) as i32
        };
        Taps {
            start,
            weights: weights.iter().map(fixed).collect(),
        }
    };
    (0..to).map(one).collect()
}

/// A weighted sum of bytes as a byte; it began at a half, to round.
fn to_byte(sum: i32) -> u8 {
    (sum >> BITS).clamp(0, 255) as u8
}

/// Each row of `rgb`, `from` pixels wide, resampled to `to` pixels.
fn resize_rows(rgb: &[u8], from: usize, to: usize) -> Vec<u8> {
    let taps = taps(from, to);
    let mut out = vec![0u8; rgb.len() / from * to];
    let rows = out.par_chunks_mut(to * 3).zip(rgb.par_chunks(from * 3));
    rows.for_each(|(out, row)| {
        let (pixels, _) = row.as_chunks::<3>();
        for (out, t) in out.as_chunks_mut::<3>().0.iter_mut().zip(&taps) {
            let mut sums = [1i32 << (BITS - 1); 3];
            for (pixel, w) in pixels[t.start..].iter().zip(&t.weights) {
                for (sum, c) in sums.iter_mut().zip(pixel) {
                    *sum += i32::from(*c) * w;
                }
            }
            *out = sums.map(to_byte);
        }
    });
    out
}

/// The columns of `rgb`, `width` pixels wide and `from` high, resampled to `to` rows.
fn resize_columns(rgb: &[u8], width: usize, from: usize, to: usize) -> Vec<u8> {
    let taps = taps(from, to);
    let row = width * 3;
    let mut out = vec![0u8; row * to];
    let rows = out.par_chunks_mut(row).zip(&taps);
    rows.for_each_init(
        || vec![0i32; row],
        |sums, (out, t)| {
            sums.fill(1 << (BITS - 1));
            for (input, w) in rgb[t.start * row..].chunks_exact(row).zip(&t.weights) {
                for (sum, c) in sums.iter_mut().zip(input) {
                    *sum += i32::from(*c) * w;
                }
            }
            for (out, sum) in out.iter_mut().zip(sums.iter()) {
                *out = to_byte(*sum);
            }
        },
    );
    out
}

/// The encoded image `bytes` for a model that takes any size: at most `max_area` pixels, each side a multiple of
/// `multiple` and at least one of it, resampled to cover that size and cut to it at its middle. RGB bytes, width and
/// height. An image within the area keeps its size but for the cut.
pub(crate) fn fitted(
    bytes: &[u8],
    limits: &ImageLimits,
    max_area: usize,
    multiple: usize,
) -> Result<(Vec<u8>, usize, usize)> {
    let (pixels, _permit) = decode(bytes, limits)?;
    let (width, height) = (pixels.width, pixels.height);
    let (to, cover) = fitted_size((width, height), max_area, multiple);
    let mut rgb = pixels.rgb;
    if cover.0 != width {
        rgb = resize_rows(&rgb, width, cover.0);
    }
    if cover.1 != height {
        rgb = resize_columns(&rgb, cover.0, height, cover.1);
    }
    if cover != to {
        let (left, top) = ((cover.0 - to.0) / 2, (cover.1 - to.1) / 2);
        let rows = rgb.chunks_exact(cover.0 * 3).skip(top).take(to.1);
        rgb = rows
            .flat_map(|row| &row[left * 3..(left + to.0) * 3])
            .copied()
            .collect();
    }
    Ok((rgb, to.0, to.1))
}

/// The size [`fitted`] gives an image of `size`, and the size it is resampled to before the cut.
fn fitted_size(size: (usize, usize), max_area: usize, multiple: usize) -> ((usize, usize), (usize, usize)) {
    let (width, height) = (size.0.max(1) as f64, size.1.max(1) as f64);
    let scale = (max_area as f64 / (width * height)).sqrt().min(1.0);
    let whole = |side: f64| ((side * scale / multiple as f64 + 1e-9) as usize).max(1) * multiple;
    let to = (whole(width), whole(height));
    let cover = (to.0 as f64 / width).max(to.1 as f64 / height);
    // an image that is large enough as it is is only cut
    let cover = if scale == 1.0 && cover <= 1.0 { 1.0 } else { cover };
    let covering = |side: f64, least: usize| ((side * cover).round() as usize).max(least);
    (to, (covering(width, to.0), covering(height, to.1)))
}

/// Share the decoder's format checks, EXIF handling and memory permit with models
/// that have a different patch grid and resize filter. Keep the permit through resize, which
/// takes `resampling` bytes for an upright width and height, the decoded pixels counted.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) fn with_decoded<T>(
    bytes: &[u8],
    resampling: impl Fn(usize, usize) -> u64,
    resize: impl FnOnce(Vec<u8>, usize, usize) -> Result<T>,
) -> Result<T> {
    let (pixels, _permit) = super::decode::decode_for(bytes, &ImageLimits::default(), &resampling)?;
    resize(pixels.rgb, pixels.width, pixels.height)
}

/// The encoded image `bytes` resampled to `width` by `height`, whatever its shape: RGB bytes.
pub(crate) fn resized(bytes: &[u8], limits: &ImageLimits, width: usize, height: usize) -> Result<Vec<u8>> {
    let (pixels, _permit) = decode(bytes, limits)?;
    let mut rgb = pixels.rgb;
    if width != pixels.width {
        rgb = resize_rows(&rgb, pixels.width, width);
    }
    if height != pixels.height {
        rgb = resize_columns(&rgb, width, pixels.height, height);
    }
    Ok(rgb)
}

/// The upright width and height of an encoded image, from its headers alone.
pub(crate) fn size_of(bytes: &[u8]) -> Result<(usize, usize)> {
    super::decode::upright_size(bytes, &ImageLimits::default())
}

#[cfg(test)]
#[path = "prepare_tests.rs"]
mod tests;
