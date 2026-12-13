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

//! `F.conv1d` (plans/archive/Machine-Learning.md §2.1.1, §2.1.3 "When a script is too slow"): the vocoders of the
//! speech codecs (Qwen3-TTS's 12 Hz tokenizer, ml/lib/codec) run long 1-d convolutions at 24 kHz, where candle's CPU
//! im2col (an element loop building `(length, in * k)`, then a matrix multiply and a transpose) costs several times the
//! multiply itself, and a depthwise convolution (`groups` = channels, ConvNeXt's) is one candle convolution, and on a
//! GPU one dispatch, per channel. Both forms below are candle operations, so they run on every device.
//!
//! - **Dense, stride 1**: the `k` shifted views of the padded input are stacked as `(b, in, k, length)` (row copies) and
//!   multiplied once by the weight `(out, in, k)` read as `(out, in * k)`: no copy of the weight and no transpose of
//!   the output. Long inputs go in column blocks of at most [`BLOCK_ELEMS`] stacked elements (batch included), each
//!   written into the one output as it is made, so the transient buffer stays bounded.
//! - **Depthwise** (`groups` = in = out, one input channel per group): the sum over taps of a shifted view times the
//!   tap's weight per channel.
//! - Anything else (a stride, other groupings, half precision) is candle's own `conv1d`, and on Burn every convolution
//!   is Burn's own (its kernels, not these row copies, which are for candle's CPU).
//!
//! The bias is the caller's, as for candle's.

use crate::tensor::{self, DType, Tensor};

use crate::error::{Error, OpContext, Result};

const OP: &str = "conv1d";

/// The most elements the stacked input of one block holds (32 MiB of f32).
pub const BLOCK_ELEMS: usize = 8 * 1024 * 1024;

/// A 1-d convolution of `x (b, in, length)` by `w (out, in / groups, k)`: PyTorch's `conv1d` without the bias.
pub fn conv1d(x: &Tensor, w: &Tensor, padding: usize, stride: usize, dilation: usize, groups: usize) -> Result<Tensor> {
    conv1d_blocked(x, w, padding, stride, dilation, groups, BLOCK_ELEMS)
}

/// [`conv1d`] with the block size given (tests).
pub fn conv1d_blocked(
    x: &Tensor,
    w: &Tensor,
    padding: usize,
    stride: usize,
    dilation: usize,
    groups: usize,
    block: usize,
) -> Result<Tensor> {
    let operands = [("input", x), ("weight", w)];
    let candle = || x.conv1d(w, padding, stride, dilation, groups).op(OP, &operands);
    let plain = x.as_candle().is_some()
        && matches!(x.dtype(), DType::F32 | DType::F64)
        && w.dtype() == x.dtype()
        && x.rank() == 3
        && w.rank() == 3
        && stride == 1
        && dilation >= 1;
    if !plain {
        return candle();
    }
    let (_, c_in, length) = x.dims3().op(OP, &operands)?;
    let (c_out, c_in_k, k) = w.dims3().op(OP, &operands)?;
    let span = dilation * (k.max(1) - 1) + 1;
    if length + 2 * padding < span {
        return Err(Error::op(
            OP,
            &operands,
            format!(
                "the kernel spans {span} positions, more than the padded input's {}",
                length + 2 * padding
            ),
        ));
    }
    let dense = groups == 1 && c_in_k == c_in;
    let depthwise = groups == c_in && c_out == c_in && c_in_k == 1;
    if !dense && !depthwise {
        return candle();
    }
    let xp = if padding > 0 {
        x.pad_with_zeros(2, padding, padding).op(OP, &operands)?
    } else {
        x.clone()
    };
    let l_out = length + 2 * padding - span + 1;
    if depthwise {
        return depthwise_taps(&xp, w, dilation, l_out).op(OP, &operands);
    }
    let w2 = w
        .contiguous()
        .and_then(|w| w.reshape((c_out, c_in * k)))
        .op(OP, &operands)?;
    let batch = xp.dim(0).op(OP, &operands)?;
    let cols = (block / (batch * c_in * k).max(1)).max(1);
    // (b, out, n) for the columns [t0, t0 + n)
    let columns = |t0: usize, n: usize| -> tensor::Result<Tensor> {
        let views = (0..k)
            .map(|j| xp.narrow(2, t0 + j * dilation, n))
            .collect::<tensor::Result<Vec<_>>>()?;
        // (b, in, k, n): row (i, j) is input channel i shifted by tap j, as the weight's (in, k) order
        let stacked = Tensor::stack(&views, 2)?.reshape((batch, c_in * k, n))?;
        w2.broadcast_matmul(&stacked)
    };
    if cols >= l_out {
        return columns(0, l_out).op(OP, &operands);
    }
    // each block written into the one output as it is made: the blocks are never all held at once
    let mut out = Tensor::zeros((batch, c_out, l_out), x.dtype(), &x.device()).op(OP, &operands)?;
    let mut t0 = 0;
    while t0 < l_out {
        let n = cols.min(l_out - t0);
        out = columns(t0, n)
            .and_then(|part| out.slice_assign(&part, 2, t0))
            .op(OP, &operands)?;
        t0 += n;
    }
    Ok(out)
}

/// `sum_j x[:, :, j * dilation ..][.. l_out] * w[:, 0, j]`.
fn depthwise_taps(xp: &Tensor, w: &Tensor, dilation: usize, l_out: usize) -> tensor::Result<Tensor> {
    let (c, _, k) = w.dims3()?;
    let mut y: Option<Tensor> = None;
    for j in 0..k {
        let tap = w.narrow(2, j, 1)?.reshape((1, c, 1))?;
        let term = xp.narrow(2, j * dilation, l_out)?.broadcast_mul(&tap)?;
        y = Some(match y {
            None => term,
            Some(acc) => (acc + term)?,
        });
    }
    match y {
        Some(y) => Ok(y),
        None => xp.narrow(2, 0, l_out)?.zeros_like(),
    }
}

#[cfg(test)]
#[path = "conv_tests.rs"]
mod tests;
