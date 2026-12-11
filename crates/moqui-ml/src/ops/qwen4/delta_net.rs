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

//! Qwen4's linear attention, a Gated DeltaNet (30 of Qwen4-35B-A3B's 40 layers): a fixed-size state per value head in
//! place of a key/value cache.
//!
//! As llama.cpp's `build_layer_attn_linear` and ggml's `gated_delta_net` CPU kernel compute it, for a GGUF's weights:
//! - one projection gives `q`, `k`, `v` (16 key heads, 32 value heads, all of 128) and the output gate `z`, another
//!   `beta` and `alpha` per value head;
//! - `q`, `k` and `v` pass a depthwise causal convolution of 4 taps and SiLU; `q` and `k` are L2-normalized;
//! - the decay is `g = softplus(alpha + dt_bias) * a` (`a` is `-exp(A_log)`, stored so), `beta = sigmoid(beta)`;
//! - value head `h` reads key head `h % 16` (the GGUF's order), and for each token its state `S` (`S[i][j]`, key dim by
//!   value dim) becomes `S * exp(g)`, then `S + k ⊗ (beta * (v - Sᵀk))`, and the output is `Sᵀq / sqrt(128)`;
//! - each head's output is RMS-normalized, multiplied by `sigmoid(z)` (Qwen3.5 used SiLU here) and projected back.
//!
//! This is the sequential form, a token at a time, for the spike's reference and for decoding; a prompt's chunked form
//! (llama.cpp's `build_delta_net` chunking, Basalt's `gdn_prompt`) is a later step.

use crate::error::{OpContext, Result};
use crate::ops::{linear::Linear, norm::rms_norm};
use crate::tensor::{nn, DType, Device, Tensor, D};

const OP: &str = "qwen4.delta_net";

/// The layer's weights and sizes.
#[derive(Debug, Clone)]
pub struct GatedDeltaNet {
    /// `(2 * k_heads * head_dim + 2 * v_heads * head_dim, d)`: `q`, `k`, `v`, then `z`.
    pub qkvz: Linear,
    /// `(2 * v_heads, d)`: `beta`, then `alpha`.
    pub beta_alpha: Linear,
    /// The depthwise kernel over `q`, `k` and `v`, `(channels, taps)`.
    pub conv: Tensor,
    /// `(v_heads,)` each.
    pub dt_bias: Tensor,
    pub a: Tensor,
    /// The output norm's weight, `(head_dim,)`.
    pub norm: Tensor,
    /// `(d, v_heads * head_dim)`.
    pub out: Linear,
    pub k_heads: usize,
    pub v_heads: usize,
    pub head_dim: usize,
    pub eps: f64,
}

/// What the layer carries between calls: the convolution's last `taps - 1` input rows and each value head's state.
#[derive(Debug, Clone)]
pub struct DeltaState {
    /// `(taps - 1, channels)`.
    pub conv: Tensor,
    /// `(v_heads, head_dim, head_dim)`, `S[h][i][j]` with `i` the key dim.
    pub s: Tensor,
}

impl GatedDeltaNet {
    /// A state before any token: zeros.
    pub fn state(&self, device: &Device) -> Result<DeltaState> {
        (|| -> crate::tensor::Result<DeltaState> {
            let (channels, taps) = self.conv.dims2()?;
            Ok(DeltaState {
                conv: Tensor::zeros((taps - 1, channels), DType::F32, device)?,
                s: Tensor::zeros((self.v_heads, self.head_dim, self.head_dim), DType::F32, device)?,
            })
        })()
        .op(OP, &[("conv", &self.conv)])
    }

