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

//! A pre-norm layer whose attention is linear, a Gated DeltaNet, in one call (`ec.ml.nn.DeltaLayer`): 24 of Qwen3.5-9B's
//! 32 layers, from a checkpoint's own weights. [`super::DecoderLayer`] is the full-attention kind beside it.
//!
//! `h + delta(rms_norm(h))`, then `a + mlp(rms_norm(a))`. The rule is [`super::qwen4::GatedDeltaNet`]'s, with what a
//! checkpoint has in another form than a GGUF of Qwen4:
//! - the projections of `q`, `k` and `v`, of the output gate, and of `beta` and `alpha` are four weights;
//! - value head `h` reads key head `h / (v_heads / k_heads)`, where candle's rule reads `h % k_heads`. So each query and
//!   key goes to it once for every value head that reads it, and no weight is put in another order;
//! - the output gate is SiLU, where Qwen4 has a sigmoid.
//!
//! One sequence at a time: its state has no positions, so nothing of it can be taken back.

use candle_nn::gated_delta_net::GatedDeltaNetConfig;

use super::decoder::{mlp_add, Activation};
use super::linear::{linear_many, Linear};
use super::qwen4::{causal_conv, delta_rule, DeltaState, RuleWeights};
use super::rms_norm;
use crate::error::{Error, OpContext, Result};
use crate::tensor::{self, DType, Tensor};

const OP: &str = "DeltaLayer";

/// The layer's weights and sizes.
#[derive(Debug, Clone)]
pub struct DeltaLayer {
    pub k_heads: usize,
    pub v_heads: usize,
    pub head_dim: usize,
    /// The epsilon of every RMSNorm in the layer.
    pub eps: f64,
    pub input_norm: Option<Tensor>,
    /// `(2 * k_heads * head_dim + v_heads * head_dim, d)`.
    pub qkv: Linear,
    /// `(v_heads * head_dim, d)`.
    pub z: Linear,
    /// `(v_heads, d)` each.
    pub beta: Linear,
    pub alpha: Linear,
    /// The depthwise kernel over `q`, `k` and `v`, `(channels, taps)`, f32 as the three after it.
    pub conv: Tensor,
    /// `(v_heads,)`.
    pub dt_bias: Tensor,
    /// `-exp(A_log)`, `(v_heads,)`.
    pub a: Tensor,
    /// The output norm's weight, `(head_dim,)`.
    pub norm: Tensor,
    pub out: Linear,
    pub post_norm: Option<Tensor>,
    pub gate: Linear,
    pub up: Linear,
    pub down: Linear,
}

impl DeltaLayer {
    /// The bytes a call over `t` new positions makes at most, counted at f32, with the state it leaves.
    pub fn working_bytes(&self, t: usize) -> usize {
        let (hidden, _) = self.out.features();
        let (inter, _) = self.gate.features();
        let (keys, values) = (self.k_heads * self.head_dim, self.v_heads * self.head_dim);
        let elems = t.saturating_mul(2 * hidden + 4 * keys + 9 * values + 4 * self.v_heads + 3 * inter);
        elems.saturating_add(values * self.head_dim).saturating_mul(4)
    }

    /// A state before any token: zeros.
    fn start(&self) -> tensor::Result<DeltaState> {
        let (channels, taps) = self.conv.dims2()?;
        let device = self.conv.device();
        Ok(DeltaState {
            conv: Tensor::zeros((taps - 1, channels), DType::F32, &device)?,
            s: Tensor::zeros((self.v_heads, self.head_dim, self.head_dim), DType::F32, &device)?,
        })
    }

    /// The layer over `h (1, t, hidden)`, `state` moved on past its tokens (from zeros when there is none yet); the new
    /// hidden state. After a failed call the state is of no use.
    pub fn forward(&self, h: &Tensor, state: &mut Option<DeltaState>) -> Result<Tensor> {
        let operands = [("input", h)];
        let e = |err: tensor::Error| Error::op(OP, &operands, err);
        let (b, t, _hidden) = h.dims3().op(OP, &operands)?;
        if b != 1 {
            return Err(Error::op(OP, &operands, format!("{b} sequences: its state is of one")));
        }
        let (keys, values) = (self.k_heads * self.head_dim, self.v_heads * self.head_dim);
        let x = rms_norm(h, self.input_norm.as_ref(), self.eps)?;
        let rows = linear_many(&x, &[&self.qkv, &self.z, &self.beta, &self.alpha])?;
        let row = |i: usize, n: usize| rows[i].reshape((t, n))?.to_dtype(DType::F32)?.contiguous();
        let qkv = row(0, 2 * keys + values).map_err(e)?;
        let z = row(1, values).map_err(e)?;
        let beta_alpha = row(2, self.v_heads)
            .and_then(|beta| Tensor::cat(&[&beta, &row(3, self.v_heads)?], 1))
            .map_err(e)?;
        if state.is_none() {
            *state = Some(self.start().map_err(e)?);
        }
        let state = state.as_mut().unwrap_or_else(|| unreachable!());
        let qkv = causal_conv(OP, &qkv, &mut state.conv, &self.conv, 1, true)?;
        let qkv = self.each_with_its_keys(&qkv, t).map_err(e)?;
        let cfg = GatedDeltaNetConfig {
            k_heads: self.v_heads,
            v_heads: self.v_heads,
            head_dim: self.head_dim,
            eps: self.eps as f32,
            scale: 1.0 / (self.head_dim as f32).sqrt(),
            gate_silu: true,
        };
        let weights = RuleWeights {
            dt_bias: &self.dt_bias,
            a: &self.a,
            norm: &self.norm,
        };
        let o = delta_rule(OP, &qkv, &beta_alpha, &z, &weights, &mut state.s, cfg)?;
        let o = o
            .reshape((1, t, values))
            .and_then(|o| o.to_dtype(h.dtype()))
            .map_err(e)?;
        let a = self.out.forward_add(&o, h)?;
        mlp_add(
            &a,
            self.post_norm.as_ref(),
            self.eps,
            Activation::Silu,
            [&self.gate, &self.up, &self.down],
        )
    }

    /// `qkv` with the query and the key of each key head once for every value head that reads them.
    fn each_with_its_keys(&self, qkv: &Tensor, t: usize) -> tensor::Result<Tensor> {
        let (hk, d) = (self.k_heads, self.head_dim);
        let readers = self.v_heads / hk;
        if readers == 1 {
            return Ok(qkv.clone());
        }
        let qk = qkv
            .narrow(1, 0, 2 * hk * d)?
            .contiguous()?
            .reshape((t, 2 * hk, 1, d))?
            .broadcast_as((t, 2 * hk, readers, d))?
            .contiguous()?
            .reshape((t, 2 * hk * readers * d))?;
        Tensor::cat(&[&qk, &qkv.narrow(1, 2 * hk * d, self.v_heads * d)?], 1)
    }
}
