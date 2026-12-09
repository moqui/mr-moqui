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

//! The real FFT (plans/archive/Machine-Learning.md §2.1.1, Audio analysis), on realfft and rustfft, in f64 inside. A
//! thread keeps its planner, so a plan for a length is made once per thread. `torch.fft.rfft` and `irfft` over the last
//! dim are the tensor forms, with numpy's and PyTorch's default ("backward") scaling: none forward, `1/n` back.

use std::cell::RefCell;

use crate::tensor::{DType, Tensor};
use realfft::num_complex::Complex;
use realfft::RealFftPlanner;

use crate::error::{Error, OpContext, Result};

thread_local! {
    static PLANNER: RefCell<RealFftPlanner<f64>> = RefCell::new(RealFftPlanner::new());
}

/// The `n/2 + 1` bins of the FFT of `input` (`n` its length), unscaled.
pub fn rfft_slice(input: &[f64]) -> Vec<Complex<f64>> {
    let n = input.len();
    if n == 0 {
        return Vec::new();
    }
    let plan = PLANNER.with(|p| p.borrow_mut().plan_fft_forward(n));
    let mut buf = input.to_vec();
    let mut out = plan.make_output_vec();
    // Lengths come from the plan itself, so the transform cannot refuse them.
    let _ = plan.process(&mut buf, &mut out);
    out
}

/// The `n` real samples whose FFT is `spectrum` (its first `n/2 + 1` bins), scaled by `1/n`. The imaginary parts of
/// the first bin and, for an even `n`, the last are taken as zero, as numpy and PyTorch do.
pub fn irfft_slice(spectrum: &[Complex<f64>], n: usize) -> Vec<f64> {
    if n == 0 {
        return Vec::new();
    }
    let plan = PLANNER.with(|p| p.borrow_mut().plan_fft_inverse(n));
    let mut input = plan.make_input_vec();
    for (slot, value) in input.iter_mut().zip(spectrum) {
        *slot = *value;
    }
    input[0].im = 0.0;
    if n.is_multiple_of(2) {
        if let Some(last) = input.last_mut() {
            last.im = 0.0;
        }
    }
    let mut out = plan.make_output_vec();
    let _ = plan.process(&mut input, &mut out);
    let scale = 1.0 / n as f64;
    out.iter().map(|v| v * scale).collect()
}

/// `torch.fft.rfft(x)` over the last dim: the real and imaginary parts, `(.., n/2 + 1)` each, in f32.
pub fn rfft(x: &Tensor) -> Result<(Tensor, Tensor)> {
    let operands = [("input", x)];
    let dims = x.dims().to_vec();
    let Some(&n) = dims.last() else {
        return Err(Error::op("rfft", &operands, "a scalar has no dim to transform"));
    };
    let data: Vec<f32> = x
        .to_dtype(DType::F32)
        .and_then(|t| t.flatten_all())
        .and_then(|t| t.to_vec1())
        .op("rfft", &operands)?;
    let bins = n / 2 + 1;
    let rows = data.len().checked_div(n).unwrap_or(0);
    let mut re = Vec::with_capacity(rows * bins);
    let mut im = Vec::with_capacity(rows * bins);
    let mut row = vec![0f64; n];
    for chunk in data.chunks(n.max(1)).take(rows) {
        for (slot, v) in row.iter_mut().zip(chunk) {
            *slot = f64::from(*v);
        }
        for c in rfft_slice(&row) {
            re.push(c.re as f32);
            im.push(c.im as f32);
        }
    }
    let mut out_dims = dims;
    if let Some(last) = out_dims.last_mut() {
        *last = bins;
    }
    let re = Tensor::from_vec(re, out_dims.as_slice(), &x.device()).op("rfft", &operands)?;
    let im = Tensor::from_vec(im, out_dims.as_slice(), &x.device()).op("rfft", &operands)?;
    Ok((re, im))
}

/// `torch.fft.irfft(re + i im, n)` over the last dim: `n` real samples (`2 * (bins - 1)` when `None`), in f32.
pub fn irfft(re: &Tensor, im: &Tensor, n: Option<usize>) -> Result<Tensor> {
    let operands = [("real", re), ("imag", im)];
    if re.dims() != im.dims() {
        return Err(Error::op(
            "irfft",
            &operands,
            "real and imaginary parts must have one shape",
        ));
    }
    let dims = re.dims().to_vec();
    let Some(&bins) = dims.last() else {
        return Err(Error::op("irfft", &operands, "a scalar has no dim to transform"));
    };
    let n = n.unwrap_or(2 * bins.saturating_sub(1));
    let flat = |t: &Tensor| {
        t.to_dtype(DType::F32)
            .and_then(|t| t.flatten_all())
            .and_then(|t| t.to_vec1::<f32>())
    };
    let (r, i) = (flat(re).op("irfft", &operands)?, flat(im).op("irfft", &operands)?);
    let rows = r.len().checked_div(bins).unwrap_or(0);
    let mut out = Vec::with_capacity(rows * n);
    let mut spectrum = Vec::with_capacity(bins);
    for row in 0..rows {
        spectrum.clear();
        for k in 0..bins {
            spectrum.push(Complex::new(f64::from(r[row * bins + k]), f64::from(i[row * bins + k])));
        }
        out.extend(irfft_slice(&spectrum, n).into_iter().map(|v| v as f32));
    }
    let mut out_dims = dims;
    if let Some(last) = out_dims.last_mut() {
        *last = n;
    }
    Tensor::from_vec(out, out_dims.as_slice(), &re.device()).op("irfft", &operands)
}

#[cfg(test)]
#[path = "fft_tests.rs"]
mod tests;
