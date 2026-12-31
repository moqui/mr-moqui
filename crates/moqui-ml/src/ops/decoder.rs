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

//! A pre-norm decoder layer in one call (plans/archive/Machine-Learning.md §2.1.3, "When a script is too slow"; §2.1.1,
//! the fused blocks; `ec.ml.nn.DecoderLayer`): the block of Llama-like decoders (Qwen2, Qwen3, Llama, Mistral without
//! sliding windows), general in its sizes and parts, never a model.
//!
//! `h + attn(rms_norm(h))`, then `a + mlp(rms_norm(a))`, where `attn` is the query, key and value projections (with
//! their biases where the checkpoint has them), RMSNorm on each head's queries and keys where it has `q_norm` and
//! `k_norm`, rotary positions, the key/value cache's append, scaled dot product attention with grouped-query heads (a
//! mask, causal below the cache, a long prefill in chunks of queries) and the output projection; and `mlp` is
//! `down(act(gate(x)) * up(x))` with SiLU (SwiGLU) or GELU (GeGLU) as `act`. Where the query projection gives a gate
//! beside each head's query (Qwen3.5's), the attention's output is multiplied by its sigmoid. A model that caps its
//! logits or attention scores is not this layer. One whose norms scale by `1 + weight` is given them with the one added.
//!
//! It computes what lib/transformer.js's layer computes from about thirty `ec.ml` calls, by the same operations in the
//! same order: the query, key and value projections share one pass over the compute pool, as the gate and up ones do
//! ([`linear_many`]), and nothing crosses into the script but the result. The weights are the checkpoint's own
//! tensors, never concatenated or copied, so a layer costs no memory of its own.

use crate::tensor::{self, Tensor};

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
    /// GELU's tanh approximation.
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

    fn apply(self, x: &Tensor) -> tensor::Result<Tensor> {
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
    /// Whether `q` gives each head's query and then its gate, `2 * head_dim` a head.
    pub gated: bool,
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
    /// The rotary cos and sin of the new positions, `(seq, n)` or `(b, seq, n)` in `layout`: one angle per rotated pair
    /// (`n` is half the rotary dims) or Hugging Face's full width (`n` is the rotary dims). Rotary dims short of the
    /// head's (partial rotary) leave the rest of each head as it is.
    pub cos: &'a Tensor,
    pub sin: &'a Tensor,
    pub layout: CosSinLayout,
    pub style: RopeStyle,
    /// A mask over the cache and the new positions, broadcastable to `(b, heads, seq, past + seq)`.
    pub attn_mask: Option<&'a Tensor>,
    /// A prefill longer than this attends in chunks of this many queries; 0 for one chunk.
    pub chunk: usize,
}

impl DecoderLayer {
    /// The bytes a call over `(b, t)` new positions makes at most, counted at f32: its result, the projections, the
    /// MLP's widest intermediates, a chunk of queries' scores (about three tensors of them at once in attention's
    /// general path), and the new key and value buffers `cache` allocates when the append passes its capacity.
    pub fn working_bytes(&self, b: usize, t: usize, chunk: usize, cache: Option<&KVCache>) -> usize {
        let (hidden, _) = self.o.features();
        let (inter, _) = self.gate.features();
        let past = cache.map_or(0, KVCache::len);
        let queries = if chunk == 0 { t } else { t.min(chunk) };
        let kv_row = self.kv_heads * self.head_dim;
        let elems = b
            .saturating_mul(t)
            .saturating_mul(
                2 * hidden
                    + (self.heads * if self.gated { 5 } else { 1 } + 2 * self.kv_heads) * self.head_dim
                    + 3 * inter,
            )
            .saturating_add(
                3usize
                    .saturating_mul(b)
                    .saturating_mul(self.heads)
                    .saturating_mul(queries)
                    .saturating_mul(past + t),
            )
            // the appended keys and values made contiguous
            .saturating_add(2usize.saturating_mul(b).saturating_mul(kv_row).saturating_mul(t));
        let grow = cache.map_or(0, |c| {
            c.append_bytes(&[b, self.kv_heads, t, self.head_dim], t, crate::tensor::DType::F32)
        });
        elems.saturating_mul(4).saturating_add(grow)
    }

