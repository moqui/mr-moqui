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

//! Qwen4's hyper-connections: the residual is `hc` parallel streams (`(T, hc, d)`, 4 of 2048 in Qwen4-35B-A3B) in place
//! of one, with no layer norm. Before each block a gated residual mixes the streams into the block's input; after it the
//! block's output is added back to every stream, each with its own weight.
//!
//! As llama.cpp's `build_hc_mix` and `build_hc_combine` (`src/models/qwen4exp.cpp`) and transformers'
//! `Qwen4MoeTextGatedResidual` compute it:
//! - `xn` is each stream RMS-normalized on its own and scaled by that stream's row of the norm weight (the GGUF folds
//!   transformers' `1 + w` into the weight);
//! - `lo = silu(down(xn) / hc)` at the low rank (256), `gate = up(lo)`;
//! - the mix is the mean over the streams of `xn * sigmoid(gate)`;
//! - the injection weights are `inject(xn)` (the GGUF stores `down` and `inject` as one matrix, the inject rows last),
//!   and the write-back is `residual + out * 2 * sigmoid(inject / hc)` per stream.
//!
//! The final mixer before the output head is the same mix with no injection.
//!
//! Qwen3.5's MoE has the ordinary residual, one stream with a norm before each block ([`Before::Norm`]).

use crate::error::{Error, OpContext, Result};
use crate::ops::linear::Linear;
use crate::tensor::{Tensor, D};

use super::{fused, on_candle};

const OP: &str = "qwen4.hyper";

/// One gated residual: the weights of a mix before a block (or before the output head).
#[derive(Debug, Clone)]
pub struct HyperConnection {
    /// Each stream's norm weight, `(hc, d)`.
    pub norm: Tensor,
    /// The down projection, `(low_rank, hc * d)`, with the `hc` inject rows after it when this mix feeds a block.
    pub down_inject: Linear,
    /// The up projection, `(hc * d, low_rank)`.
    pub up: Linear,
    /// The low rank (256): the rows of `down_inject` before the inject rows.
    pub low_rank: usize,
    pub eps: f64,
}

/// A mix's result: the block's input and, for a block, the weights its output is added back with.
#[derive(Debug)]
pub struct Mix {
    /// `(T, d)`.
    pub mixed: Tensor,
    /// `(T, hc)`, before it is taken over hc and through the `2 * sigmoid`; `None` for the final mixer.
    pub inject: Option<Tensor>,
}

/// What gives a block (or the output head) its input from the residual `(T, streams, d)`.
#[derive(Debug, Clone)]
pub enum Before {
    Hyper(HyperConnection),
    /// The residual's one stream, RMS-normalized; a block's output is added to it as it is. The weight is `(1, d)`.
    Norm {
        weight: Tensor,
        eps: f64,
    },
}

impl Before {
    /// The residual `x` as the block's input.
    pub fn mix(&self, x: &Tensor) -> Result<Mix> {
        match self {
            Before::Hyper(hyper) => hyper.mix(x),
            Before::Norm { weight, eps } => {
                let xn = streams_norm(x, weight, *eps)?;
                let mixed = xn.squeeze(1).op(OP, &[("xn", &xn)])?;
                Ok(Mix { mixed, inject: None })
            }
        }
    }

    /// The residual with the block's output `out` `(T, d)` added, `mix` being what [`Self::mix`] gave it.
    pub fn add(&self, residual: &Tensor, out: &Tensor, mix: &Mix) -> Result<Tensor> {
        match (self, &mix.inject) {
            (Before::Hyper(_), Some(inject)) => combine(residual, out, inject),
            (Before::Hyper(_), None) => Err(Error::op(OP, &[("out", out)], "the mix has no injection weights")),
            (Before::Norm { .. }, _) => {
                (|| residual + out.unsqueeze(1)?)().op(OP, &[("residual", residual), ("out", out)])
            }
        }
    }
}

impl HyperConnection {
    /// The streams `x`, `(T, hc, d)`, mixed into one.
    pub fn mix(&self, x: &Tensor) -> Result<Mix> {
        let (t, hc, d) = x.dims3().op(OP, &[("x", x)])?;
        let xn = streams_norm(x, &self.norm, self.eps)?;
        let flat = xn.reshape((t, hc * d)).op(OP, &[("xn", &xn)])?;
        // Both the low rank and the inject weights are taken over hc: the first in silu(x / hc) here, the second by
        // combine.
        let lo_inject = self.down_inject.forward(&flat)?;
        let lo = fused(
            OP,
            &[("down", &lo_inject)],
            candle_nn::fused::silu_scaled_prefix(&on_candle(OP, &lo_inject)?, self.low_rank, 1.0 / hc as f32),
        )?;
        let inject = match lo_inject.dim(D::Minus1).op(OP, &[("down", &lo_inject)])? - self.low_rank {
            0 => None,
            n => Some(
                lo_inject
                    .narrow(D::Minus1, self.low_rank, n)
                    .op(OP, &[("down", &lo_inject)])?,
            ),
        };
        let gate = self.up.forward(&lo)?;
        let operands = [("xn", &xn), ("gate", &gate)];
        let mixed = fused(
            OP,
            &operands,
            candle_nn::hyper_connection::hc_mix(&on_candle(OP, &xn)?, &on_candle(OP, &gate)?),
        )?;
        Ok(Mix { mixed, inject })
    }
}

/// `residual + out * 2 * sigmoid(inject / hc)`: a block's output `(T, d)` added to each stream of `residual`
/// `(T, hc, d)` with that stream's weight from `inject` `(T, hc)`, the mix's raw inject rows.
pub fn combine(residual: &Tensor, out: &Tensor, inject: &Tensor) -> Result<Tensor> {
    let operands = [("residual", residual), ("out", out), ("inject", inject)];
    let (_, hc, _) = residual.dims3().op(OP, &operands)?;
    let (r, o, i) = (on_candle(OP, residual)?, on_candle(OP, out)?, on_candle(OP, inject)?);
    fused(
        OP,
        &operands,
        candle_nn::hyper_connection::hc_combine(&r, &o, &i, 1.0 / hc as f32),
    )
}

/// Each stream of `x` `(T, hc, d)` RMS-normalized on its own and scaled by its row of `w` `(hc, d)`.
pub fn streams_norm(x: &Tensor, w: &Tensor, eps: f64) -> Result<Tensor> {
    let operands = [("x", x), ("weight", w)];
    let (xc, wc) = (on_candle(OP, x)?, on_candle(OP, w)?);
    fused(
        OP,
        &operands,
        candle_nn::hyper_connection::hc_norm(&xc, &wc, eps as f32),
    )
}

#[cfg(test)]
#[path = "hyper_tests.rs"]
mod tests;
