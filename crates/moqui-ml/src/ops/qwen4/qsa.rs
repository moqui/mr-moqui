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
//!   to its own position. The rotation is the attention's (NeoX's over the first 64 dims).
//! - A token at position `p` sees the `(p + 1) / block` blocks that end at or before it. Each scores
//!   `sum over the heads of relu(q . k) / sqrt(128)`; the token attends to the positions of its `top_k / block` (512)
//!   best blocks and to those of its own incomplete block (the tail, up to `block - 1`).
//! - Up to 512 blocks a token sees them all: its attention is the dense one, so a context of up to about 2,050 positions
//!   needs no selection.
//!
//! This first version scores the blocks with the engine's operations and picks the best on the host: right, and slow
//! for long prompts (each token's scores cross to the host).

use crate::error::{Error, OpContext, Result};
use crate::ops::linear::Linear;
use crate::tensor::{nn, DType, Device, Tensor};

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

    /// `x` `(T, rot, ...)`'s first `rope_dims` of each row rotated (NeoX's halves) to `positions` (`T`).
    fn rotate(&self, x: &Tensor, positions: &[u32]) -> Result<Tensor> {
        let operands = [("x", x)];
        let device = x.device();
        (|| -> crate::tensor::Result<Tensor> {
            let half = self.rope_dims / 2;
            let pos: Vec<f32> = positions.iter().map(|&p| p as f32).collect();
            let pos = Tensor::from_vec(pos, (positions.len(), 1), &device)?;
            let angle = pos.broadcast_mul(&self.inv_freq.unsqueeze(0)?)?; // (T, half)
            let rank = x.rank();
            // (T, 1, half) for (T, heads, dim), (T, half) for (T, dim).
            let angle = if rank == 3 { angle.unsqueeze(1)? } else { angle };
            let (cos, sin) = (angle.cos()?, angle.sin()?);
            let last = rank - 1;
            let a = x.narrow(last, 0, half)?;
            let b = x.narrow(last, half, half)?;
            let rest = x.narrow(last, self.rope_dims, self.dim - self.rope_dims)?;
            let ra = (a.broadcast_mul(&cos)? - b.broadcast_mul(&sin)?)?;
            let rb = (a.broadcast_mul(&sin)? + b.broadcast_mul(&cos)?)?;
            Tensor::cat(&[&ra, &rb, &rest], last)
        })()
        .op(OP, &operands)
    }

    /// The indexer over `x` `(T, d)`, whose tokens follow the state's: the state moved on, and each token's positions
    /// to attend to `(T, n)` u32 (`u32::MAX` for none) on `x`'s device, or `None` where every token sees all of its
    /// positions. Gives too the rows a step back reads ([`IndexerState::after`]).
    pub fn select(&self, x: &Tensor, state: &mut IndexerState) -> Result<(Option<Tensor>, Tensor)> {
        let (t, _) = x.dims2().op(OP, &[("x", x)])?;
        let (block, dim) = (self.block, self.dim);
        let len0 = state.len;
        let eps = self.eps as f32;
        // The raw keys after the tail; the blocks they complete, pooled into their rows.
        let raw = self.k.forward(x)?;
        let rows = Tensor::cat(&[&state.tail, &raw], 0).op(OP, &[("raw", &raw)])?;
        let n_rows = len0 % block + t;
        let complete = n_rows / block;
        if complete > 0 {
            let b0 = len0 / block;
            let positions: Vec<u32> = (0..complete).map(|i| ((b0 + i) * block) as u32).collect();
            let pooled = (|| {
                rows.narrow(0, 0, complete * block)?
                    .reshape((complete, block, dim))?
                    .mean(1)
            })()
            .op(OP, &[("rows", &rows)])?;
            let pooled = nn::rms_norm(&pooled, &self.k_norm, eps).op(OP, &[("pooled", &pooled)])?;
            let pooled = self.rotate(&pooled, &positions)?;
            let (dst, src) = (
                state
                    .blocks
                    .as_candle()
                    .ok_or_else(|| Error::op(OP, &[], "needs candle's tensors"))?,
                pooled
                    .as_candle()
                    .ok_or_else(|| Error::op(OP, &[], "needs candle's tensors"))?,
            );
            dst.slice_set(src, 0, b0)
                .map_err(|e| Error::op(OP, &[("blocks", &state.blocks)], e))?;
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
        let q = self.q.forward(x)?;
        let q = q.reshape((t, self.heads, dim)).op(OP, &[("q", &q)])?;
        let q = nn::rms_norm(&q, &self.q_norm, eps).op(OP, &[("q", &q)])?;
        let positions: Vec<u32> = (len0..len0 + t).map(|p| p as u32).collect();
        let q = self.rotate(&q, &positions)?;
        let keys = state.blocks.narrow(0, 0, seen).op(OP, &[("blocks", &state.blocks)])?;
        // The scores a chunk of tokens at a time, about 16M values each, to the host.
        let n = picks * block + block - 1;
        let mut sel = vec![u32::MAX; t * n];
        let chunk = (16usize << 20) / (self.heads * seen).max(1);
        let chunk = chunk.clamp(1, t);
        let scale = 1.0 / (dim as f64).sqrt();
        for c0 in (0..t).step_by(chunk) {
            let c = chunk.min(t - c0);
            let scores = (|| -> crate::tensor::Result<Vec<f32>> {
                let qc = q.narrow(0, c0, c)?.reshape((c * self.heads, dim))?.contiguous()?;
                qc.matmul(&keys.t()?)?
                    .relu()?
                    .reshape((c, self.heads, seen))?
                    .sum(1)?
                    .affine(scale, 0.0)?
                    .flatten_all()?
                    .to_vec1::<f32>()
            })()
            .op(OP, &[("q", &q), ("blocks", &keys)])?;
            for i in 0..c {
                let ti = c0 + i;
                let p = len0 + ti;
                let visible = (p + 1) / block;
                let row = &scores[i * seen..i * seen + visible];
                let mut order: Vec<u32> = (0..visible as u32).collect();
                if visible > picks {
                    order.select_nth_unstable_by(picks - 1, |&a, &b| row[b as usize].total_cmp(&row[a as usize]));
                    order.truncate(picks);
                }
                let out = &mut sel[ti * n..(ti + 1) * n];
                let mut k = 0;
                for &b in &order {
                    for j in 0..block {
                        out[k] = b * block as u32 + j as u32;
                        k += 1;
                    }
                }
                for j in visible * block..=p {
                    out[k] = j as u32;
                    k += 1;
                }
            }
        }
        let sel = Tensor::from_vec(sel, (t, n), &x.device()).op(OP, &[])?;
        Ok((Some(sel), rows))
    }
}

#[cfg(test)]
#[path = "qsa_tests.rs"]
mod tests;
