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

//! Qwen4's sparse attention (QSA): an indexer beside each full attention layer picks the cached positions a token
//! attends to, as llama.cpp's `build_qsa_sel` (`src/models/qwen4exp.cpp`) and its hybrid memory's k-pool compute it.
//!
//! - The positions are taken in blocks of `block` (4, the GGUF's `compress_ratios`). A block's key is the mean of its
//!   positions' raw indexer keys (`k_proj` of the layer's input, 128 wide), RMS-normalized (`k_norm`) and rotated to
//!   the block's first position; a token's query is `q_proj`'s 4 heads of 128, each normalized (`q_norm`) and rotated
//!   to its own position. The rotation is the attention's (NeoX's over the first 64 dims), by an image token's three
//!   parts too ([`super::positions`]); the blocks go by the tokens' places in the cache, so one may hold the end of a
//!   text and the start of an image.
//! - A token at position `p` sees the `(p + 1) / block` blocks that end at or before it. Each scores
//!   `sum over the heads of relu(q . k) / sqrt(128)`; the token attends to the positions of its `top_k / block` (512)
//!   best blocks and to those of its own incomplete block (the tail, up to `block - 1`).
//! - Up to 512 blocks a token sees them all: its attention is the dense one, so a context of up to about 2,050 positions
//!   needs no selection.
//!
//! Our candle fork's fused operations do the work (`candle_nn::fused::qsa_*`): the blocks a call completes pooled,
//! normed and rotated into the block keys (`qsa_pool`), the queries normed and rotated (`qsa_query`), a few tokens'
//! scores in one call (`qsa_scores`; a prompt's by the engine's product, a chunk of tokens at a time), and each
//! token's best picked where the scores are (`qsa_select`: a radix select a token on CUDA).

use super::positions::{Turn, Turns};
use super::qk_norm_turn;
use crate::error::{Error, OpContext, Result};
use crate::ops::linear::Linear;
use crate::tensor::{DType, Device, Tensor};

const OP: &str = "qwen4.qsa";

/// A layer's indexer.
#[derive(Debug, Clone)]
pub struct Indexer {
    /// `(heads * dim, d)`.
    pub q: Linear,
    /// `(dim, d)`.
    pub k: Linear,
    /// `(dim,)` each.
    pub q_norm: Tensor,
    pub k_norm: Tensor,
    pub heads: usize,
    pub dim: usize,
    /// The rotated dims at the start of a key or query (64), and the rotation's inverse frequencies `(rope_dims / 2,)`.
    pub rope_dims: usize,
    pub inv_freq: Tensor,
    /// Positions a block (4).
    pub block: usize,
    /// Positions a token attends to (2048), in blocks.
    pub top_k: usize,
    pub eps: f64,
}

/// An indexer's state: the block keys so far and the raw keys of the incomplete block.
#[derive(Debug, Clone)]
pub struct IndexerState {
    /// `(capacity / block, dim)` f32, a row per complete block (rows past `len / block` are stale).
    pub blocks: Tensor,
    /// `(len % block, dim)`: the incomplete block's raw keys.
    pub tail: Tensor,
    pub len: usize,
}

impl IndexerState {
    /// The state after the first `keep` tokens of a call that started at `len0`, from the rows it read: the tail
    /// before it and its raw keys (`(len0 % block + T, dim)`, [`Indexer::select`]'s second result).
    pub fn after(&self, rows: &Tensor, len0: usize, keep: usize, block: usize) -> Result<IndexerState> {
        let len = len0 + keep;
        let start = len / block * block - len0 / block * block;
        let tail = (|| rows.narrow(0, start, len % block)?.contiguous())().op(OP, &[("rows", rows)])?;
        Ok(IndexerState {
            blocks: self.blocks.clone(),
            tail,
            len,
        })
    }
}

impl Indexer {
    /// A state before any token, for at most `capacity` positions, on `device`.
    pub fn state(&self, capacity: usize, device: &Device) -> Result<IndexerState> {
        Ok(IndexerState {
            blocks: Tensor::zeros((capacity.div_ceil(self.block), self.dim), DType::F32, device).op(OP, &[])?,
            tail: Tensor::zeros((0, self.dim), DType::F32, device).op(OP, &[])?,
            len: 0,
        })
    }

