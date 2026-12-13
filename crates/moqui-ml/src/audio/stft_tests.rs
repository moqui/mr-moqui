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

//! The STFT and its inverse against `torch.stft` and `torch.istft` (testdata/gen/audio.py); within 1e-4 absolute
//! (spectra of magnitude up to about 20), the inverse within 1e-5.

use super::*;
use crate::testdata::{assert_close, tensor};

fn short() -> crate::tensor::Tensor {
    tensor("audio", "signal").narrow(0, 0, 1000).unwrap()
}

fn hann48() -> StftOptions {
    StftOptions {
        n_fft: 64,
        hop_length: Some(16),
        win_length: Some(48),
        window: Some(hann_window(48, true)),
        center: true,
        pad_mode: PadMode::Reflect,
        normalized: false,
    }
}

#[test]
fn stft_matches_pytorch_with_a_padded_window() {
    let (re, im) = stft(&short(), &hann48()).unwrap();
    assert_close(&re, &tensor("audio", "stft_re"), 1e-4, 1e-4, "stft real");
    assert_close(&im, &tensor("audio", "stft_im"), 1e-4, 1e-4, "stft imag");
}

#[test]
fn stft_uncentered_rectangular_normalized() {
    let opts = StftOptions {
        n_fft: 32,
        hop_length: Some(8),
        center: false,
        normalized: true,
        ..StftOptions::new(32)
    };
    let (re, im) = stft(&short(), &opts).unwrap();
    assert_close(&re, &tensor("audio", "stft_plain_re"), 1e-4, 1e-4, "real");
    assert_close(&im, &tensor("audio", "stft_plain_im"), 1e-4, 1e-4, "imag");
}

#[test]
fn istft_matches_pytorch_and_gives_the_signal_back() {
    let opts = hann48();
    let (re, im) = stft(&short(), &opts).unwrap();
    let back = istft(&re, &im, &opts, Some(1000)).unwrap();
    assert_close(&back, &tensor("audio", "istft"), 1e-5, 1e-4, "istft");
    assert_close(&back, &short(), 1e-5, 1e-4, "round trip");
}

#[test]
fn hann_windows_and_short_signals() {
    let w = hann_window(4, true);
    assert_eq!(w, vec![0.0, 0.5, 1.0, 0.5]);
    let w = hann_window(5, false);
    assert!((w[2] - 1.0).abs() < 1e-7 && w[4].abs() < 1e-7);
    let tiny = crate::tensor::Tensor::zeros(10, crate::tensor::DType::F32, &crate::tensor::Device::Cpu).unwrap();
    let err = stft(&tiny, &hann48()).unwrap_err().to_string();
    assert!(
        err.contains("reflect padding of 32 needs more than 10 samples"),
        "{err}"
    );
}

#[test]
fn istft_refuses_a_window_whose_overlap_add_vanishes() {
    // A Hann window of 64 with a hop of 64: its ends are zero, so samples at each frame edge cannot be recovered.
    let opts = StftOptions {
        n_fft: 64,
        hop_length: Some(64),
        window: Some(hann_window(64, true)),
        center: false,
        ..StftOptions::new(64)
    };
    let (re, im) = stft(&short(), &opts).unwrap();
    let err = istft(&re, &im, &opts, None).unwrap_err().to_string();
    assert!(err.contains("NOLA"), "{err}");
}
