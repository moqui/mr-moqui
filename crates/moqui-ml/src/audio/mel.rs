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

//! Mel filter banks and spectrograms (plans/archive/Machine-Learning.md §2.1.1; §2.1.2, `audio.mel_filterbank`,
//! `audio.mel_spectrogram`): torchaudio's `melscale_fbanks` and `MelSpectrogram`, with the HTK and Slaney scales and
//! Slaney's area norm (librosa's defaults are the Slaney scale and norm), and the log-mel features of Whisper's feature
//! extractor, which Qwen3-ASR uses (its `preprocessor_config.json`: 128 mels, `n_fft` 400, hop 160 at 16 kHz).

use crate::tensor::{Device, Tensor};

use super::rows_of;
use super::stft::{hann_window, stft_row, PadMode, StftOptions};
use crate::error::{Error, OpContext, Result};

/// The mel scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MelScale {
    /// `2595 log10(1 + f / 700)` (torchaudio's default).
    #[default]
    Htk,
    /// Slaney's: linear to 1 kHz, logarithmic above (librosa's default, and Whisper's).
    Slaney,
}

/// How each filter is scaled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MelNorm {
    /// Peak 1 (torchaudio's default).
    #[default]
    None,
    /// Slaney's: each filter's area constant, `2 / (f[m+2] - f[m])` (librosa's default, and Whisper's).
    Slaney,
}

impl MelScale {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "htk" => Ok(MelScale::Htk),
            "slaney" => Ok(MelScale::Slaney),
            _ => Err(Error::invalid(
                "mel_filterbank",
                format!("mel_scale '{text}' is not htk or slaney"),
            )),
        }
    }

    pub fn hz_to_mel(self, hz: f64) -> f64 {
        match self {
            MelScale::Htk => 2595.0 * (1.0 + hz / 700.0).log10(),
            MelScale::Slaney => {
                let f_sp = 200.0 / 3.0;
                let min_log_hz = 1000.0;
                let min_log_mel = min_log_hz / f_sp;
                let logstep = 6.4f64.ln() / 27.0;
                if hz >= min_log_hz {
                    min_log_mel + (hz / min_log_hz).ln() / logstep
                } else {
                    hz / f_sp
                }
            }
        }
    }

    pub fn mel_to_hz(self, mel: f64) -> f64 {
        match self {
            MelScale::Htk => 700.0 * (10f64.powf(mel / 2595.0) - 1.0),
            MelScale::Slaney => {
                let f_sp = 200.0 / 3.0;
                let min_log_hz = 1000.0;
                let min_log_mel = min_log_hz / f_sp;
                let logstep = 6.4f64.ln() / 27.0;
                if mel >= min_log_mel {
                    min_log_hz * (logstep * (mel - min_log_mel)).exp()
                } else {
                    f_sp * mel
                }
            }
        }
    }
}

impl MelNorm {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "" | "none" => Ok(MelNorm::None),
            "slaney" => Ok(MelNorm::Slaney),
            _ => Err(Error::invalid(
                "mel_filterbank",
                format!("norm '{text}' is not none or slaney"),
            )),
        }
    }
}

/// The options of [`mel_filterbank`], torchaudio's `melscale_fbanks`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MelFilterOptions {
    /// `n_fft / 2 + 1`.
    pub n_freqs: usize,
    pub f_min: f64,
    /// `sample_rate / 2` when `None`.
    pub f_max: Option<f64>,
    pub n_mels: usize,
    pub sample_rate: u32,
    pub norm: MelNorm,
    pub mel_scale: MelScale,
}

/// The filter bank `(n_freqs, n_mels)` (torchaudio's layout; librosa's is its transpose): triangles between points even
/// on the mel scale, over bins at `linspace(0, sample_rate / 2, n_freqs)`. Computed in f64, given in f32.
pub fn mel_filterbank(opts: &MelFilterOptions, device: &Device) -> Result<Tensor> {
    let fb = filterbank(opts)?;
    Tensor::from_vec(fb, (opts.n_freqs, opts.n_mels), device).op("mel_filterbank", &[])
}

