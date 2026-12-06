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

//! A pre-norm decoder layer in one call (plans/Machine-Learning.md §2.1.3, "When a script is too slow"; §2.1.1, the
//! fused blocks; `ec.ml.nn.DecoderLayer`): the block of Llama-like decoders (Qwen2, Qwen3, Llama, Mistral without
//! sliding windows), general in its sizes and parts, never a model.
//!
//! `h + attn(rms_norm(h))`, then `a + mlp(rms_norm(a))`, where `attn` is the query, key and value projections (with
//! their biases where the checkpoint has them), RMSNorm on each head's queries and keys where it has `q_norm` and
//! `k_norm`, rotary positions, the key/value cache's append, scaled dot product attention with grouped-query heads (a
//! mask, causal below the cache, a long prefill in chunks of queries) and the output projection; and `mlp` is
//! `down(act(gate(x)) * up(x))` with SiLU (SwiGLU) or GELU (GeGLU) as `act`.
//!
//! It computes what lib/transformer.js's layer computes from about thirty `ec.ml` calls, by the same operations in the
//! same order: the query, key and value projections share one pass over the compute pool, as the gate and up ones do
//! ([`linear_many`]), and nothing crosses into the script but the result. The weights are the checkpoint's own
//! tensors, never concatenated or copied, so a layer costs no memory of its own.

use candle_core::Tensor;

use super::linear::{linear_many, Linear};
use super::{rms_norm, rope, scaled_dot_product_attention, Causal, CosSinLayout, KVCache, RopeStyle, SdpaOptions};
use crate::error::{Error, OpContext, Result};

const OP: &str = "DecoderLayer";

/// The MLP's activation on the gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    /// SiLU: SwiGLU, as Llama, Qwen and Mistral have.
    Silu,
    /// GELU, exact (erf).
    Gelu,
    /// GELU's tanh approximation: GeGLU as Gemma has.
    GeluTanh,
}

impl Activation {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "silu" | "swish" | "swiglu" => Ok(Activation::Silu),
            "gelu" | "geglu" => Ok(Activation::Gelu),
            "gelu_tanh" | "gelu_pytorch_tanh" | "gelu_new" => Ok(Activation::GeluTanh),
            _ => Err(Error::invalid(
                OP,
                format!("activation '{text}' is not silu, gelu or gelu_tanh"),
            )),
        }
    }

    fn apply(self, x: &Tensor) -> candle_core::Result<Tensor> {
        match self {
            Activation::Silu => x.silu(),
            Activation::Gelu => x.gelu_erf(),
            Activation::GeluTanh => x.gelu(),
        }
    }
}

/// A decoder layer's weights and sizes.
#[derive(Debug, Clone)]
pub struct DecoderLayer {
    pub heads: usize,
    pub kv_heads: usize,
    pub head_dim: usize,
    /// The epsilon of every RMSNorm in the layer.
    pub eps: f64,
    pub act: Activation,
    pub input_norm: Option<Tensor>,
    pub q: Linear,
    pub k: Linear,
    pub v: Linear,
    pub o: Linear,
    /// RMSNorm over each head's queries and keys, as Qwen3 has; both or neither.
    pub q_norm: Option<Tensor>,
    pub k_norm: Option<Tensor>,
    pub post_norm: Option<Tensor>,
    pub gate: Linear,
    pub up: Linear,
    pub down: Linear,
}

/// What one call of a layer needs besides the hidden state and the cache.
#[derive(Debug, Clone, Copy)]
pub struct Step<'a> {
    /// The rotary cos and sin of the new positions, `(seq, n)` or `(b, seq, n)`, one angle per pair or Hugging Face's
    /// full width ([`CosSinLayout`], told apart by the width as `F.rope` does).
    pub cos: &'a Tensor,
    pub sin: &'a Tensor,
    pub style: RopeStyle,
    /// A mask over the cache and the new positions, broadcastable to `(b, heads, seq, past + seq)`.
    pub attn_mask: Option<&'a Tensor>,
    /// A prefill longer than this attends in chunks of this many queries; 0 for one chunk.
    pub chunk: usize,
}

impl DecoderLayer {
    /// The bytes of f32 a call over `(b, t)` new positions with `past` cached ones makes at most: its result, the
    /// projections, the MLP's widest intermediates, a chunk's scores and the cache's growth.
    pub fn working_bytes(&self, b: usize, t: usize, past: usize, chunk: usize) -> usize {
        let hidden = self.o.dense_weight().map_or(0, |w| w.dims()[0]);
        let inter = self.gate.dense_weight().map_or(0, |w| w.dims()[0]);
        let queries = if chunk == 0 { t } else { t.min(chunk) };
        let elems = b
            .saturating_mul(t)
            .saturating_mul(2 * hidden + (self.heads + 2 * self.kv_heads) * self.head_dim + 3 * inter)
            .saturating_add(
                b.saturating_mul(self.heads)
                    .saturating_mul(queries)
                    .saturating_mul(past + t),
            )
            .saturating_add(
                8usize
                    .saturating_mul(b)
                    .saturating_mul(self.kv_heads * self.head_dim)
                    .saturating_mul(t),
            );
        elems.saturating_mul(4)
    }

