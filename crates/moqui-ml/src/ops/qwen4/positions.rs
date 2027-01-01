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

//! The images a sequence holds ([`Images`]) and what follows from them: its tokens' positions, and its identity.
//!
//! **Positions.** A token's position has three parts, the time, the row and the column, and each pair of rotated dims
//! turns by one of them ([`Rope`]). Text has the three equal and goes on by one a token. An image that starts at
//! position `p` has every token at time `p`, its row at `p + r` and its column at `p + c`, and the text after it goes on
//! from `p + max(rows, cols)`: fewer positions than the image's tokens, so past an image a token's position is less
//! than its place in the cache. llama.cpp's `mtmd_image_tokens_get_decoder_pos` and transformers' `get_rope_index`
//! have the same.
//!
//! What is laid out another way comes with its tokens' positions and the count it takes ([`Placed`]): MiniCPM-o's
//! pictures, whose marks and slices have places on one canvas, and its sounds, which go on by one a token as text does.
//!
//! **Order.** Everything but the rotation goes by the place, not the position: the caches, what a token sees (the
//! tokens before it, an image's too), the sparse attention's blocks of 4 (one may join text and image; its key turns
//! to its first token's position), and the n-gram lookups, where an image's tokens are all the image token.
//!
//! **Identity.** Every image of a size has the same tokens, so what a context holds is its tokens and its images'
//! hashes, and [`common_prefix`] is the only way to say how far two sequences are the same.

use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

use super::vision::ImageSpan;
use crate::error::{Error, OpContext, Result};
use crate::tensor::{DType, Device, Tensor};

const OP: &str = "qwen4.positions";

/// How the tokens of an image, or of a sound, lie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layout {
    /// Rows and columns of image tokens, each with an embedding, their positions by the rule above.
    Grid(usize, usize),
    /// Tokens whose positions are given.
    Placed(Arc<Placed>),
}

/// Tokens whose positions are given, some of them with an embedding in their place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// Each token's time, row and column, from the position its first would have as text.
    positions: Vec<[i32; 3]>,
    /// The positions they take: text after them goes on from there.
    advance: usize,
    /// Which of them are image tokens, as runs in order: the embeddings are theirs, one after another.
    embedded: Vec<Range<usize>>,
}

impl Placed {
    /// Tokens at `positions` that take `advance` positions, those of the runs `embedded` image tokens.
    ///
    /// # Errors
    ///
    /// They are none, take more positions than they are, or have runs that are empty, out of order or past them.
    pub fn new(positions: Vec<[i32; 3]>, advance: usize, embedded: Vec<Range<usize>>) -> Result<Self> {
        let n = positions.len();
        if n == 0 || advance > n {
            return Err(Error::invalid(
                OP,
                format!("{n} tokens do not take {advance} positions"),
            ));
        }
        let mut at = 0;
        for run in &embedded {
            if run.start < at || run.start >= run.end || run.end > n {
                let message = format!("the embeddings' run {run:?} is out of place among {n} tokens");
                return Err(Error::invalid(OP, message));
            }
            at = run.end;
        }
        if embedded.is_empty() {
            return Err(Error::invalid(OP, "none of the tokens has an embedding"));
        }
        Ok(Placed {
            positions,
            advance,
            embedded,
        })
    }
}

impl Layout {
    /// The tokens it takes in a prompt; a grid too large to count has `usize::MAX`.
    pub fn tokens(&self) -> usize {
        match self {
            Layout::Grid(rows, cols) => rows.saturating_mul(*cols),
            Layout::Placed(placed) => placed.positions.len(),
        }
    }

    /// Those of its tokens that have an embedding: all of a grid's.
    pub fn embedded(&self) -> usize {
        match self {
            Layout::Grid(..) => self.tokens(),
            Layout::Placed(placed) => placed.embedded.iter().map(Range::len).sum(),
        }
    }

    /// The runs of its tokens that are image tokens.
    pub(super) fn runs(&self) -> Vec<Range<usize>> {
        match self {
            Layout::Grid(..) => std::iter::once(0..self.tokens()).collect(),
            Layout::Placed(placed) => placed.embedded.clone(),
        }
    }

    /// The positions it takes: less than a grid's tokens, but for a single row or column.
    fn positions(&self) -> usize {
        match self {
            Layout::Grid(rows, cols) => *rows.max(cols),
            Layout::Placed(placed) => placed.advance,
        }
    }

    /// The position of its token `nth`, where its first would be at `from` as text.
    fn at(&self, from: usize, nth: usize) -> [usize; 3] {
        match self {
            Layout::Grid(_, cols) => [from, from + nth / cols, from + nth % cols],
            Layout::Placed(placed) => placed.positions[nth].map(|p| from.saturating_add_signed(p as isize)),
        }
    }
}