/// The filter bank as `(n_freqs, n_mels)` row-major f32.
fn filterbank(opts: &MelFilterOptions) -> Result<Vec<f32>> {
    let MelFilterOptions {
        n_freqs,
        f_min,
        f_max,
        n_mels,
        sample_rate,
        norm,
        mel_scale,
    } = *opts;
    let nyquist = f64::from(sample_rate) / 2.0;
    let f_max = f_max.unwrap_or(nyquist);
    if n_freqs < 2 || n_mels == 0 || f_min < 0.0 || f_max <= f_min {
        return Err(Error::invalid(
            "mel_filterbank",
            format!("n_freqs {n_freqs}, n_mels {n_mels}, f_min {f_min} and f_max {f_max} do not make a filter bank"),
        ));
    }
    let freqs: Vec<f64> = (0..n_freqs)
        .map(|i| nyquist * i as f64 / (n_freqs - 1) as f64)
        .collect();
    let (m_min, m_max) = (mel_scale.hz_to_mel(f_min), mel_scale.hz_to_mel(f_max));
    let points: Vec<f64> = (0..n_mels + 2)
        .map(|i| mel_scale.mel_to_hz(m_min + (m_max - m_min) * i as f64 / (n_mels + 1) as f64))
        .collect();
    let mut fb = vec![0f32; n_freqs * n_mels];
    for m in 0..n_mels {
        let (lo, mid, hi) = (points[m], points[m + 1], points[m + 2]);
        let enorm = match norm {
            MelNorm::Slaney => 2.0 / (hi - lo),
            MelNorm::None => 1.0,
        };
        for (k, &f) in freqs.iter().enumerate() {
            let down = (f - lo) / (mid - lo);
            let up = (hi - f) / (hi - mid);
            let w = down.min(up).max(0.0);
            fb[k * n_mels + m] = (w * enorm) as f32;
        }
    }
    Ok(fb)
}

/// The options of [`mel_spectrogram`], torchaudio's `MelSpectrogram` with its defaults (a periodic Hann window, hop
/// `win_length / 2`, power 2, centered with reflection, the HTK scale and no norm).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MelSpectrogramOptions {
    pub sample_rate: u32,
    pub n_fft: usize,
    /// `n_fft` when `None`.
    pub win_length: Option<usize>,
    /// `win_length / 2` when `None`.
    pub hop_length: Option<usize>,
    pub f_min: f64,
    pub f_max: Option<f64>,
    pub n_mels: usize,
    /// 2 for power, 1 for magnitude.
    pub power: f64,
    pub center: bool,
    pub pad_mode: PadMode,
    pub norm: MelNorm,
    pub mel_scale: MelScale,
}

impl Default for MelSpectrogramOptions {
    fn default() -> Self {
        MelSpectrogramOptions {
            sample_rate: 16000,
            n_fft: 400,
            win_length: None,
            hop_length: None,
            f_min: 0.0,
            f_max: None,
            n_mels: 128,
            power: 2.0,
            center: true,
            pad_mode: PadMode::Reflect,
            norm: MelNorm::None,
            mel_scale: MelScale::Htk,
        }
    }
}

/// The mel spectrogram of `x` `(samples,)` or `(batch, samples)`: `(.., n_mels, frames)`, each frame's
/// `|STFT|^power` through the filter bank.
pub fn mel_spectrogram(x: &Tensor, opts: &MelSpectrogramOptions) -> Result<Tensor> {
    let (rows, batched) = rows_of("mel_spectrogram", x)?;
    let mut out = Vec::new();
    let mut frames = 0;
    for row in &rows {
        let (mel, f) = mel_row(row, opts).map_err(|m| Error::op("mel_spectrogram", &[("input", x)], m))?;
        frames = f;
        out.extend(mel);
    }
    let n_mels = opts.n_mels;
    let shape: Vec<usize> = if batched {
        vec![rows.len(), n_mels, frames]
    } else {
        vec![n_mels, frames]
    };
    Tensor::from_vec(out, shape.as_slice(), &x.device()).op("mel_spectrogram", &[("input", x)])
}

