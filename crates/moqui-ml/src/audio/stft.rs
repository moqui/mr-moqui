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

//! The short-time Fourier transform and its inverse (plans/archive/Machine-Learning.md §2.1.1; §2.1.2, `audio.stft`,
//! `audio.istft`), with `torch.stft` and `torch.istft`'s meaning for a real signal: one-sided, the window (rectangular
//! when none is given, as PyTorch's) zero-padded to `n_fft` in the middle, the signal padded by `n_fft / 2` on each
//! side when `center`, and the spectrum as a real and an imaginary tensor `(.., n_fft/2 + 1, frames)`. Computed in f64,
//! given in f32.

use crate::tensor::{DType, Tensor};
use realfft::num_complex::Complex;

use super::fft::{irfft_slice, rfft_slice};
use super::rows_of;
use crate::error::{Error, OpContext, Result};

/// How `center` pads the signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PadMode {
    /// Mirrored without repeating the edge sample (PyTorch's default for `stft`).
    #[default]
    Reflect,
    /// Zeros.
    Constant,
}

impl PadMode {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "reflect" => Ok(PadMode::Reflect),
            "constant" => Ok(PadMode::Constant),
            _ => Err(Error::invalid(
                "stft",
                format!("pad_mode '{text}' is not reflect or constant"),
            )),
        }
    }
}

/// The options of [`stft`] and [`istft`], PyTorch's names and defaults.
#[derive(Debug, Clone, Default)]
pub struct StftOptions {
    pub n_fft: usize,
    /// `n_fft / 4` when `None`.
    pub hop_length: Option<usize>,
    /// The window's length, at most `n_fft`; `n_fft` when `None`.
    pub win_length: Option<usize>,
    /// `win_length` samples; ones (rectangular) when `None`.
    pub window: Option<Vec<f32>>,
    pub center: bool,
    pub pad_mode: PadMode,
    /// Scales the spectrum by `1/sqrt(n_fft)` (and the inverse back).
    pub normalized: bool,
}

impl StftOptions {
    /// PyTorch's defaults for `n_fft`: hop `n_fft / 4`, a rectangular window, centered with reflection.
    pub fn new(n_fft: usize) -> Self {
        StftOptions {
            n_fft,
            center: true,
            ..Default::default()
        }
    }

    fn hop(&self) -> usize {
        self.hop_length.unwrap_or(self.n_fft / 4).max(1)
    }

    /// The window padded to `n_fft`, in the middle.
    pub(crate) fn full_window(&self, op: &str) -> Result<Vec<f64>> {
        let n_fft = self.n_fft;
        if n_fft == 0 {
            return Err(Error::invalid(op, "n_fft must be positive"));
        }
        let win_length = self.win_length.unwrap_or(n_fft);
        if win_length > n_fft {
            return Err(Error::invalid(
                op,
                format!("win_length {win_length} is over n_fft {n_fft}"),
            ));
        }
        let window: Vec<f64> = match &self.window {
            Some(w) if w.len() != win_length => {
                return Err(Error::invalid(
                    op,
                    format!("a window of {} for win_length {win_length}", w.len()),
                ));
            }
            Some(w) => w.iter().map(|&v| f64::from(v)).collect(),
            None => vec![1.0; win_length],
        };
        let left = (n_fft - win_length) / 2;
        let mut full = vec![0.0; n_fft];
        full[left..left + win_length].copy_from_slice(&window);
        Ok(full)
    }
}

/// `torch.hann_window(n, periodic)`: periodic (the default) for spectral analysis, symmetric otherwise.
pub fn hann_window(n: usize, periodic: bool) -> Vec<f32> {
    if n == 1 {
        return vec![1.0];
    }
    let denom = if periodic { n } else { n - 1 } as f64;
    (0..n)
        .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / denom).cos()) as f32)
        .collect()
}

/// `torch.stft(x, ..., return_complex=True)` for `x` `(samples,)` or `(batch, samples)`: the real and imaginary parts,
/// `(.., n_fft/2 + 1, frames)`.
pub fn stft(x: &Tensor, opts: &StftOptions) -> Result<(Tensor, Tensor)> {
    let (rows, batched) = rows_of("stft", x)?;
    let window = opts.full_window("stft")?;
    let bins = opts.n_fft / 2 + 1;
    let mut re_all = Vec::new();
    let mut im_all = Vec::new();
    let mut frames = 0;
    for row in &rows {
        let spectrum = stft_row(row, &window, opts).map_err(|m| Error::op("stft", &[("input", x)], m))?;
        frames = spectrum.frames;
        re_all.extend(spectrum.re);
        im_all.extend(spectrum.im);
    }
    let shape: Vec<usize> = if batched {
        vec![rows.len(), bins, frames]
    } else {
        vec![bins, frames]
    };
    let re = Tensor::from_vec(re_all, shape.as_slice(), &x.device()).op("stft", &[("input", x)])?;
    let im = Tensor::from_vec(im_all, shape.as_slice(), &x.device()).op("stft", &[("input", x)])?;
    Ok((re, im))
}

/// One signal's spectrum, `(bins, frames)` row-major.
pub(crate) struct Spectrum {
    pub re: Vec<f32>,
    pub im: Vec<f32>,
    pub frames: usize,
}

