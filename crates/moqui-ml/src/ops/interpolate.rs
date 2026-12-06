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

//! `F.interpolate` (plans/Machine-Learning.md §2.1.2) over `(n, c, *spatial)`: `nearest` with PyTorch's source index
//! (`floor(i * scale)`, the scale `1 / scale_factor` when one is given and `in / out` otherwise), and `linear`,
//! `bilinear` and `trilinear` as one separable linear pass per spatial dim, with or without `align_corners`. Each pass is
//! an `index_select` and weights worked out here, so any number of spatial dims works the same way.

use candle_core::{DType, Tensor};

use crate::error::{Error, OpContext, Result};

const OP: &str = "interpolate";

/// The interpolation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterpolateMode {
    Nearest,
    /// `linear`, `bilinear` and `trilinear`: linear along each spatial dim.
    Linear,
}

impl InterpolateMode {
    pub fn parse(mode: &str) -> Result<Self> {
        match mode {
            "nearest" => Ok(InterpolateMode::Nearest),
            "linear" | "bilinear" | "trilinear" => Ok(InterpolateMode::Linear),
            _ => Err(Error::invalid(
                OP,
                format!("unknown mode '{mode}': nearest, linear, bilinear or trilinear"),
            )),
        }
    }
}

/// `F.interpolate(x, size, scale_factor, mode, align_corners)`: `size` is the output's spatial size, and `scales` the
/// scale factors when the caller gave them (they set the source positions, as PyTorch uses them).
pub fn interpolate(
    x: &Tensor,
    size: &[usize],
    scales: Option<&[f64]>,
    mode: InterpolateMode,
    align_corners: bool,
) -> Result<Tensor> {
    let operands = [("input", x)];
    let spatial = x.rank().saturating_sub(2);
    if spatial == 0 || size.len() != spatial {
        return Err(Error::op(
            OP,
            &operands,
            format!("the input must be (n, c, *spatial) and size must name each of its {spatial} spatial dims"),
        ));
    }
    let mut t = x.clone();
    for (i, &out) in size.iter().enumerate() {
        let dim = 2 + i;
        let input = t.dim(dim).op(OP, &operands)?;
        if input == 0 || out == 0 {
            return Err(Error::op(
                OP,
                &operands,
                format!("spatial dim {i} has {input} positions in and {out} out: both must be above 0"),
            ));
        }
        if out == input && scales.is_none() {
            continue;
        }
        let scale = match scales {
            Some(s) if !align_corners => 1.0 / s[i],
            _ => input as f64 / out as f64,
        };
        t = match mode {
            InterpolateMode::Nearest => {
                let idx: Vec<u32> = (0..out)
                    .map(|j| ((j as f64 * scale).floor() as usize).min(input - 1) as u32)
                    .collect();
                let idx = Tensor::from_vec(idx, out, t.device()).op(OP, &operands)?;
                t.index_select(&idx, dim).op(OP, &operands)?
            }
            InterpolateMode::Linear => linear(&t, dim, input, out, scale, align_corners).op(OP, &operands)?,
        };
    }
    Ok(t)
}

fn linear(
    t: &Tensor,
    dim: usize,
    input: usize,
    out: usize,
    scale: f64,
    align_corners: bool,
) -> candle_core::Result<Tensor> {
    let mut i0 = Vec::with_capacity(out);
    let mut i1 = Vec::with_capacity(out);
    let mut w0 = Vec::with_capacity(out);
    let mut w1 = Vec::with_capacity(out);
    for j in 0..out {
        let src = if align_corners {
            if out > 1 {
                j as f64 * (input as f64 - 1.0) / (out as f64 - 1.0)
            } else {
                0.0
            }
        } else {
            ((j as f64 + 0.5) * scale - 0.5).max(0.0)
        };
        let lo = (src.floor() as usize).min(input - 1);
        let hi = (lo + 1).min(input - 1);
        let frac = (src - lo as f64).clamp(0.0, 1.0);
        i0.push(lo as u32);
        i1.push(hi as u32);
        w0.push((1.0 - frac) as f32);
        w1.push(frac as f32);
    }
    let device = t.device();
    let mut wshape = vec![1usize; t.rank()];
    wshape[dim] = out;
    let compute = match t.dtype() {
        DType::F64 => DType::F64,
        _ => DType::F32,
    };
    let x = t.to_dtype(compute)?;
    let a = x.index_select(&Tensor::from_vec(i0, out, device)?, dim)?;
    let b = x.index_select(&Tensor::from_vec(i1, out, device)?, dim)?;
    let w0 = Tensor::from_vec(w0, wshape.clone(), device)?.to_dtype(compute)?;
    let w1 = Tensor::from_vec(w1, wshape, device)?.to_dtype(compute)?;
    a.broadcast_mul(&w0)?.add(&b.broadcast_mul(&w1)?)?.to_dtype(t.dtype())
}
