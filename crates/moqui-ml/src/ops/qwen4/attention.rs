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

//! Qwen4's full attention layers (every fourth): grouped-query attention with a gate per query head, as llama.cpp's
//! `build_layer_attn` computes it for a GGUF's weights.
//!
//! - The query projection gives each head its query and its gate side by side (`[q(256) | gate(256)]` per head); keys
//!   and values have 2 heads of 256.
//! - Queries and keys are RMS-normalized per head, then rotated in GPT-NeoX's style over their first 64 dims by their
//!   token's position, whose three parts an image's tokens have apart ([`super::positions`]).
//! - The output of each head is multiplied by `sigmoid(gate)` before the output projection.
//!
//! After the projections it is three fused calls of `candle_nn::fused` (our candle fork): the norms and rotation
//! (`qk_norm_rope`; `qk_norm_rope_cos_sin` where a call has an image's tokens), the keys and values written into a cache sized for the context (`kv_write`), and causal attention
//! with the gate (`attention_gated`).
//!
//! The model's sparse attention (QSA, [`super::qsa`]): an indexer picks the cached positions each token attends to,
//! at most 2048 and its own block's; up to about that many it picks them all.

use candle_nn::fused::AttentionShape;

use crate::error::{Error, OpContext, Result};
use crate::ops::linear::Linear;
use crate::tensor::{DType, Device, Tensor};

use super::positions::{Turn, Turns};
use super::qsa::{Indexer, IndexerState};
use super::{fused, on_candle, qk_norm_turn};

const OP: &str = "qwen4.attention";

/// The layer's weights and sizes.
#[derive(Debug, Clone)]
pub struct Attention {
    /// `(heads * 2 * head_dim, d)`: each head's query, then its gate.
    pub q: Linear,
    /// `(kv_heads * head_dim, d)` each.
    pub k: Linear,
    pub v: Linear,
    /// `(head_dim,)` each.
    pub q_norm: Tensor,
    pub k_norm: Tensor,
    /// `(d, heads * head_dim)`.
    pub o: Linear,
    pub heads: usize,
    pub kv_heads: usize,
    pub head_dim: usize,
    /// The rotated dims at the start of each head (64).
    pub rope_dims: usize,
    /// The rotation's inverse frequencies, `theta^(-2i / rope_dims)` for each pair, `(rope_dims / 2,)` on the device.
    pub inv_freq: Tensor,
    pub eps: f64,
    /// QSA's indexer, where the layer has one (and the placement runs it).
    pub indexer: Option<Indexer>,
}

/// The keys and values so far: a cache `(2, kv_heads, capacity, head_dim)` (keys, then values) and the places filled.
#[derive(Debug, Clone)]
pub struct AttentionState {
    pub cache: Tensor,
    pub len: usize,
    /// The indexer's, for a layer with one.
    pub index: Option<IndexerState>,
}

impl Attention {
    /// The inverse frequencies of a rotation over `rope_dims` with `theta`, in f32 as Hugging Face computes them.
    pub fn inv_freq(rope_dims: usize, theta: f64, device: &Device) -> Result<Tensor> {
        let inv: Vec<f32> = (0..rope_dims / 2)
            .map(|i| (1.0 / theta.powf((2 * i) as f64 / rope_dims as f64)) as f32)
            .collect();
        Tensor::from_vec(inv, rope_dims / 2, device).op(OP, &[])
    }

    /// An empty cache of `capacity` places on `device`, of `dtype` (f32; on CUDA f16 too).
    pub fn state(&self, capacity: usize, device: &Device, dtype: DType) -> Result<AttentionState> {
        let cache = Tensor::zeros((2, self.kv_heads, capacity, self.head_dim), dtype, device).op(OP, &[])?;
        let index = match &self.indexer {
            Some(ix) => Some(ix.state(capacity, device)?),
            None => None,
        };
        Ok(AttentionState { cache, len: 0, index })
    }

    /// The layer's output for `x` `(T, d)`, whose tokens follow the state's and turn by `turns`, their sequence's.
    pub fn forward(&self, x: &Tensor, state: &mut AttentionState, turns: &Turns<'_>) -> Result<Tensor> {
        Ok(self.forward_recorded(x, state, turns)?.0)
    }