/// The STFT of one signal with `window` already `n_fft` long.
pub(crate) fn stft_row(signal: &[f32], window: &[f64], opts: &StftOptions) -> std::result::Result<Spectrum, String> {
    let n_fft = opts.n_fft;
    let hop = opts.hop();
    let padded = if opts.center {
        pad(signal, n_fft / 2, opts.pad_mode)?
    } else {
        signal.iter().map(|&v| f64::from(v)).collect()
    };
    if padded.len() < n_fft {
        return Err(format!("{} samples are fewer than n_fft {n_fft}", padded.len()));
    }
    let frames = 1 + (padded.len() - n_fft) / hop;
    let bins = n_fft / 2 + 1;
    let scale = if opts.normalized {
        1.0 / (n_fft as f64).sqrt()
    } else {
        1.0
    };
    let mut re = vec![0f32; bins * frames];
    let mut im = vec![0f32; bins * frames];
    let mut frame = vec![0f64; n_fft];
    for t in 0..frames {
        let start = t * hop;
        for (i, slot) in frame.iter_mut().enumerate() {
            *slot = padded[start + i] * window[i];
        }
        for (k, c) in rfft_slice(&frame).into_iter().enumerate() {
            re[k * frames + t] = (c.re * scale) as f32;
            im[k * frames + t] = (c.im * scale) as f32;
        }
    }
    Ok(Spectrum { re, im, frames })
}

/// `signal` padded by `p` on each side.
fn pad(signal: &[f32], p: usize, mode: PadMode) -> std::result::Result<Vec<f64>, String> {
    let n = signal.len();
    let mut out = Vec::with_capacity(n + 2 * p);
    match mode {
        PadMode::Reflect => {
            if p >= n {
                return Err(format!("reflect padding of {p} needs more than {n} samples"));
            }
            out.extend((1..=p).rev().map(|i| f64::from(signal[i])));
            out.extend(signal.iter().map(|&v| f64::from(v)));
            out.extend((n - 1 - p..n - 1).rev().map(|i| f64::from(signal[i])));
        }
        PadMode::Constant => {
            out.resize(p, 0.0);
            out.extend(signal.iter().map(|&v| f64::from(v)));
            out.resize(n + 2 * p, 0.0);
        }
    }
    Ok(out)
}

/// `torch.istft(re + i im, ...)` for `(n_fft/2 + 1, frames)` or `(batch, n_fft/2 + 1, frames)`: the signal, by overlap
/// and add of each frame's inverse times the window, divided by the summed squared window, the center padding taken
/// off, and cut or zero-padded to `length` when given. A window and hop whose overlap-add vanishes inside the signal
/// (PyTorch's NOLA check) is an error.
pub fn istft(re: &Tensor, im: &Tensor, opts: &StftOptions, length: Option<usize>) -> Result<Tensor> {
    let operands = [("real", re), ("imag", im)];
    if re.dims() != im.dims() {
        return Err(Error::op(
            "istft",
            &operands,
            "real and imaginary parts must have one shape",
        ));
    }
    let (batch, bins, frames, batched) = match *re.dims() {
        [bins, frames] => (1, bins, frames, false),
        [batch, bins, frames] => (batch, bins, frames, true),
        _ => {
            return Err(Error::op(
                "istft",
                &operands,
                "the spectrum must be (bins, frames) or (batch, bins, frames)",
            ))
        }
    };
    let n_fft = opts.n_fft;
    if bins != n_fft / 2 + 1 {
        return Err(Error::op(
            "istft",
            &operands,
            format!("{bins} bins for n_fft {n_fft} (one-sided needs {})", n_fft / 2 + 1),
        ));
    }
    let window = opts.full_window("istft")?;
    let hop = opts.hop();
    let flat = |t: &Tensor| {
        t.to_dtype(DType::F32)
            .and_then(|t| t.flatten_all())
            .and_then(|t| t.to_vec1::<f32>())
    };
    let (r, i) = (flat(re).op("istft", &operands)?, flat(im).op("istft", &operands)?);
    let scale = if opts.normalized { (n_fft as f64).sqrt() } else { 1.0 };
    let expected = n_fft + hop * frames.saturating_sub(1);
    let start = if opts.center { n_fft / 2 } else { 0 };
    let end = match length {
        Some(len) => start + len,
        None if opts.center => expected.saturating_sub(n_fft / 2),
        None => expected,
    };
    let mut out = Vec::with_capacity(batch * end.saturating_sub(start));
    let mut spectrum = vec![Complex::new(0.0, 0.0); bins];
    for b in 0..batch {
        let mut y = vec![0f64; expected.max(end)];
        let mut envelope = vec![0f64; expected.max(end)];
        for t in 0..frames {
            for (k, slot) in spectrum.iter_mut().enumerate() {
                let at = b * bins * frames + k * frames + t;
                *slot = Complex::new(f64::from(r[at]) * scale, f64::from(i[at]) * scale);
            }
            let frame = irfft_slice(&spectrum, n_fft);
            let offset = t * hop;
            for (j, v) in frame.iter().enumerate() {
                y[offset + j] += v * window[j];
                envelope[offset + j] += window[j] * window[j];
            }
        }
        for j in start..end {
            // Past the frames (a `length` longer than they cover) the signal is zeros, as PyTorch pads it.
            if j >= expected {
                out.push(0.0);
                continue;
            }
            // PyTorch's NOLA check: where the summed squared window vanishes, the signal cannot be recovered.
            if envelope[j] <= 1e-11 {
                return Err(Error::op(
                    "istft",
                    &operands,
                    format!(
                        "the window's overlap-add is {} at sample {j}: nonzero overlap-add (NOLA) fails",
                        envelope[j]
                    ),
                ));
            }
            out.push((y[j] / envelope[j]) as f32);
        }
    }
    let len = end.saturating_sub(start);
    let shape: Vec<usize> = if batched { vec![batch, len] } else { vec![len] };
    Tensor::from_vec(out, shape.as_slice(), &re.device()).op("istft", &operands)
}

#[cfg(test)]
#[path = "stft_tests.rs"]
mod tests;
