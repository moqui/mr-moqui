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

//! Softmax and log-softmax along a dim (plans/archive/Machine-Learning.md §2.1.1): stable (the max is taken off first),
//! in f32 for half precision inputs and given back in the input's dtype, as `torch.softmax` does. The last dim of a
//! contiguous tensor goes through candle-nn's fused kernel.

use crate::tensor::{self, Tensor};

use super::upcast;
use crate::error::{Error, OpContext, Result};

/// `torch.softmax(x, dim)`; `dim` may be negative.
pub fn softmax(x: &Tensor, dim: isize) -> Result<Tensor> {
    let operands = [("input", x)];
    let d = dim_index("softmax", x, dim)?;
    let xf = upcast("softmax", x)?;
    let out = if d + 1 == x.rank() {
        tensor::nn::softmax_last_dim(&xf.contiguous().op("softmax", &operands)?)
    } else {
        tensor::nn::softmax(&xf, d)
    };
    out.and_then(|t| t.to_dtype(x.dtype())).op("softmax", &operands)
}

/// `torch.log_softmax(x, dim)`: `x - max - log(sum(exp(x - max)))`.
pub fn log_softmax(x: &Tensor, dim: isize) -> Result<Tensor> {
    let d = dim_index("log_softmax", x, dim)?;
    let xf = upcast("log_softmax", x)?;
    tensor::nn::log_softmax(&xf, d)
        .and_then(|t| t.to_dtype(x.dtype()))
        .op("log_softmax", &[("input", x)])
}

/// A PyTorch dim (negative counts from the end) as an index, checked against the tensor's rank.
pub(crate) fn dim_index(op: &str, x: &Tensor, dim: isize) -> Result<usize> {
    let rank = x.rank() as isize;
    let d = if dim < 0 { rank + dim } else { dim };
    if d < 0 || d >= rank {
        return Err(Error::op(
            op,
            &[("input", x)],
            format!("dim {dim} is out of range for rank {rank}"),
        ));
    }
    Ok(d as usize)
}

#[cfg(test)]
#[path = "softmax_tests.rs"]
mod tests;
