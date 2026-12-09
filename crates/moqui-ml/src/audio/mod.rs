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

//! Audio analysis (plans/archive/Machine-Learning.md §2.1.1): an FFT, the short-time Fourier transform and its inverse,
//! and mel filter banks and spectrograms, with PyTorch's and torchaudio's meaning. candle has no complex dtype, so a
//! spectrum is a real and an imaginary tensor (§2.1.2, rule 7). Decoding and resampling are the shared audio crate's.

pub mod fft;
pub mod mel;
pub mod stft;

pub use fft::{irfft, rfft};
pub use mel::{
    mel_filterbank, mel_spectrogram, whisper_log_mel, MelFilterOptions, MelNorm, MelScale, MelSpectrogramOptions,
    WhisperFeatureOptions,
};
pub use stft::{hann_window, istft, stft, PadMode, StftOptions};

use crate::tensor::{DType, Tensor};

use crate::error::{Error, OpContext, Result};

/// The rows of a `(n,)` or `(batch, n)` f32 tensor, and whether it had a batch dim.
pub(crate) fn rows_of(op: &str, x: &Tensor) -> Result<(Vec<Vec<f32>>, bool)> {
    let operands = [("input", x)];
    let xf = x.to_dtype(DType::F32).op(op, &operands)?;
    match x.rank() {
        1 => Ok((vec![xf.to_vec1().op(op, &operands)?], false)),
        2 => Ok((xf.to_vec2().op(op, &operands)?, true)),
        _ => Err(Error::op(
            op,
            &operands,
            "the signal must be (samples,) or (batch, samples)",
        )),
    }
}
