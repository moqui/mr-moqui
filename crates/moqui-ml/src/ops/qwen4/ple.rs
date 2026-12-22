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

//! Qwen4's per-layer embedding (PLE): before one layer (the second in Qwen4-35B-A3B), each token's n-gram embedding
//! (its 16 engram rows joined, `(T, 2048)`) is gated into every residual stream and run through a short convolution.
//!
//! As llama.cpp's `build_ple` and transformers' `Qwen4MoeTextPLELayer` compute it, with `norm` a per-stream RMS norm
//! scaled by its own `(hc, d)` weight:
//! - `key = norm(key_proj(emb))` per stream, `query = norm(hidden)`, `value = value_proj(emb)`;
//! - each stream's score `s = <key, query> / sqrt(d)` gates the value: `gated = value * sigmoid(sign(s) * sqrt(|s|))`
//!   (`|s|` at least 1e-6);
//! - `conv` is a depthwise causal convolution, dilated by the n-gram size (3), of `norm(gated)` over the tokens;
//! - the residual becomes `hidden + gated + silu(conv)`.
//!
//! The convolution reads `(kernel - 1) * dilation` earlier rows (9), which [`PleState`] keeps between calls so that a
//! prompt in pieces, or a token at a time, gives what the whole prompt does; it starts as zeros.

use super::hyper::streams_norm;
use crate::error::{OpContext, Result};
use crate::ops::linear::Linear;
use crate::tensor::{nn, DType, Device, Tensor, D};

const OP: &str = "qwen4.ple";

/// The layer's weights.
#[derive(Debug, Clone)]
pub struct Ple {
    /// `(hc * d, ple_dim)`.
    pub key: Linear,
    /// `(d, ple_dim)`.
    pub value: Linear,
    /// The three per-stream norm weights, each `(hc, d)`.
    pub norm_key: Tensor,
    pub norm_query: Tensor,
    pub norm_conv: Tensor,
    /// The depthwise kernel, `(hc * d, kernel)`.
    pub conv: Tensor,
    /// The convolution's dilation: the n-gram size.
    pub dilation: usize,
    pub eps: f64,
}

/// The rows the convolution reads before a call's tokens: `(history, hc * d)`.
#[derive(Debug, Clone)]
pub struct PleState(pub Tensor);

impl PleState {
    /// The state after the first `keep` tokens of a recorded call, from its rows ([`Ple::forward_recorded`]).
    pub fn after(rows: &Tensor, keep: usize, history: usize) -> Result<PleState> {
        let s = (|| rows.narrow(0, keep, history)?.contiguous())().op(OP, &[("rows", rows)])?;
        Ok(PleState(s))
    }
}

/// The two projections that depend only on the engram rows, independent of the residual and history.
pub(super) struct Projected {
    key: Tensor,
    value: Tensor,
}

impl Ple {
    pub(super) fn project(&self, emb: &Tensor) -> Result<Projected> {
        let (hc, d) = self.norm_key.dims2().op(OP, &[("norm", &self.norm_key)])?;
        let key = self.key.forward(emb)?.reshape(((), hc, d)).op(OP, &[("emb", emb)])?;
        Ok(Projected {
            key: streams_norm(&key, &self.norm_key, self.eps)?,
            value: self.value.forward(emb)?,
        })
    }

    /// The rows of history the convolution needs.
    pub fn history(&self) -> Result<usize> {
        let k = self.conv.dim(1).op(OP, &[("conv", &self.conv)])?;
        Ok((k - 1) * self.dilation)
    }

    /// A state before any token: zeros.
    pub fn state(&self, device: &Device) -> Result<PleState> {
        let c = self.conv.dim(0).op(OP, &[("conv", &self.conv)])?;
        Ok(PleState(
            Tensor::zeros((self.history()?, c), DType::F32, device).op(OP, &[])?,
        ))
    }

    /// The residual `hidden` `(T, hc, d)` with the n-gram embeddings `emb` `(T, ple_dim)` added.
    pub fn forward(&self, hidden: &Tensor, emb: &Tensor, state: &mut PleState) -> Result<Tensor> {
        Ok(self.forward_projected(hidden, self.project(emb)?, state, false)?.0)
    }

    /// [`Self::forward`], with the convolution's rows before the call and the call's own, `(history + T, hc * d)`: the
    /// state after the first `keep` tokens is `rows[keep..keep + history]` ([`PleState::after`]).
    pub fn forward_recorded(&self, hidden: &Tensor, emb: &Tensor, state: &mut PleState) -> Result<(Tensor, Tensor)> {
        let (out, rows) = self.forward_projected(hidden, self.project(emb)?, state, true)?;
        let rows = rows.ok_or_else(|| crate::error::Error::op(OP, &[("hidden", hidden)], "no rows recorded"))?;
        Ok((out, rows))
    }

    pub(super) fn forward_projected(
        &self,
        hidden: &Tensor,
        Projected { key, value }: Projected,
        state: &mut PleState,
        record: bool,
    ) -> Result<(Tensor, Option<Tensor>)> {
        let (t, hc, d) = hidden.dims3().op(OP, &[("hidden", hidden)])?;
        let streams = |x: &Tensor, w: &Tensor| -> Result<Tensor> {
            let x = x.reshape((t, hc, d)).op(OP, &[("x", x)])?;
            streams_norm(&x, w, self.eps)
        };
        let query = streams(hidden, &self.norm_query)?;
        let gated = (|| {
            let s = (key.clone() * query.clone())?
                .sum_keepdim(D::Minus1)?
                .affine(1.0 / (d as f64).sqrt(), 0.0)?;
            let gate = nn::sigmoid(&(s.sign()? * s.abs()?.clamp(1e-6, f64::INFINITY)?.sqrt()?)?)?;
            value.unsqueeze(1)?.broadcast_mul(&gate)
        })()
        .op(OP, &[("key", &key), ("query", &query), ("value", &value)])?;
        let normalized = streams(&gated, &self.norm_conv)?
            .reshape((t, hc * d))
            .op(OP, &[("gated", &gated)])?;
        let prev = state.0.clone();
        let conv = super::causal_conv(OP, &normalized, &mut state.0, &self.conv, self.dilation, true)?;
        let rows = if record {
            Some(Tensor::cat(&[&prev, &normalized], 0).op(OP, &[("normalized", &normalized)])?)
        } else {
            None
        };
        let out =
            (|| (hidden + gated)? + conv.reshape((t, hc, d))?)().op(OP, &[("hidden", hidden), ("conv", &conv)])?;
        Ok((out, rows))
    }
}

#[cfg(test)]
#[path = "ple_tests.rs"]
mod tests;