/// An image a context holds: its place, its layout and its identity, without its embeddings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldImage {
    /// The place of its first token.
    pub start: usize,
    pub layout: Layout,
    /// [`EncodedImage::hash`](super::vision::EncodedImage::hash).
    pub hash: [u8; 32],
}

impl HeldImage {
    /// The place after its last token.
    pub fn end(&self) -> usize {
        self.start.saturating_add(self.layout.tokens())
    }
}

impl From<&ImageSpan> for HeldImage {
    fn from(span: &ImageSpan) -> Self {
        HeldImage {
            start: span.start,
            layout: span.image.layout.clone(),
            hash: span.image.hash,
        }
    }
}

/// A sequence's images, in order and apart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Images(Vec<HeldImage>);

impl Images {
    pub fn as_slice(&self) -> &[HeldImage] {
        &self.0
    }

    /// Adds the next image, once its first token runs.
    pub fn push(&mut self, image: HeldImage) -> Result<()> {
        if let Some(last) = self.0.last().filter(|last| image.start < last.end()) {
            return Err(Error::invalid(
                OP,
                format!(
                    "an image at {} begins before {}, the last one's end",
                    image.start,
                    last.end()
                ),
            ));
        }
        self.0.push(image);
        Ok(())
    }

    /// Takes in the images of `spans` (by their places in the sequence) that begin among its next `n` tokens, after its
    /// `len`. Refuses a call that does not go on with the image the sequence stands in.
    pub fn enter(&mut self, spans: &[ImageSpan], len: usize, n: usize) -> Result<()> {
        if let Some(open) = self.0.last().filter(|i| i.end() > len) {
            if !spans.iter().any(|s| HeldImage::from(s) == *open) {
                return Err(Error::invalid(
                    OP,
                    format!(
                        "the sequence stands inside the image at {}, which the next tokens do not go on with",
                        open.start
                    ),
                ));
            }
        }
        for span in spans.iter().filter(|s| (len..len + n).contains(&s.start)) {
            self.push(span.into())?;
        }
        Ok(())
    }

    /// Whether the place `len` is inside an image: past its first token and before its end.
    pub fn splits(&self, len: usize) -> bool {
        self.0.iter().any(|i| i.start < len && len < i.end())
    }

    /// The images that begin before the place `len`.
    pub fn truncate(&mut self, len: usize) {
        self.0.retain(|i| i.start < len);
    }

    /// The position (time, row, column) of the token at `place`: text past the last image.
    pub fn at(&self, place: usize) -> [usize; 3] {
        // how far the positions fall behind the places
        let mut behind = 0;
        for image in self.0.iter().take_while(|i| i.start <= place) {
            if place < image.end() {
                return image.layout.at(image.start - behind, place - image.start);
            }
            behind += image.end() - image.start - image.layout.positions();
        }
        [place - behind; 3]
    }

    /// The position of the first of `n` tokens from `place` when all are text one after another.
    fn text_run(&self, place: usize, n: usize) -> Option<usize> {
        let text = self.0.iter().all(|i| i.end() <= place || i.start >= place + n);
        text.then(|| self.at(place)[0])
    }
}

/// The tokens at the start of two sequences that are the same, images and all: it ends before an image the two do not
/// share whole, or after one they do, never inside one. A sequence stopped inside an image therefore has fewer in
/// common with any other than its own tokens.
pub fn common_prefix(a: &[u32], a_images: &[HeldImage], b: &[u32], b_images: &[HeldImage]) -> usize {
    let mut n = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (mut left, mut right) = (a_images.iter(), b_images.iter());
    loop {
        let (x, y) = (left.next(), right.next());
        match (x, y) {
            (Some(x), Some(y)) if x == y && x.end() <= n => {}
            (None, None) => return n,
            _ => {
                let start = [x, y].into_iter().flatten().map(|i| i.start).min();
                n = n.min(start.unwrap_or(n));
                return n;
            }
        }
    }
}

/// Writes the image embeddings among the `n` tokens from `place` of a sequence over their rows of `rows`
/// `(tokens, d)`, where that sequence's begin at `at`. `rows` is the call's own, written in place.
pub(super) fn write_embeds(rows: &Tensor, at: usize, place: usize, n: usize, spans: &[ImageSpan]) -> Result<()> {
    let (_, d) = rows.dims2().op(OP, &[("embeds", rows)])?;
    for span in spans {
        let range = span.range();
        if range.start >= place + n || range.end <= place {
            continue;
        }
        let (embeds, layout) = (&span.image.embeds, &span.image.layout);
        let operands = [("rows", rows), ("image", embeds)];
        if embeds.dims2().op(OP, &operands)? != (layout.embedded(), d) {
            let message = format!("the image at {} does not fit the decoder's {d}", range.start);
            return Err(Error::op(OP, &operands, message));
        }
        // the embeddings before the run's
        let mut before = 0;
        for run in layout.runs() {
            let (first, past) = (range.start + run.start, range.start + run.end);
            let (from, to) = (first.max(place), past.min(place + n));
            if from < to {
                (|| {
                    let part = embeds.narrow(0, before + from - first, to - from)?.contiguous()?;
                    let part = part.to_device(&rows.device())?.to_dtype(DType::F32)?;
                    rows.clone().slice_assign(&part, 0, at + from - place)
                })()
                .op(OP, &operands)?;
            }
            before += run.len();
        }
    }
    Ok(())
}

