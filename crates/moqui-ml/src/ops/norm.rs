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

//! The norms (plans/archive/Machine-Learning.md §2.1.1; §2.1.2, `F.rms_norm`, `F.layer_norm`, `F.group_norm`):
//! PyTorch's meaning over the last dim (RMS and layer norm) or over groups of channels (group norm), each computed in
//! f32 for half precision inputs and given back in the input's dtype. RMS and layer norm run on candle-nn's fused
//! kernels.

use crate::tensor::{self, Tensor, D};

use super::upcast;
use crate::error::{Error, OpContext, Result};

/// `F.rms_norm(x, (d,), weight, eps)`: `x / sqrt(mean(x^2) + eps) * weight` over the last dim.
pub fn rms_norm(x: &Tensor, weight: Option<&Tensor>, eps: f64) -> Result<Tensor> {
    let mut operands = vec![("input", x)];
    if let Some(w) = weight {
        operands.push(("weight", w));
    }
    let d = x.dim(D::Minus1).op("rms_norm", &operands)?;
    check_affine("rms_norm", weight, d, &operands)?;
    let compute = || -> tensor::Result<Tensor> {
        let xf = x.to_dtype(super::compute_dtype(x.dtype()))?.contiguous()?;
        let w = match weight {
            Some(w) => w.to_dtype(xf.dtype())?,
            None => Tensor::ones(d, xf.dtype(), &x.device())?,
        };
        tensor::nn::rms_norm(&xf, &w, eps as f32)?.to_dtype(x.dtype())
    };
    compute().op("rms_norm", &operands)
}

/// `F.layer_norm(x, (d,), weight, bias, eps)`: `(x - mean) / sqrt(var + eps) * weight + bias` over the last dim, with
/// the biased variance.
pub fn layer_norm(x: &Tensor, weight: Option<&Tensor>, bias: Option<&Tensor>, eps: f64) -> Result<Tensor> {
    let mut operands = vec![("input", x)];
    if let Some(w) = weight {
        operands.push(("weight", w));
    }
    if let Some(b) = bias {
        operands.push(("bias", b));
    }
    let d = x.dim(D::Minus1).op("layer_norm", &operands)?;
    check_affine("layer_norm", weight, d, &operands)?;
    check_affine("layer_norm", bias, d, &operands)?;
    let compute = || -> tensor::Result<Tensor> {
        let xf = x.to_dtype(super::compute_dtype(x.dtype()))?.contiguous()?;
        let w = match weight {
            Some(w) => w.to_dtype(xf.dtype())?,
            None => Tensor::ones(d, xf.dtype(), &x.device())?,
        };
        let b = match bias {
            Some(b) => b.to_dtype(xf.dtype())?,
            None => Tensor::zeros(d, xf.dtype(), &x.device())?,
        };
        tensor::nn::layer_norm(&xf, &w, &b, eps as f32)?.to_dtype(x.dtype())
    };
    compute().op("layer_norm", &operands)
}

/// `F.group_norm(x, groups, weight, bias, eps)`: `x (n, c, *)` normalized over each group of `c / groups` channels and
/// all the positions, then `weight` and `bias` per channel.
pub fn group_norm(
    x: &Tensor,
    groups: usize,
    weight: Option<&Tensor>,
    bias: Option<&Tensor>,
    eps: f64,
) -> Result<Tensor> {
    let mut operands = vec![("input", x)];
    if let Some(w) = weight {
        operands.push(("weight", w));
    }
    if let Some(b) = bias {
        operands.push(("bias", b));
    }
    let dims = x.dims().to_vec();
    let [n, c, ..] = dims[..] else {
        return Err(Error::op("group_norm", &operands, "input must be (n, c, *)"));
    };
    if groups == 0 || c % groups != 0 {
        return Err(Error::op(
            "group_norm",
            &operands,
            format!("{c} channels do not split into {groups} groups"),
        ));
    }
    check_affine("group_norm", weight, c, &operands)?;
    check_affine("group_norm", bias, c, &operands)?;
    let xf = upcast("group_norm", x)?;
    let compute = || -> tensor::Result<Tensor> {
        if let (Some(w), Some(b)) = (weight, bias) {
            if let Some(out) = group_norm_fused(&xf, groups, w, b, eps)? {
                return out.to_dtype(x.dtype());
            }
        }
        let g = xf.contiguous()?.reshape((n, groups, ()))?;
        let count = g.dim(2)? as f64;
        let mean = (g.sum_keepdim(2)? / count)?;
        let centered = g.broadcast_sub(&mean)?;
        let var = (centered.sqr()?.sum_keepdim(2)? / count)?;
        let normed = centered
            .broadcast_div(&(var + eps)?.sqrt()?)?
            .reshape(dims.as_slice())?;
        // weight and bias as (1, c, 1, ..) to broadcast over the positions.
        let mut affine_shape = vec![1usize; dims.len()];
        affine_shape[1] = c;
        let mut out = normed;
        if let Some(w) = weight {
            out = out.broadcast_mul(&w.to_dtype(xf.dtype())?.reshape(affine_shape.as_slice())?)?;
        }
        if let Some(b) = bias {
            out = out.broadcast_add(&b.to_dtype(xf.dtype())?.reshape(affine_shape.as_slice())?)?;
        }
        out.to_dtype(x.dtype())
    };
    compute().op("group_norm", &operands)
}

/// The group norm in candle's fused launches, on CUDA in f32; None elsewhere.
fn group_norm_fused(x: &Tensor, groups: usize, w: &Tensor, b: &Tensor, eps: f64) -> tensor::Result<Option<Tensor>> {
    let (w, b) = (w.to_dtype(x.dtype())?, b.to_dtype(x.dtype())?);
    let (Some(x), Some(w), Some(b)) = (x.as_candle(), w.as_candle(), b.as_candle()) else {
        return Ok(None);
    };
    let out = candle_nn::fused::group_norm(x, groups, w, b, eps).map_err(tensor::Error::from)?;
    out.map(Tensor::from_candle).transpose()
}

fn check_affine(op: &str, t: Option<&Tensor>, size: usize, operands: &[(&str, &Tensor)]) -> Result<()> {
    match t {
        Some(t) if t.dims() != [size] => Err(Error::op(
            op,
            operands,
            format!("weight and bias must be ({size},), got {:?}", t.dims()),
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "norm_tests.rs"]
mod tests;
