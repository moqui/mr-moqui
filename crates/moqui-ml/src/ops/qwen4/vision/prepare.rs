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
//! - The size rule is transformers' `smart_resize` as llama.cpp computes it (in f32, halves to even): each side to the
//!   nearest 32 pixels, then both scaled to hold at least the least and at most the most tokens.
//! - The resampling is Pillow's bicubic (a = -0.5, widened when it shrinks, 22 bit fixed-point weights, rows first),
//!   which gives the reference's pixels byte for byte.

use rayon::prelude::*;
use sha2::{Digest, Sha256};

use super::decode::decode;
use crate::error::{Error, Result};
use crate::tensor::DType;

pub(super) const OP: &str = "qwen4.vision image";

/// The side of a token in pixels: a 2 by 2 merge of 16 pixel patches.
pub const TOKEN_SIDE: usize = 32;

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
    /// The tokens are llama.cpp's defaults for this tower: 8, and 46 by 46, which a 1920 by 1080 screenshot fits whole. The
    /// publisher's own least and most for this model are not known here; Qwen3.5-4B's processor has 64 and 16,384.
    fn default() -> Self {
        ImageLimits {
            bytes: 20 << 20,
            pixels: 64_000_000,
            side: 30_000,
            memory: 512 << 20,
            min_tokens: 8,
            max_tokens: 46 * 46,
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
    if width == 0 || height == 0 {
        return Err(Error::invalid(OP, "the image is empty"));
    }
    let side = u64::from(limits.side);
    if width > side || height > side || width * height > limits.pixels {
        let most = limits.pixels / 1_000_000;
        let message = format!("{width} by {height} pixels is too large: at most {most} megapixels, {side} on a side");
        return Err(Error::invalid(OP, message));
    }
    Ok(())
}

/// The rows and columns of tokens an image of `width` by `height` pixels is sized to.
pub fn target_grid(width: usize, height: usize, limits: &ImageLimits) -> (usize, usize) {
    const SIDE: f32 = TOKEN_SIDE as f32;
    const AREA: usize = TOKEN_SIDE * TOKEN_SIDE;
    let most = limits.max_tokens.clamp(1, MOST_TOKENS);
    let least = limits.min_tokens.min(most);
    let (w, h) = (width as f32, height as f32);
    let nearest = |x: f32| ((x / SIDE).round_ties_even() as usize).max(1);
    let (mut rows, mut cols) = (nearest(h), nearest(w));
    if rows * cols > most {
        let beta = (h * w / (most * AREA) as f32).sqrt();
        let down = |x: f32| ((x / beta / SIDE).floor() as usize).max(1);
        (rows, cols) = (down(h), down(w));
    } else if rows * cols < least {
        let beta = ((least * AREA) as f32 / (h * w)).sqrt();
        let up = |x: f32| ((x * beta / SIDE).ceil() as usize).max(1);
        (rows, cols) = (up(h), up(w));
    }
    // A strip so narrow that its short side was raised to a token can still be over: its long side gives way. The
    // reference has no such bound.
    if rows >= cols {
        (rows.min((most / cols).max(1)), cols)
    } else {
        (rows, cols.min((most / rows).max(1)))
    }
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

#[cfg(test)]
#[path = "prepare_tests.rs"]
mod tests;