    /// The layer's output for `x` `(T, d)`, the state moved on past its tokens.
    pub fn forward(&self, x: &Tensor, state: &mut DeltaState) -> Result<Tensor> {
        let (t, _) = x.dims2().op(OP, &[("x", x)])?;
        let (hk, hv, dh) = (self.k_heads, self.v_heads, self.head_dim);
        let key_dim = hk * dh;
        let value_dim = hv * dh;
        let qkvz = self.qkvz.forward(x)?;
        let ba = self.beta_alpha.forward(x)?;
        let operands = [("x", x), ("qkvz", &qkvz), ("beta_alpha", &ba)];
        type Parts = (Tensor, Tensor, Tensor, Tensor, Tensor, Tensor);
        let (q, k, v, z, beta, g) = (|| -> crate::tensor::Result<Parts> {
            let qkv = qkvz.narrow(1, 0, 2 * key_dim + value_dim)?;
            let z = qkvz
                .narrow(1, 2 * key_dim + value_dim, value_dim)?
                .reshape((t, hv, dh))?;
            let beta = nn::sigmoid(&ba.narrow(1, 0, hv)?)?;
            let alpha = ba.narrow(1, hv, hv)?.broadcast_add(&self.dt_bias)?;
            let g = softplus(&alpha)?.broadcast_mul(&self.a)?;
            let conv = self.conv_step(&qkv, &mut state.conv)?.silu()?;
            let q = l2_norm(&conv.narrow(1, 0, key_dim)?.reshape((t, hk, dh))?, self.eps)?;
            let k = l2_norm(&conv.narrow(1, key_dim, key_dim)?.reshape((t, hk, dh))?, self.eps)?;
            let v = conv.narrow(1, 2 * key_dim, value_dim)?.reshape((t, hv, dh))?;
            // Value head h reads key head h % hk: the key heads repeated whole.
            let repeat = |x: &Tensor| Tensor::cat(&vec![x; hv / hk], 1);
            Ok((repeat(&q)?, repeat(&k)?, v, z, beta, g))
        })()
        .op(OP, &operands)?;
        let o = self.recurrence(&q, &k, &v, &beta, &g, &mut state.s)?;
        let normed = rms_norm(&o, Some(&self.norm), self.eps)?;
        let gated =
            (|| (normed.clone() * nn::sigmoid(&z)?)?.reshape((t, value_dim)))().op(OP, &[("o", &o), ("z", &z)])?;
        self.out.forward(&gated)
    }

    /// The depthwise causal convolution of `x` `(T, channels)` after the state's rows, which move on to the last ones.
    fn conv_step(&self, x: &Tensor, prev: &mut Tensor) -> crate::tensor::Result<Tensor> {
        let t = x.dim(0)?;
        let taps = self.conv.dim(1)?;
        let padded = Tensor::cat(&[&*prev, x], 0)?;
        let mut out = padded
            .narrow(0, 0, t)?
            .broadcast_mul(&self.conv.narrow(1, 0, 1)?.squeeze(1)?)?;
        for j in 1..taps {
            out = (out
                + padded
                    .narrow(0, j, t)?
                    .broadcast_mul(&self.conv.narrow(1, j, 1)?.squeeze(1)?)?)?;
        }
        *prev = padded.narrow(0, t, taps - 1)?.contiguous()?;
        Ok(out)
    }

    /// The delta rule over the tokens in order: `q`, `k`, `v` `(T, hv, dh)`, `beta`, `g` `(T, hv)`; gives `(T, hv, dh)`.
    fn recurrence(
        &self,
        q: &Tensor,
        k: &Tensor,
        v: &Tensor,
        beta: &Tensor,
        g: &Tensor,
        s: &mut Tensor,
    ) -> Result<Tensor> {
        let operands = [("q", q), ("k", k), ("v", v), ("beta", beta), ("g", g)];
        let scale = 1.0 / (self.head_dim as f64).sqrt();
        (|| {
            let t = q.dim(0)?;
            let mut outs = Vec::with_capacity(t);
            for i in 0..t {
                let qi = q.get(i)?.unsqueeze(1)?; // (hv, 1, dh)
                let ki = k.get(i)?.unsqueeze(1)?;
                let vi = v.get(i)?.unsqueeze(1)?;
                let decay = g.get(i)?.exp()?.reshape((self.v_heads, 1, 1))?;
                let bi = beta.get(i)?.reshape((self.v_heads, 1, 1))?;
                let decayed = s.broadcast_mul(&decay)?;
                // kᵀS: (hv, 1, dh) by (hv, dh, dh), the value dims of Sᵀk.
                let delta = (vi - ki.matmul(&decayed)?)?.broadcast_mul(&bi)?;
                *s = (decayed + ki.transpose(1, 2)?.matmul(&delta)?)?;
                outs.push(qi.matmul(s)?.squeeze(1)?.affine(scale, 0.0)?);
            }
            Tensor::stack(&outs, 0)
        })()
        .op(OP, &operands)
    }
}

/// `x / sqrt(sum(x^2) + eps)` over the last dim, as llama.cpp's `build_gdn_l2_norm`.
fn l2_norm(x: &Tensor, eps: f64) -> crate::tensor::Result<Tensor> {
    let sum = x.sqr()?.sum_keepdim(D::Minus1)?;
    x.broadcast_div(&(sum + eps)?.sqrt()?)
}

/// `log(1 + exp(x))`, as `max(x, 0) + log(1 + exp(-|x|))` so that a large `x` does not overflow.
fn softplus(x: &Tensor) -> crate::tensor::Result<Tensor> {
    x.relu()? + (x.abs()?.neg()?.exp()? + 1.0)?.log()?
}

#[cfg(test)]
#[path = "delta_net_tests.rs"]
mod tests;