    /// The layer over `h (b, t, hidden)`, appending to `cache` (keys and values along dim 2) when given; the new hidden
    /// state. If it fails after the append, the cache is truncated back to what it held.
    pub fn forward(&self, h: &Tensor, mut cache: Option<&mut KVCache>, step: &Step) -> Result<Tensor> {
        let operands = [("input", h), ("cos", step.cos), ("sin", step.sin)];
        let e = |err: tensor::Error| Error::op(OP, &operands, err);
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
        let v = v.reshape((b, t, kv, d)).map_err(e)?;
        let (q, open) = if self.gated {
            let both = q.reshape((b, t, heads, 2 * d)).map_err(e)?;
            let part = |at: usize| both.narrow(3, at, d)?.contiguous()?.reshape((b, t, heads * d));
            (part(0).map_err(e)?, Some(part(d).map_err(e)?))
        } else {
            (q, None)
        };
        let (q, k) = match self.norm_rope_fused(&q, &k, step, b, t)? {
            Some((q, k)) => {
                let q = q.reshape((b, t, heads, d)).and_then(|q| q.transpose(1, 2));
                let k = k.reshape((b, t, kv, d)).and_then(|k| k.transpose(1, 2));
                (q.map_err(e)?, k.map_err(e)?)
            }
            None => {
                let mut q = q.reshape((b, t, heads, d)).map_err(e)?;
                let mut k = k.reshape((b, t, kv, d)).map_err(e)?;
                if let (Some(qn), Some(kn)) = (&self.q_norm, &self.k_norm) {
                    q = rms_norm(&q, Some(qn), self.eps)?;
                    k = rms_norm(&k, Some(kn), self.eps)?;
                }
                let cos = step.cos.to_dtype(q.dtype()).map_err(e)?;
                let sin = step.sin.to_dtype(q.dtype()).map_err(e)?;
                let q = rope(&q.transpose(1, 2).map_err(e)?, &cos, &sin, step.style, step.layout)?;
                let k = rope(&k.transpose(1, 2).map_err(e)?, &cos, &sin, step.style, step.layout)?;
                (q, k)
            }
        };
        let v = v.transpose(1, 2).map_err(e)?;
        let (past, k, v) = match cache.as_deref_mut() {
            Some(c) => {
                let past = c.len();
                let (k, v) = c.append(&k, &v)?;
                (past, k, v)
            }
            None => (0, k, v),
        };
        let rest = || -> Result<Tensor> {
            let o = attend(&q, &k, &v, step.attn_mask, past, step.chunk)?;
            let o = o
                .transpose(1, 2)
                .and_then(|o| o.reshape((b, t, heads * d)))
                .and_then(|o| match &open {
                    Some(open) => o.mul(&tensor::nn::sigmoid(open)?),
                    None => Ok(o),
                })
                .map_err(e)?;
            let a = self.o.forward_add(&o, h)?;
            mlp_add(
                &a,
                self.post_norm.as_ref(),
                self.eps,
                self.act,
                [&self.gate, &self.up, &self.down],
            )
        };
        let out = rest();
        if out.is_err() {
            if let Some(c) = cache {
                c.truncate(past);
            }
        }
        out
    }
}

impl DecoderLayer {
    /// On a Vulkan GPU, the per-head norms and rotation of the projections `q (b, t, heads * d)` and `k (b, t, kv * d)`
    /// in one call (candle's `qk_norm_rope_cos_sin`, where four take them otherwise): `q (b * t, heads, d)` and `k (b *
    /// t, kv, d)`. None where it does not apply: another device or engine, no per-head norms, interleaved rotation or
    /// Hugging Face's full-width angles, a dtype but f32.
    fn norm_rope_fused(
        &self,
        q: &Tensor,
        k: &Tensor,
        step: &Step,
        b: usize,
        t: usize,
    ) -> Result<Option<(Tensor, Tensor)>> {
        let (Some(qn), Some(kn)) = (&self.q_norm, &self.k_norm) else {
            return Ok(None);
        };
        if step.style != RopeStyle::Half || step.layout != CosSinLayout::Pairs {
            return Ok(None);
        }
        let candles = (
            q.as_candle(),
            k.as_candle(),
            qn.as_candle(),
            kn.as_candle(),
            step.cos.as_candle(),
            step.sin.as_candle(),
        );
        let (Some(qc), Some(kc), Some(qnc), Some(knc), Some(cos), Some(sin)) = candles else {
            return Ok(None);
        };
        if !qc.device().is_vulkan() || qc.dtype() != candle_core::DType::F32 || kc.dtype() != candle_core::DType::F32 {
            return Ok(None);
        }
        // the angles a row of each new position, (t, n) for one sequence or (b, t, n)
        let rows = b * t;
        let n = *cos.dims().last().unwrap_or(&0);
        let flat = |x: &candle_core::Tensor| -> Option<candle_core::Tensor> {
            let ok = match x.dims() {
                [tt, _] => b == 1 && *tt == t,
                [bb, tt, _] => *bb == b && *tt == t,
                _ => false,
            };
            ok.then(|| {
                x.reshape((rows, n))
                    .and_then(|x| x.to_dtype(candle_core::DType::F32))
                    .ok()
            })
            .flatten()
        };
        let (Some(cos), Some(sin)) = (flat(cos), flat(sin)) else {
            return Ok(None);
        };
        if 2 * n > self.head_dim || sin.dims() != cos.dims() {
            return Ok(None);
        }
        let operands = [("q", q), ("k", k)];
        let fail = |err: candle_core::Error| Error::op(OP, &operands, err);
        let qc = qc.reshape((rows, self.heads * self.head_dim)).map_err(fail)?;
        let kc = kc.reshape((rows, self.kv_heads * self.head_dim)).map_err(fail)?;
        let qnc = qnc.to_dtype(candle_core::DType::F32).map_err(fail)?;
        let knc = knc.to_dtype(candle_core::DType::F32).map_err(fail)?;
        let (qo, ko) = candle_nn::fused::qk_norm_rope_cos_sin(
            &qc,
            &kc,
            &qnc,
            &knc,
            &cos,
            &sin,
            self.heads,
            self.kv_heads,
            self.eps as f32,
        )
        .map_err(fail)?;
        let qo = Tensor::from_candle(qo).op(OP, &operands)?;
        let ko = Tensor::from_candle(ko).op(OP, &operands)?;
        Ok(Some((qo, ko)))
    }
}

