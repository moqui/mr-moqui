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
//! - Queries and keys are RMS-normalized per head, then rotated in GPT-NeoX's style over their first 64 dims (the
//!   `IMROPE` of a text token: its three positions are equal, so the sections do not matter).
//! - The output of each head is multiplied by `sigmoid(gate)` before the output projection.
//!
//! The model's sparse attention (QSA: an indexer picks at most 2048 cached tokens for each query) is left out: up to
//! that many tokens it keeps them all, so dense attention is exact there, which is all the spike's comparisons need.

use crate::error::{OpContext, Result};
use crate::ops::attention::{scaled_dot_product_attention, Causal, SdpaOptions};
use crate::ops::kv_cache::KVCache;
use crate::ops::rope::{rope, rope_cos_sin, CosSinLayout, RopeStyle};
use crate::ops::{linear::Linear, norm::rms_norm};
use crate::tensor::{nn, DType, Tensor};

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
    pub rope_theta: f64,
    pub eps: f64,
}

/// The keys and values so far, `(1, kv_heads, positions, head_dim)`.
#[derive(Debug, Clone)]
pub struct AttentionState {
    pub cache: KVCache,
}

impl AttentionState {
    /// An empty cache of at most `max_len` positions.
    pub fn new(max_len: usize) -> Self {
        AttentionState {
            cache: KVCache::new(2, max_len),
        }
    }
}

impl Attention {
    /// The layer's output for `x` `(T, d)`, whose tokens follow the state's.
    pub fn forward(&self, x: &Tensor, state: &mut AttentionState) -> Result<Tensor> {
        let (t, _) = x.dims2().op(OP, &[("x", x)])?;
        let (h, hk, dh) = (self.heads, self.kv_heads, self.head_dim);
        let qg = self.q.forward(x)?;
        let k = self.k.forward(x)?;
        let v = self.v.forward(x)?;
        // (1, heads, T, head_dim), as the rope and attention take them.
        let heads_first = |x: Tensor| x.transpose(0, 1)?.unsqueeze(0)?.contiguous();
        let (q, gate, k, v) = (|| {
            let qg = qg.reshape((t, h, 2 * dh))?;
            Ok::<_, crate::tensor::Error>((
                qg.narrow(2, 0, dh)?,
                qg.narrow(2, dh, dh)?.contiguous()?,
                k.reshape((t, hk, dh))?,
                v.reshape((t, hk, dh))?,
            ))
        })()
        .op(OP, &[("q", &qg), ("k", &k), ("v", &v)])?;
        let q = rms_norm(&q, Some(&self.q_norm), self.eps)?;
        let k = rms_norm(&k, Some(&self.k_norm), self.eps)?;
        let start = state.cache.len() as u32;
        let positions: Vec<u32> = (start..start + t as u32).collect();
        let (cos, sin) = rope_cos_sin(&positions, self.rope_dims, self.rope_theta, DType::F32, &x.device())?;
        let q = rope(
            &heads_first(q).op(OP, &[])?,
            &cos,
            &sin,
            RopeStyle::Half,
            CosSinLayout::Pairs,
        )?;
        let k = rope(
            &heads_first(k).op(OP, &[])?,
            &cos,
            &sin,
            RopeStyle::Half,
            CosSinLayout::Pairs,
        )?;
        let v = heads_first(v).op(OP, &[])?;
        let (keys, values) = state.cache.append(&k, &v)?;
        let opts = SdpaOptions {
            attn_mask: None,
            causal: Causal::BottomRight,
            scale: Some(1.0 / (dh as f64).sqrt()),
        };
        let attn = scaled_dot_product_attention(&q, &keys, &values, &opts)?;
        let gated = (|| {
            let attn = attn.squeeze(0)?.transpose(0, 1)?; // (T, heads, head_dim)
            (attn * nn::sigmoid(&gate)?)?.reshape((t, h * dh))
        })()
        .op(OP, &[("attn", &attn), ("gate", &gate)])?;
        self.o.forward(&gated)
    }
}