    /// The layer over `h (b, t, hidden)`, appending to `cache` (keys and values along dim 2) when given; the new hidden
    /// state.
    pub fn forward(&self, h: &Tensor, cache: Option<&mut KVCache>, step: &Step) -> Result<Tensor> {
        let operands = [("input", h), ("cos", step.cos), ("sin", step.sin)];
        let e = |err: candle_core::Error| Error::op(OP, &operands, err);
        let (b, t, _hidden) = h.dims3().op(OP, &operands)?;
        if self.kv_heads == 0 || !self.heads.is_multiple_of(self.kv_heads) {
            return Err(Error::op(
                OP,
                &operands,
                format!(
                    "{} query heads are not a multiple of {} key/value heads",
                    self.heads, self.kv_heads
                ),
            ));
        }
        let (heads, kv, d) = (self.heads, self.kv_heads, self.head_dim);
        let x = rms_norm(h, self.input_norm.as_ref(), self.eps)?;
        let mut qkv = linear_many(&x, &[&self.q, &self.k, &self.v])?;
        let v = qkv.pop().unwrap_or_else(|| unreachable!());
        let k = qkv.pop().unwrap_or_else(|| unreachable!());
        let q = qkv.pop().unwrap_or_else(|| unreachable!());
        let mut q = q.reshape((b, t, heads, d)).map_err(e)?;
        let mut k = k.reshape((b, t, kv, d)).map_err(e)?;
        let v = v.reshape((b, t, kv, d)).map_err(e)?;
        if let (Some(qn), Some(kn)) = (&self.q_norm, &self.k_norm) {
            q = rms_norm(&q, Some(qn), self.eps)?;
            k = rms_norm(&k, Some(kn), self.eps)?;
        }
        let layout = if step.cos.dims().last() == Some(&d) {
            CosSinLayout::Full
        } else {
            CosSinLayout::Pairs
        };
        let cos = step.cos.to_dtype(q.dtype()).map_err(e)?;
        let sin = step.sin.to_dtype(q.dtype()).map_err(e)?;
        let q = rope(&q.transpose(1, 2).map_err(e)?, &cos, &sin, step.style, layout)?;
        let k = rope(&k.transpose(1, 2).map_err(e)?, &cos, &sin, step.style, layout)?;
        let v = v.transpose(1, 2).map_err(e)?;
        let (past, k, v) = match cache {
            Some(c) => {
                let past = c.len();
                let (k, v) = c.append(&k, &v)?;
                (past, k, v)
            }
            None => (0, k, v),
        };
        let o = attend(&q, &k, &v, step.attn_mask, past, step.chunk)?;
        let o = o
            .transpose(1, 2)
            .and_then(|o| o.reshape((b, t, heads * d)))
            .map_err(e)?;
        let a = h.add(&self.o.forward(&o)?).map_err(e)?;
        let y = rms_norm(&a, self.post_norm.as_ref(), self.eps)?;
        let mut gu = linear_many(&y, &[&self.gate, &self.up])?;
        let up = gu.pop().unwrap_or_else(|| unreachable!());
        let gate = gu.pop().unwrap_or_else(|| unreachable!());
        let m = self.act.apply(&gate).and_then(|g| g.mul(&up)).map_err(e)?;
        a.add(&self.down.forward(&m)?).map_err(e)
    }
}

/// Attention of `q (b, h, t, d)` over all the keys and values, in chunks of `chunk` queries for a long prefill: chunk
/// `c`'s query `i` sees keys `j <= past + c + i`, and the mask's.
fn attend(q: &Tensor, k: &Tensor, v: &Tensor, mask: Option<&Tensor>, past: usize, chunk: usize) -> Result<Tensor> {
    let t = q.dims().get(2).copied().unwrap_or(0);
    let opts = |offset: usize| SdpaOptions {
        attn_mask: mask,
        causal: Causal::Offset(offset as isize),
        scale: None,
    };
    if chunk == 0 || t <= chunk {
        return scaled_dot_product_attention(q, k, v, &opts(past));
    }
    let mut parts = Vec::new();
    for c in (0..t).step_by(chunk) {
        let n = chunk.min(t - c);
        let qc = q.narrow(2, c, n).op(OP, &[("query", q)])?;
        parts.push(scaled_dot_product_attention(&qc, k, v, &opts(past + c))?);
    }
    Tensor::cat(&parts, 2).op(OP, &[("query", q)])
}

#[cfg(test)]
#[path = "decoder_tests.rs"]
mod tests;
