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

//! SnakeBeta (plans/archive/Machine-Learning.md §2.1.1; §2.1.2, `F.snake_beta`): the periodic activation of
//! BigVGAN-style vocoders, Qwen3-TTS's 12 Hz speech tokenizer among them (ml/lib/codec), `x + sin(x * alpha)^2 / (beta
//! + eps)` with a learnt `alpha` and `beta` per channel (dim 1), by default kept as logarithms (`exp` taken here, as
//! the reference's
//! `alpha_logscale`). A vocoder applies it 29 times a frame at up to 24 kHz, so it is one pass here where the composed
//! form is five tensor operations and four temporaries.
//!
//! - f32 on the CPU is one loop over each channel's row (rows in parallel when the tensor is large).
//! - Other dtypes and devices compose candle's operations, in f32 for half precision.

use candle_core::{CpuStorage, CustomOp1, Layout, Shape};
use rayon::prelude::*;

use super::upcast;
use crate::error::{Error, OpContext, Result};
use crate::tensor::{self, DType, Tensor};

const OP: &str = "snake_beta";

/// Below this many elements the loop runs on the calling thread.
const PARALLEL_ELEMS: usize = 1 << 15;

/// The options of [`snake_beta`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnakeOptions {
    /// `alpha` and `beta` are logarithms (the default, as the checkpoints keep them).
    pub logscale: bool,
    /// Added to `beta` before dividing (1e-9).
    pub eps: f64,
}

impl Default for SnakeOptions {
    fn default() -> Self {
        SnakeOptions {
            logscale: true,
            eps: 1e-9,
        }
    }
}

/// `x + sin(x * a)^2 / (b + eps)` for `x (n, c, ...)` and `alpha`, `beta` `(c,)`, where `a`, `b` are `exp(alpha)`,
/// `exp(beta)` (logscale) or `alpha`, `beta`.
pub fn snake_beta(x: &Tensor, alpha: &Tensor, beta: &Tensor, opts: &SnakeOptions) -> Result<Tensor> {
    let operands = [("input", x), ("alpha", alpha), ("beta", beta)];
    let fail = |m: String| Error::op(OP, &operands, m);
    if x.rank() < 2 {
        return Err(fail("the input must be (n, channels, ...)".to_string()));
    }
    let c = x.dim(1).op(OP, &operands)?;
    if alpha.elem_count() != c || beta.elem_count() != c {
        return Err(fail(format!("alpha and beta must have {c} elements, one per channel")));
    }
    let scale = |p: &Tensor| -> tensor::Result<Tensor> {
        let p = p.flatten_all()?.to_dtype(DType::F32)?;
        if opts.logscale {
            p.exp()
        } else {
            Ok(p)
        }
    };
    let a = scale(alpha).op(OP, &operands)?;
    let inv_b = scale(beta)
        .and_then(|b| b.affine(1.0, opts.eps))
        .and_then(|b| b.recip())
        .op(OP, &operands)?;
    // the candle escape: f32 on the CPU is a CustomOp1 over candle's storage
    if let Some(xc) = x.as_candle().filter(|c| c.device().is_cpu() && x.dtype() == DType::F32) {
        let op = Snake {
            alpha: a.to_vec1().op(OP, &operands)?,
            inv_beta: inv_b.to_vec1().op(OP, &operands)?,
        };
        let out = xc
            .contiguous()
            .and_then(|x| x.apply_op1_no_bwd(&op))
            .op(OP, &operands)?;
        return Tensor::from_candle(out).op(OP, &operands);
    }
    let work = upcast(OP, x)?;
    let mut shape = vec![1usize; x.rank()];
    shape[1] = c;
    let compose = || -> tensor::Result<Tensor> {
        let a = a
            .to_device(&x.device())?
            .to_dtype(work.dtype())?
            .reshape(shape.as_slice())?;
        let inv_b = inv_b
            .to_device(&x.device())?
            .to_dtype(work.dtype())?
            .reshape(shape.as_slice())?;
        let s = work.broadcast_mul(&a)?.sin()?;
        work.add(&s.sqr()?.broadcast_mul(&inv_b)?)?.to_dtype(x.dtype())
    };
    compose().op(OP, &operands)
}

/// The CPU loop: f32, contiguous, `alpha` and `inv_beta` per channel.
struct Snake {
    alpha: Vec<f32>,
    inv_beta: Vec<f32>,
}

impl CustomOp1 for Snake {
    fn name(&self) -> &'static str {
        OP
    }

    fn cpu_fwd(&self, storage: &CpuStorage, layout: &Layout) -> candle_core::Result<(CpuStorage, Shape)> {
        let CpuStorage::F32(data) = storage else {
            candle_core::bail!("{OP}: expected f32")
        };
        let Some((start, end)) = layout.contiguous_offsets() else {
            candle_core::bail!("{OP}: expected a contiguous input")
        };
        let x = &data[start..end];
        let dims = layout.dims();
        let c = self.alpha.len();
        let row = dims[2..].iter().product::<usize>().max(1);
        let mut out = vec![0f32; x.len()];
        let apply = |(i, (o, xs)): (usize, (&mut [f32], &[f32]))| {
            let ch = i % c;
            let (a, ib) = (self.alpha[ch], self.inv_beta[ch]);
            for (o, &v) in o.iter_mut().zip(xs) {
                let s = (v * a).sin();
                *o = v + ib * s * s;
            }
        };
        if x.len() >= PARALLEL_ELEMS {
            out.par_chunks_mut(row)
                .zip(x.par_chunks(row))
                .enumerate()
                .for_each(apply);
        } else {
            out.chunks_mut(row).zip(x.chunks(row)).enumerate().for_each(apply);
        }
        Ok((CpuStorage::F32(out), Shape::from_dims(dims)))
    }
}

#[cfg(test)]
#[path = "snake_tests.rs"]
mod tests;
