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

//! `F.pad` (plans/Machine-Learning.md §2.1.2): constant (any value, and negative pads that crop), reflect, replicate
//! and circular, each over as many trailing dims as the pads name. candle pads with zeros or the edge only; the other
//! modes are one `index_select` per dim with the source indices worked out here.

use crate::tensor::{self, Tensor};

use crate::error::{Error, OpContext, Result};

const OP: &str = "pad";

/// How `pad` fills.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PadKind {
    Constant(f64),
    Reflect,
    Replicate,
    Circular,
}

impl PadKind {
    /// PyTorch's mode names; `value` is the constant mode's.
    pub fn parse(mode: &str, value: f64) -> Result<Self> {
        match mode {
            "constant" => Ok(PadKind::Constant(value)),
            "reflect" => Ok(PadKind::Reflect),
            "replicate" => Ok(PadKind::Replicate),
            "circular" => Ok(PadKind::Circular),
            _ => Err(Error::invalid(
                OP,
                format!("unknown mode '{mode}': constant, reflect, replicate or circular"),
            )),
        }
    }
}

/// `F.pad(x, pad, mode, value)`: `pads` is `(left, right)` for the last dim, then for the one before, and so on.
pub fn pad(x: &Tensor, pads: &[i64], kind: PadKind) -> Result<Tensor> {
    let operands = [("input", x)];
    let fail = |m: String| Error::op(OP, &operands, m);
    if !pads.len().is_multiple_of(2) || pads.len() / 2 > x.rank() {
        return Err(fail(format!(
            "{} pad values: give a (left, right) pair for each of at most {} trailing dims",
            pads.len(),
            x.rank()
        )));
    }
    let mut t = x.clone();
    for (i, pair) in pads.chunks(2).enumerate() {
        let dim = x.rank() - 1 - i;
        let (left, right) = (pair[0], pair[1]);
        if left == 0 && right == 0 {
            continue;
        }
        let size = t.dim(dim).op(OP, &operands)? as i64;
        t = match kind {
            PadKind::Constant(value) => constant(&t, dim, left, right, value).op(OP, &operands)?,
            _ => {
                if left < 0 || right < 0 {
                    return Err(fail("negative pads are for the constant mode only".to_string()));
                }
                if kind == PadKind::Reflect && (left >= size || right >= size) {
                    return Err(fail(format!(
                        "reflect pads ({left}, {right}) must be less than the dim's size {size}"
                    )));
                }
                if size == 0 {
                    return Err(fail(format!("dim {dim} is empty")));
                }
                let idx: Vec<u32> = (-left..size + right).map(|j| source(j, size, kind) as u32).collect();
                let n = idx.len();
                let idx = Tensor::from_vec(idx, n, &t.device()).op(OP, &operands)?;
                t.index_select(&idx, dim).op(OP, &operands)?
            }
        };
    }
    Ok(t)
}

/// The source index of padded position `j` (`-left..size + right`).
fn source(j: i64, size: i64, kind: PadKind) -> i64 {
    match kind {
        PadKind::Reflect => {
            let period = 2 * (size - 1);
            if period == 0 {
                return 0;
            }
            let m = j.rem_euclid(period);
            if m < size {
                m
            } else {
                period - m
            }
        }
        PadKind::Replicate => j.clamp(0, size - 1),
        PadKind::Circular => j.rem_euclid(size),
        PadKind::Constant(_) => j,
    }
}

fn constant(t: &Tensor, dim: usize, left: i64, right: i64, value: f64) -> tensor::Result<Tensor> {
    let mut t = t.clone();
    // crop first
    if left < 0 {
        let size = t.dim(dim)?;
        t = t.narrow(dim, (-left) as usize, size.saturating_sub((-left) as usize))?;
    }
    if right < 0 {
        let size = t.dim(dim)?;
        t = t.narrow(dim, 0, size.saturating_sub((-right) as usize))?;
    }
    let block = |n: i64| -> tensor::Result<Tensor> {
        let mut dims = t.dims().to_vec();
        dims[dim] = n as usize;
        if value == 0.0 {
            return Tensor::zeros(dims, t.dtype(), &t.device());
        }
        // made on the engine's CPU: Metal and some Vulkan GPUs neither fill nor convert f64
        Tensor::full(value, dims, &t.device().host())?
            .to_dtype(t.dtype())?
            .to_device(&t.device())
    };
    let mut parts = Vec::with_capacity(3);
    if left > 0 {
        parts.push(block(left)?);
    }
    parts.push(t.clone());
    if right > 0 {
        parts.push(block(right)?);
    }
    if parts.len() == 1 {
        return Ok(t);
    }
    Tensor::cat(&parts, dim)
}

#[cfg(test)]
#[path = "pad_tests.rs"]
mod tests;
