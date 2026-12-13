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

//! Seeded random tensors and `multinomial` (plans/archive/Machine-Learning.md §2.1.2): `randn`, `rand` and
//! `multinomial` draw from a [`Sampler`] (SplitMix64), so a seed gives the same numbers on every platform and run.
//! candle's CPU generator cannot be seeded, and PyTorch's stream is not reproduced: the same seed does not give
//! PyTorch's numbers.

use crate::tensor::{DType, Device, Tensor};

use super::sample::Sampler;
use crate::error::{Error, OpContext, Result};

/// `torch.randn(shape)`: standard normal values (Box-Muller over the sampler's uniform numbers).
pub fn randn(shape: &[usize], rng: &mut Sampler, dtype: DType, device: &Device) -> Result<Tensor> {
    let n: usize = shape.iter().product();
    let mut v = Vec::with_capacity(n);
    while v.len() < n {
        // u1 in (0, 1] so the log is finite
        let u1 = 1.0 - rng.next_f64();
        let u2 = rng.next_f64();
        let r = (-2.0 * u1.ln()).sqrt();
        let theta = std::f64::consts::TAU * u2;
        v.push((r * theta.cos()) as f32);
        if v.len() < n {
            v.push((r * theta.sin()) as f32);
        }
    }
    make("randn", v, shape, dtype, device)
}

/// `torch.rand(shape)`: uniform values in `[0, 1)`.
pub fn rand(shape: &[usize], rng: &mut Sampler, dtype: DType, device: &Device) -> Result<Tensor> {
    let n: usize = shape.iter().product();
    let v: Vec<f32> = (0..n).map(|_| rng.next_f64() as f32).collect();
    make("rand", v, shape, dtype, device)
}

fn make(op: &str, v: Vec<f32>, shape: &[usize], dtype: DType, device: &Device) -> Result<Tensor> {
    Tensor::from_vec(v, shape, &device.host())
        .and_then(|t| t.to_dtype(dtype))
        .and_then(|t| t.to_device(device))
        .op(op, &[])
}

/// `torch.multinomial(probs, num_samples, replacement)`: indices (int64) drawn from each row of `probs` (`(n,)` or
/// `(rows, n)`, non-negative weights that need not sum to 1). Without replacement a row needs at least `num_samples`
/// non-zero weights.
pub fn multinomial(probs: &Tensor, num_samples: usize, replacement: bool, rng: &mut Sampler) -> Result<Tensor> {
    const OP: &str = "multinomial";
    let operands = [("input", probs)];
    let fail = |m: String| Error::op(OP, &operands, m);
    let rows: Vec<Vec<f32>> = match probs.rank() {
        1 => vec![probs.to_dtype(DType::F32).and_then(|t| t.to_vec1()).op(OP, &operands)?],
        2 => probs.to_dtype(DType::F32).and_then(|t| t.to_vec2()).op(OP, &operands)?,
        _ => return Err(fail("the input must be (n,) or (rows, n)".to_string())),
    };
    let mut out = Vec::with_capacity(rows.len() * num_samples);
    for (r, row) in rows.iter().enumerate() {
        if row.iter().any(|&w| w < 0.0 || !w.is_finite()) {
            return Err(fail(format!("row {r} has a negative, infinite or NaN weight")));
        }
        let mut weights: Vec<f64> = row.iter().map(|&w| f64::from(w)).collect();
        let nonzero = weights.iter().filter(|&&w| w > 0.0).count();
        if nonzero == 0 {
            return Err(fail(format!("row {r} has no weight above 0")));
        }
        if !replacement && num_samples > nonzero {
            return Err(fail(format!(
                "{num_samples} samples without replacement from row {r}, which has {nonzero} weights above 0"
            )));
        }
        for _ in 0..num_samples {
            let total: f64 = weights.iter().sum();
            let u = rng.next_f64() * total;
            let mut cum = 0.0;
            let mut chosen = weights.iter().rposition(|&w| w > 0.0).unwrap_or(0);
            for (i, &w) in weights.iter().enumerate() {
                cum += w;
                if u < cum && w > 0.0 {
                    chosen = i;
                    break;
                }
            }
            out.push(chosen as i64);
            if !replacement {
                weights[chosen] = 0.0;
            }
        }
    }
    let shape: Vec<usize> = if probs.rank() == 1 {
        vec![num_samples]
    } else {
        vec![rows.len(), num_samples]
    };
    Tensor::from_vec(out, shape, &probs.device()).op(OP, &operands)
}