    /// The indexer over `x` `(T, d)`, whose tokens follow the state's and turn by `turns`: the state moved on, and each token's positions
    /// to attend to `(T, n)` u32 (`u32::MAX` for none) on `x`'s device, or `None` where every token sees all of its
    /// positions. Gives too the rows a step back reads ([`IndexerState::after`]).
    pub fn select(&self, x: &Tensor, state: &mut IndexerState, turns: &Turns<'_>) -> Result<(Option<Tensor>, Tensor)> {
        let (t, _) = x.dims2().op(OP, &[("x", x)])?;
        let (block, dim) = (self.block, self.dim);
        let len0 = state.len;
        let eps = self.eps as f32;
        // The raw keys after the tail; the blocks they complete, pooled into their rows.
        let raw = self.k.forward(x)?;
        let rows = Tensor::cat(&[&state.tail, &raw], 0).op(OP, &[("raw", &raw)])?;
        let n_rows = len0 % block + t;
        let complete = n_rows / block;
        let c = |t: &Tensor| {
            t.as_candle()
                .cloned()
                .ok_or_else(|| Error::op(OP, &[("x", x)], "needs candle's tensors"))
        };
        if complete > 0 {
            let (rows_c, blocks, k_norm) = (c(&rows)?, c(&state.blocks)?, c(&self.k_norm)?);
            let first = len0 / block;
            match turns.blocks(first, complete, block, &x.device())? {
                Turn::From(_) => candle_nn::fused::qsa_pool(
                    &rows_c,
                    &blocks,
                    first,
                    complete,
                    block,
                    &k_norm,
                    &c(&self.inv_freq)?,
                    eps,
                ),
                Turn::By(cos, sin) => (|| {
                    let of_block = rows_c.narrow(0, 0, complete * block)?;
                    let means = of_block.reshape((complete, block, dim))?.mean(1)?;
                    let keys = norm_turn(&means, &k_norm, &on(&cos)?, &on(&sin)?, 1, eps)?;
                    blocks.slice_set(&keys.reshape((complete, dim))?, 0, first)
                })(),
            }
            .map_err(|e| Error::op(OP, &[("rows", &rows), ("blocks", &state.blocks)], e))?;
        }
        state.tail = (|| {
            rows.narrow(0, complete * block, n_rows - complete * block)?
                .contiguous()
        })()
        .op(OP, &[("rows", &rows)])?;
        state.len = len0 + t;
        // A token sees (p + 1) / block blocks: past `picks` of them, it attends to its best only.
        let picks = self.top_k / block;
        let seen = state.len / block;
        if seen <= picks {
            return Ok((None, rows));
        }
        let raw_q = self.q.forward(x)?;
        let (raw_qc, q_norm) = (c(&raw_q)?, c(&self.q_norm)?);
        let q = match turns.tokens(len0, t, &x.device())? {
            Turn::From(position) => {
                candle_nn::fused::qsa_query(&raw_qc, self.heads, &q_norm, &c(&self.inv_freq)?, position, eps)
            }
            Turn::By(cos, sin) => norm_turn(&raw_qc, &q_norm, &c(&cos)?, &c(&sin)?, self.heads, eps),
        }
        .map_err(|e| Error::op(OP, &[("q", &raw_q)], e))
        .and_then(|q| Tensor::from_candle(q).op(OP, &[]))?;
        let keys = state.blocks.narrow(0, 0, seen).op(OP, &[("blocks", &state.blocks)])?;
        let scale = 1.0 / (dim as f64).sqrt();
        // A few tokens (a decode step, a check of drafts): their scores in one fused call.
        if t <= 16 {
            let scores = candle_nn::fused::qsa_scores(&c(&q)?, &c(&state.blocks)?, seen, scale as f32)
                .and_then(|sc| candle_nn::fused::qsa_select(&sc, len0, block, picks))
                .map_err(|e| Error::op(OP, &[("q", &q), ("blocks", &state.blocks)], e))?;
            return Ok((Some(Tensor::from_candle(scores).op(OP, &[])?), rows));
        }
        // The scores a chunk of tokens at a time, each chunk's choice made where they are.
        let chunk = tokens_at_once(self.heads, seen, t);
        let mut parts = Vec::with_capacity(t.div_ceil(chunk));
        for c0 in (0..t).step_by(chunk) {
            let c = chunk.min(t - c0);
            let scores = (|| -> crate::tensor::Result<Tensor> {
                let qc = q.narrow(0, c0, c)?.reshape((c * self.heads, dim))?.contiguous()?;
                qc.matmul(&keys.t()?)?
                    .relu()?
                    .reshape((c, self.heads, seen))?
                    .sum(1)?
                    .affine(scale, 0.0)
            })()
            .op(OP, &[("q", &q), ("blocks", &keys)])?;
            let sc = scores
                .as_candle()
                .ok_or_else(|| Error::op(OP, &[("scores", &scores)], "needs candle's tensors"))?;
            let sel = candle_nn::fused::qsa_select(sc, len0 + c0, block, picks)
                .map_err(|e| Error::op(OP, &[("scores", &scores)], e))?;
            parts.push(Tensor::from_candle(sel).op(OP, &[])?);
        }
        let sel = if parts.len() == 1 {
            parts.pop().expect("a part")
        } else {
            Tensor::cat(&parts, 0).op(OP, &[])?
        };
        Ok((Some(sel), rows))
    }
}

/// The values of a chunk's scores. CUDA's pool takes memory 32 MiB at a time, and the scores grow with each piece of a
/// prompt: with 64 MiB of them each piece took new parts of it, and a prompt of some 30,000 tokens ran out of a GPU's
/// memory with 0.9 GiB free. Of 8 MiB they fit in the parts it has.
const SCORES_AT_ONCE: usize = 2 << 20;

/// How many of a piece's `t` tokens are scored at once, each by `heads` heads against `seen` blocks.
fn tokens_at_once(heads: usize, seen: usize, t: usize) -> usize {
    (SCORES_AT_ONCE / (heads * seen).max(1)).clamp(1, t.max(1))
}

/// `t` as candle's tensor, inside a chain of candle's own.
fn on(t: &Tensor) -> candle_core::Result<candle_core::Tensor> {
    t.as_candle()
        .cloned()
        .ok_or_else(|| candle_core::Error::msg("needs candle's tensors"))
}

/// The heads of `x` `(T, heads * dim)` normalized and turned by their token's angles, `(T, heads, dim)`. The fused
/// operation takes queries and keys together: the keys are the first head again, and not read.
fn norm_turn(
    x: &candle_core::Tensor,
    norm: &candle_core::Tensor,
    cos: &candle_core::Tensor,
    sin: &candle_core::Tensor,
    heads: usize,
    eps: f32,
) -> candle_core::Result<candle_core::Tensor> {
    let first = x.narrow(1, 0, norm.dims1()?)?;
    Ok(qk_norm_turn(x, &first, norm, norm, cos, sin, heads, 1, eps)?.0)
}

#[cfg(test)]
#[path = "qsa_tests.rs"]
mod tests;