/// One signal's mel spectrogram, `(n_mels, frames)` row-major, and its frame count.
fn mel_row(signal: &[f32], opts: &MelSpectrogramOptions) -> std::result::Result<(Vec<f32>, usize), String> {
    let win_length = opts.win_length.unwrap_or(opts.n_fft);
    let stft_opts = StftOptions {
        n_fft: opts.n_fft,
        hop_length: Some(opts.hop_length.unwrap_or(win_length / 2)),
        win_length: Some(win_length),
        window: Some(hann_window(win_length, true)),
        center: opts.center,
        pad_mode: opts.pad_mode,
        normalized: false,
    };
    let window = stft_opts.full_window("mel_spectrogram").map_err(|e| e.to_string())?;
    let spectrum = stft_row(signal, &window, &stft_opts)?;
    let n_freqs = opts.n_fft / 2 + 1;
    let fb = filterbank(&MelFilterOptions {
        n_freqs,
        f_min: opts.f_min,
        f_max: opts.f_max,
        n_mels: opts.n_mels,
        sample_rate: opts.sample_rate,
        norm: opts.norm,
        mel_scale: opts.mel_scale,
    })
    .map_err(|e| e.to_string())?;
    let frames = spectrum.frames;
    let mut power = vec![0f64; n_freqs * frames];
    for (i, slot) in power.iter_mut().enumerate() {
        let (re, im) = (f64::from(spectrum.re[i]), f64::from(spectrum.im[i]));
        let mag2 = re * re + im * im;
        *slot = if opts.power == 2.0 {
            mag2
        } else {
            mag2.sqrt().powf(opts.power)
        };
    }
    let n_mels = opts.n_mels;
    let mut mel = vec![0f32; n_mels * frames];
    for m in 0..n_mels {
        for k in 0..n_freqs {
            let w = f64::from(fb[k * n_mels + m]);
            if w == 0.0 {
                continue;
            }
            let row = &power[k * frames..(k + 1) * frames];
            let out = &mut mel[m * frames..(m + 1) * frames];
            for (o, p) in out.iter_mut().zip(row) {
                *o += (w * p) as f32;
            }
        }
    }
    Ok((mel, frames))
}

/// The options of [`whisper_log_mel`]: Whisper's feature extractor, by default as Qwen3-ASR configures it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WhisperFeatureOptions {
    pub sample_rate: u32,
    pub n_fft: usize,
    pub hop_length: usize,
    pub n_mels: usize,
}

impl Default for WhisperFeatureOptions {
    fn default() -> Self {
        WhisperFeatureOptions {
            sample_rate: 16000,
            n_fft: 400,
            hop_length: 160,
            n_mels: 128,
        }
    }
}

/// Whisper's log-mel features of `x` `(samples,)` or `(batch, samples)` at 16 kHz: the power mel spectrogram (periodic
/// Hann, centered with reflection, Slaney scale and norm up to the Nyquist), its last frame dropped,
/// `log10(max(mel, 1e-10))`, floored at 8 below each signal's maximum, then `(x + 4) / 4`. `(.., n_mels, frames)`
/// with `samples / hop_length` frames.
pub fn whisper_log_mel(x: &Tensor, opts: &WhisperFeatureOptions) -> Result<Tensor> {
    let mel_opts = MelSpectrogramOptions {
        sample_rate: opts.sample_rate,
        n_fft: opts.n_fft,
        win_length: None,
        hop_length: Some(opts.hop_length),
        f_min: 0.0,
        f_max: None,
        n_mels: opts.n_mels,
        power: 2.0,
        center: true,
        pad_mode: PadMode::Reflect,
        norm: MelNorm::Slaney,
        mel_scale: MelScale::Slaney,
    };
    let (rows, batched) = rows_of("whisper_log_mel", x)?;
    let mut out = Vec::new();
    let mut kept = 0;
    for row in &rows {
        let (mel, frames) = mel_row(row, &mel_opts).map_err(|m| Error::op("whisper_log_mel", &[("input", x)], m))?;
        kept = frames.saturating_sub(1);
        let mut logs = Vec::with_capacity(opts.n_mels * kept);
        for m in 0..opts.n_mels {
            for t in 0..kept {
                logs.push(mel[m * frames + t].max(1e-10).log10());
            }
        }
        let max = logs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        out.extend(logs.into_iter().map(|v| (v.max(max - 8.0) + 4.0) / 4.0));
    }
    let shape: Vec<usize> = if batched {
        vec![rows.len(), opts.n_mels, kept]
    } else {
        vec![opts.n_mels, kept]
    };
    Tensor::from_vec(out, shape.as_slice(), &x.device()).op("whisper_log_mel", &[("input", x)])
}

#[cfg(test)]
#[path = "mel_tests.rs"]
mod tests;