/// The rotation's frequencies and which part of a position each turns by.
#[derive(Debug, Clone)]
pub struct Rope {
    /// `theta^(-2i / dims)` for each pair of rotated dims.
    pub inv_freq: Vec<f32>,
    /// The pairs that turn by the time, the row and the column (11, 11 and 10): interleaved, so pair `i` turns by the
    /// row or the column where `i % 3` is 1 or 2 and `i / 3` is within that one's count, else by the time.
    pub sections: [usize; 3],
}

impl Rope {
    pub fn new(dims: usize, theta: f64, sections: [usize; 3]) -> Self {
        let inv_freq = (0..dims / 2)
            .map(|i| (1.0 / theta.powf((2 * i) as f64 / dims as f64)) as f32)
            .collect();
        Rope { inv_freq, sections }
    }

    /// The part of a position (0 the time, 1 the row, 2 the column) pair `i` turns by.
    pub fn part(&self, i: usize) -> usize {
        let part = i % 3;
        if i / 3 < self.sections[part] {
            part
        } else {
            0
        }
    }
}

/// The rotations of one call over a sequence, which every attention layer and its indexer ask for: worked out once, and
/// copied once to each device.
pub struct Turns<'a> {
    rope: &'a Rope,
    images: Images,
    made: RefCell<Vec<Made>>,
}

/// `(count, pairs)` cosines and sines made for a run of places on a device.
struct Made {
    place: usize,
    count: usize,
    step: usize,
    cos: Tensor,
    sin: Tensor,
}

/// How some tokens turn.
pub enum Turn {
    /// Text one after another, from this position.
    From(usize),
    /// Each by its own angles: their cosines and sines, `(tokens, pairs)`.
    By(Tensor, Tensor),
}

impl<'a> Turns<'a> {
    /// The rotations of a sequence that holds `images`, those of the call's own tokens too.
    pub fn new(rope: &'a Rope, images: &Images) -> Self {
        Turns {
            rope,
            images: images.clone(),
            made: RefCell::default(),
        }
    }

    /// The `n` tokens' from `place`, on `device`.
    pub fn tokens(&self, place: usize, n: usize, device: &Device) -> Result<Turn> {
        match self.images.text_run(place, n) {
            Some(position) => Ok(Turn::From(position)),
            None => self.by(place, n, 1, device),
        }
    }

    /// The `n` blocks' of `block` tokens from block `first`, each turned as its first token; [`Turn::From`] where every
    /// block's position is its place.
    pub fn blocks(&self, first: usize, n: usize, block: usize, device: &Device) -> Result<Turn> {
        let last = (first + n).saturating_sub(1) * block;
        if self.images.0.first().is_none_or(|i| last <= i.start) {
            return Ok(Turn::From(first * block));
        }
        self.by(first * block, n, block, device)
    }

    /// `count` places' angles from `place`, `step` apart.
    fn by(&self, place: usize, count: usize, step: usize, device: &Device) -> Result<Turn> {
        let mut made = self.made.borrow_mut();
        let found = made
            .iter()
            .find(|m| (m.place, m.count, m.step) == (place, count, step) && m.cos.device().same_device(device));
        if let Some(m) = found {
            return Ok(Turn::By(m.cos.clone(), m.sin.clone()));
        }
        let pairs = self.rope.inv_freq.len();
        let parts: Vec<usize> = (0..pairs).map(|i| self.rope.part(i)).collect();
        let (mut cos, mut sin) = (Vec::with_capacity(count * pairs), Vec::with_capacity(count * pairs));
        for k in 0..count {
            let position = self.images.at(place + k * step);
            for (f, &part) in self.rope.inv_freq.iter().zip(&parts) {
                let (s, c) = (position[part] as f32 * f).sin_cos();
                cos.push(c);
                sin.push(s);
            }
        }
        let on = |v: Vec<f32>| Tensor::from_vec(v, (count, pairs), device).op(OP, &[]);
        let (cos, sin) = (on(cos)?, on(sin)?);
        made.push(Made {
            place,
            count,
            step,
            cos: cos.clone(),
            sin: sin.clone(),
        });
        Ok(Turn::By(cos, sin))
    }
}

#[cfg(test)]
#[path = "positions_tests.rs"]
mod tests;
