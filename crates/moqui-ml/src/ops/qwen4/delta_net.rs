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
//! The projections are the engine's operations, the convolution one call of `candle_nn::fused::causal_conv1d`; the rest (the norms, the decay, the delta rule
//! over the tokens and the gated output norm) is one call of candle's `gated_delta_net` (our fork's candle-nn), a
//! single launch per layer on CUDA however many tokens. It is sequential over the tokens: a prompt's chunked form
//! (llama.cpp's `build_delta_net` chunking, Basalt's `gdn_prompt`) would use the tensor cores.

use candle_nn::gated_delta_net::{gated_delta_net, GatedDeltaNetConfig};

use crate::error::{Error, OpContext, Result};
use crate::ops::linear::Linear;
use crate::tensor::{DType, Device, Tensor};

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

/// What the layer carries between calls: the convolution's last `taps - 1` input rows and each value head's state. A
/// decode step on the CPU updates `s` in place, so a clone shares it, as an attention state's clone shares its cache.
#[derive(Debug, Clone)]
pub struct DeltaState {
    /// `(taps - 1, channels)`.
    pub conv: Tensor,
    /// `(v_heads, head_dim, head_dim)`, `S[h][i][j]` with `i` the key dim.
    pub s: Tensor,
}

/// What a recorded call leaves to take its state back to after any of its tokens ([`GatedDeltaNet::forward_recorded`]):
/// the convolution's rows before the call and the call's inputs, and the state after each token.
#[derive(Debug, Clone)]
pub struct DeltaTrail {
    /// `(taps - 1 + T, channels)`.
    pub rows: Tensor,
    /// `T` states, each `(v_heads, head_dim, head_dim)`.
    pub states: Vec<Tensor>,
}

impl DeltaTrail {
    /// The state as it was after the first `keep` (at least 1) of the call's tokens.
    pub fn state_after(&self, keep: usize) -> Result<DeltaState> {
        let hist = self.rows.dim(0).op(OP, &[("rows", &self.rows)])? - self.states.len();
        let conv = (|| self.rows.narrow(0, keep, hist)?.contiguous())().op(OP, &[("rows", &self.rows)])?;
        let s = self.states.get(keep - 1).cloned().ok_or_else(|| Error::Invalid {
            op: OP.to_string(),
            message: format!("keep {keep} of a call of {} tokens", self.states.len()),
        })?;
        Ok(DeltaState { conv, s })
    }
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
        Ok(self.run(x, state, false)?.0)
    }

    /// [`Self::forward`], with what it takes to step the state back to after any of the tokens: the rule runs a token
    /// at a time, each token's state kept (a few tokens' check of drafted tokens; a call's state is a new tensor, so
    /// keeping it costs no copy).
    pub fn forward_recorded(&self, x: &Tensor, state: &mut DeltaState) -> Result<(Tensor, DeltaTrail)> {
        let (out, trail) = self.run(x, state, true)?;
        let trail = trail.ok_or_else(|| Error::op(OP, &[("x", x)], "no trail recorded"))?;
        Ok((out, trail))
    }

    fn run(&self, x: &Tensor, state: &mut DeltaState, record: bool) -> Result<(Tensor, Option<DeltaTrail>)> {
        let t = x.dims2().op(OP, &[("x", x)])?.0;
        let (hk, hv, dh) = (self.k_heads, self.v_heads, self.head_dim);
        let key_dim = hk * dh;
        let value_dim = hv * dh;
        let qkvz = self.qkvz.forward(x)?;
        let ba = self.beta_alpha.forward(x)?;
        let operands = [("x", x), ("qkvz", &qkvz), ("beta_alpha", &ba)];
        let (qkv, z) = (|| -> crate::tensor::Result<(Tensor, Tensor)> {
            let qkv = qkvz.narrow(1, 0, 2 * key_dim + value_dim)?;
            Ok((qkv, qkvz.narrow(1, 2 * key_dim + value_dim, value_dim)?))
        })()
        .op(OP, &operands)?;
        let prev = state.conv.clone();
        let conv = super::causal_conv(OP, &qkv, &mut state.conv, &self.conv, 1, true)?;
        let rows = if record {
            Some(Tensor::cat(&[&prev, &qkv], 0).op(OP, &operands)?)
        } else {
            None
        };
        let candle = |t: &Tensor| {
            t.as_candle()
                .cloned()
                .ok_or_else(|| Error::op(OP, &[("x", x)], "the delta rule needs candle's tensors"))
        };
        let cfg = GatedDeltaNetConfig {
            k_heads: hk,
            v_heads: hv,
            head_dim: dh,
            eps: self.eps as f32,
            scale: 1.0 / (dh as f32).sqrt(),
            gate_silu: false,
        };
        let s = candle(&state.s)?;
        if let Some(rows) = rows {
            // A token at a time, each token's state kept.
            let (conv, ba, z) = (candle(&conv)?, candle(&ba)?, candle(&z)?);
            let (dt_bias, a, norm) = (candle(&self.dt_bias)?, candle(&self.a)?, candle(&self.norm)?);
            let mut outs = Vec::with_capacity(t);
            let mut states = Vec::with_capacity(t);
            let mut s = s;
            for i in 0..t {
                let row = |m: &candle_core::Tensor| m.narrow(0, i, 1);
                let (out, next) =
                    (|| gated_delta_net(&row(&conv)?, &row(&ba)?, &row(&z)?, &dt_bias, &a, &norm, &s, cfg))()
                        .map_err(|e| Error::op(OP, &operands, e))?;
                outs.push(out);
                states.push(Tensor::from_candle(next.clone()).op(OP, &operands)?);
                s = next;
            }
            let out = candle_core::Tensor::cat(&outs, 0).map_err(|e| Error::op(OP, &operands, e))?;
            state.s = states[t - 1].clone();
            let gated = Tensor::from_candle(out).op(OP, &operands)?;
            return Ok((self.out.forward(&gated)?, Some(DeltaTrail { rows, states })));
        }
        let out = if x.device().is_cpu() && x.dim(0).op(OP, &[("x", x)])? == 1 && s.is_contiguous() {
            // A decode step: the state updated in place (a new 2 MB buffer each step, faulted in and written whole,
            // cost more than the rule's arithmetic).
            candle_nn::gated_delta_net::gated_delta_net_in_place(
                &candle(&conv)?,
                &candle(&ba)?,
                &candle(&z)?,
                &candle(&self.dt_bias)?,
                &candle(&self.a)?,
                &candle(&self.norm)?,
                &s,
                cfg,
            )
            .map_err(|e| Error::op(OP, &operands, e))?
        } else {
            let (out, s) = gated_delta_net(
                &candle(&conv)?,
                &candle(&ba)?,
                &candle(&z)?,
                &candle(&self.dt_bias)?,
                &candle(&self.a)?,
                &candle(&self.norm)?,
                &s,
                cfg,
            )
            .map_err(|e| Error::op(OP, &operands, e))?;
            state.s = Tensor::from_candle(s).op(OP, &operands)?;
            out
        };
        let gated = Tensor::from_candle(out).op(OP, &operands)?;
        Ok((self.out.forward(&gated)?, None))
    }
}

#[cfg(test)]
#[path = "delta_net_tests.rs"]
mod tests;