/// A layer's second half: `a + down(act(gate(y)) * up(y))` with `y = rms_norm(a)`, of the MLP's `[gate, up, down]`.
pub(super) fn mlp_add(
    a: &Tensor,
    norm: Option<&Tensor>,
    eps: f64,
    act: Activation,
    [gate, up, down]: [&Linear; 3],
) -> Result<Tensor> {
    let e = |err: tensor::Error| Error::op(OP, &[("input", a)], err);
    let y = rms_norm(a, norm, eps)?;
    let mut both = linear_many(&y, &[gate, up])?;
    let up = both.pop().unwrap_or_else(|| unreachable!());
    let gate = both.pop().unwrap_or_else(|| unreachable!());
    let m = match silu_mul_fused(act, &gate, &up).map_err(e)? {
        Some(m) => m,
        None => act.apply(&gate).and_then(|g| g.mul(&up)).map_err(e)?,
    };
    down.forward_add(&m, a)
}

/// `F.silu_mul(gate, up)`: `silu(gate) * up`, in one call on a GPU in f32.
pub fn silu_mul(gate: &Tensor, up: &Tensor) -> Result<Tensor> {
    let operands = [("gate", gate), ("up", up)];
    let compute = || -> tensor::Result<Tensor> {
        if let (Some(g), Some(u)) = (gate.as_candle(), up.as_candle()) {
            let f32s = g.dtype() == candle_core::DType::F32 && u.dtype() == candle_core::DType::F32;
            if !g.device().is_cpu() && f32s && g.shape() == u.shape() {
                let m = candle_nn::fused::silu_mul(g, u).map_err(tensor::Error::from)?;
                return Tensor::from_candle(m);
            }
        }
        gate.silu()?.broadcast_mul(up)
    };
    compute().op("silu_mul", &operands)
}

/// `silu(gate) * up` in one call on a Vulkan GPU (candle's fused `silu_mul`) for SiLU's MLP in f32; None otherwise.
fn silu_mul_fused(act: Activation, gate: &Tensor, up: &Tensor) -> tensor::Result<Option<Tensor>> {
    if act != Activation::Silu {
        return Ok(None);
    }
    let (Some(g), Some(u)) = (gate.as_candle(), up.as_candle()) else {
        return Ok(None);
    };
    if !g.device().is_vulkan()
        || g.dtype() != candle_core::DType::F32
        || u.dtype() != candle_core::DType::F32
        || g.shape() != u.shape()
    {
        return Ok(None);
    }
    let m = candle_nn::fused::silu_mul(g, u).map_err(tensor::Error::from)?;
    Tensor::from_candle(m).map(Some)
}

/// Attention of `q (b, h, t, d)` over all the keys and values, in chunks of `chunk` queries for a long prefill: chunk
/// `c`'s query `i` sees keys `j <= past + c + i`, and the mask's. A mask with a row per query (its second last dim `t`)
/// gives each chunk its own rows.
fn attend(q: &Tensor, k: &Tensor, v: &Tensor, mask: Option<&Tensor>, past: usize, chunk: usize) -> Result<Tensor> {
    let t = q.dims().get(2).copied().unwrap_or(0);
    fn opts(mask: Option<&Tensor>, offset: usize) -> SdpaOptions<'_> {
        SdpaOptions {
            attn_mask: mask,
            causal: Causal::Offset(offset as isize),
            scale: None,
            half: false,
        }
    }
    if chunk == 0 || t <= chunk {
        return scaled_dot_product_attention(q, k, v, &opts(mask, past));
    }
    let per_query = mask.is_some_and(|m| m.rank() >= 2 && m.dims()[m.rank() - 2] == t);
    let mut parts = Vec::new();
    for c in (0..t).step_by(chunk) {
        let n = chunk.min(t - c);
        let qc = q.narrow(2, c, n).op(OP, &[("query", q)])?;
        let mc = match mask {
            Some(m) if per_query => Some(m.narrow(m.rank() - 2, c, n).op(OP, &[("attn_mask", m)])?),
            other => other.cloned(),
        };
        parts.push(scaled_dot_product_attention(&qc, k, v, &opts(mc.as_ref(), past + c))?);
    }
    Tensor::cat(&parts, 2).op(OP, &[("query", q)])
}

#[cfg(test)]
#[path = "decoder_tests.rs"]
mod tests;