    /// [`Self::forward`], with the indexer's rows a step back reads ([`IndexerState::after`]), for a layer with one.
    pub fn forward_recorded(
        &self,
        x: &Tensor,
        state: &mut AttentionState,
        turns: &Turns<'_>,
    ) -> Result<(Tensor, Option<Tensor>)> {
        self.advance(x, state, turns, false)?
            .ok_or_else(|| Error::op(OP, &[], "missing attention output"))
    }

    /// A known draft-model input needs only the KV and indexer updates.
    pub(super) fn cache(&self, x: &Tensor, state: &mut AttentionState, turns: &Turns<'_>) -> Result<()> {
        self.advance(x, state, turns, true)?;
        Ok(())
    }

    fn advance(
        &self,
        x: &Tensor,
        state: &mut AttentionState,
        turns: &Turns<'_>,
        cache_only: bool,
    ) -> Result<Option<(Tensor, Option<Tensor>)>> {
        let (t, _) = x.dims2().op(OP, &[("x", x)])?;
        let (hk, dh) = (self.kv_heads, self.head_dim);
        let capacity = state.cache.dim(2).op(OP, &[("cache", &state.cache)])?;
        if state.len + t > capacity {
            return Err(Error::Invalid {
                op: OP.to_string(),
                message: format!("{} tokens after {} fill the context of {capacity}", t, state.len),
            });
        }
        // The indexer reads the layer's input first, as llama.cpp's graph orders it.
        let (sel, rows) = match (&self.indexer, state.index.as_mut()) {
            (Some(ix), Some(index)) => {
                let (sel, rows) = ix.select(x, index, turns)?;
                (sel, Some(rows))
            }
            _ => (None, None),
        };
        let qg = self.q.forward(x)?;
        let k = self.k.forward(x)?;
        let v = self.v.forward(x)?;
        let operands = [("q", &qg), ("k", &k), ("v", &v)];
        let fail = |e: candle_core::Error| Error::op(OP, &operands, e);
        let shape = AttentionShape {
            heads: self.heads,
            kv_heads: hk,
            head_dim: dh,
            rot: self.rope_dims,
        };
        let (qgc, kc) = (on_candle(OP, &qg)?, on_candle(OP, &k)?);
        let (q_norm, k_norm) = (on_candle(OP, &self.q_norm)?, on_candle(OP, &self.k_norm)?);
        let eps = self.eps as f32;
        let (q, k) = match turns.tokens(state.len, t, &x.device())? {
            Turn::From(position) => {
                let inv_freq = on_candle(OP, &self.inv_freq)?;
                candle_nn::fused::qk_norm_rope(&qgc, &kc, &q_norm, &k_norm, &inv_freq, shape, position, eps)
            }
            Turn::By(cos, sin) => {
                let (cos, sin) = (on_candle(OP, &cos)?, on_candle(OP, &sin)?);
                qk_norm_turn(&qgc, &kc, &q_norm, &k_norm, &cos, &sin, self.heads, hk, eps)
            }
        }
        .map_err(fail)?;
        let v = on_candle(OP, &v)?.reshape((t, hk, dh)).map_err(fail)?;
        let cache = on_candle(OP, &state.cache)?;
        candle_nn::fused::kv_write(&cache, &k, &v, state.len).map_err(fail)?;
        if cache_only {
            state.len += t;
            return Ok(None);
        }
        let scale = 1.0 / (dh as f32).sqrt();
        let sel = match &sel {
            Some(s) => Some(on_candle(OP, s)?),
            None => None,
        };
        let attn = fused(
            OP,
            &operands,
            candle_nn::fused::attention_gated_selected(
                &q,
                &cache,
                &qgc,
                state.len,
                scale,
                sel.as_ref(),
                self.indexer.as_ref().map_or(1, |ix| ix.block),
            ),
        )?;
        state.len += t;
        Ok(Some((self.o.forward(&attn)?, rows)))
    }
}
