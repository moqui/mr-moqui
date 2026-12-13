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

//! Batch norm at inference and weight norm folded into a weight (plans/archive/Machine-Learning.md §2.1.2):
//! `F.batch_norm` with the running statistics (FastConformer's convolution module), and `torch.nn.utils.weight_norm`'s
//! `g * v / ||v||`, computed once when a module is made from `weight_g` and `weight_v` (audio codecs).

use crate::tensor::{DType, Tensor};

use super::upcast;
use crate::error::{Error, OpContext, Result};

/// `F.batch_norm(x, running_mean, running_var, weight, bias, training=False, eps=eps)`: `x (n, c, *)` normalized per
/// channel by the running statistics, then `weight` and `bias` per channel.
pub fn batch_norm(
    x: &Tensor,
    mean: &Tensor,
    var: &Tensor,
    weight: Option<&Tensor>,
    bias: Option<&Tensor>,
    eps: f64,
) -> Result<Tensor> {
    const OP: &str = "batch_norm";
    let mut operands = vec![("input", x), ("running_mean", mean), ("running_var", var)];
    if let Some(w) = weight {
        operands.push(("weight", w));
    }
    if let Some(b) = bias {
        operands.push(("bias", b));
    }
    if x.rank() < 2 {
        return Err(Error::op(OP, &operands, "the input must be (n, c, *)"));
    }
    let c = x.dims()[1];
    let mut shape = vec![1usize; x.rank()];
    shape[1] = c;
    let per_channel = |t: &Tensor| -> Result<Tensor> {
        if t.elem_count() != c {
            return Err(Error::op(
                OP,
                &operands,
                format!("a per-channel tensor must have {c} values"),
            ));
        }
        upcast(OP, t)?.reshape(shape.clone()).op(OP, &operands)
    };
    let xf = upcast(OP, x)?;
    let inv = per_channel(var)?
        .affine(1.0, eps)
        .and_then(|v| v.sqrt())
        .and_then(|v| v.recip())
        .op(OP, &operands)?;
    let mut y = xf
        .broadcast_sub(&per_channel(mean)?)
        .and_then(|y| y.broadcast_mul(&inv))
        .op(OP, &operands)?;
    if let Some(w) = weight {
        y = y.broadcast_mul(&per_channel(w)?).op(OP, &operands)?;
    }
    if let Some(b) = bias {
        y = y.broadcast_add(&per_channel(b)?).op(OP, &operands)?;
    }
    y.to_dtype(x.dtype()).op(OP, &operands)
}

/// `torch.nn.utils.weight_norm`'s weight: `g * v / ||v||`, the norm over every dim but `dim` (0 by default, the output
/// channels of a convolution; a transposed convolution's weight is normalized over its dim 0 too). `g` holds one value
/// per index of `dim`, in any shape that has as many.
pub fn weight_norm(g: &Tensor, v: &Tensor, dim: usize) -> Result<Tensor> {
    const OP: &str = "weight_norm";
    let operands = [("weight_g", g), ("weight_v", v)];
    if dim >= v.rank() {
        return Err(Error::op(OP, &operands, format!("dim {dim} is out of range")));
    }
    let n = v.dims()[dim];
    if g.elem_count() != n {
        return Err(Error::op(
            OP,
            &operands,
            format!("weight_g must have {n} values, one per index of dim {dim}"),
        ));
    }
    let vf = v.to_dtype(DType::F32).op(OP, &operands)?;
    let mut norm = vf.sqr().op(OP, &operands)?;
    for d in (0..v.rank()).rev() {
        if d != dim {
            norm = norm.sum_keepdim(d).op(OP, &operands)?;
        }
    }
    let norm = norm.sqrt().op(OP, &operands)?;
    let mut gshape = vec![1usize; v.rank()];
    gshape[dim] = n;
    let gf = g
        .to_dtype(DType::F32)
        .and_then(|g| g.reshape(gshape))
        .op(OP, &operands)?;
    vf.broadcast_mul(&gf.broadcast_div(&norm).op(OP, &operands)?)
        .and_then(|w| w.to_dtype(v.dtype()))
        .op(OP, &operands)
}
