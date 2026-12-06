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

//! The FFT against `torch.fft.rfft` and `irfft` (testdata/gen/audio.py); within 1e-4 absolute (f32 sums of 50 terms).

use super::*;
use crate::testdata::{assert_close, tensor};

#[test]
fn rfft_and_irfft_match_pytorch() {
    let x = tensor("audio", "signal").narrow(0, 0, 50).unwrap();
    let (re, im) = rfft(&x).unwrap();
    assert_close(&re, &tensor("audio", "rfft_re"), 1e-4, 1e-5, "rfft real");
    assert_close(&im, &tensor("audio", "rfft_im"), 1e-4, 1e-5, "rfft imag");
    let back = irfft(&re, &im, Some(50)).unwrap();
    assert_close(&back, &tensor("audio", "irfft"), 1e-5, 1e-5, "irfft");
    assert_close(&back, &x, 1e-5, 1e-5, "round trip");
}

#[test]
fn transforms_each_row_of_a_batch() {
    let x = tensor("audio", "signal")
        .narrow(0, 0, 100)
        .unwrap()
        .reshape((2, 50))
        .unwrap();
    let (re, _) = rfft(&x).unwrap();
    assert_eq!(re.dims(), [2, 26]);
    let row0 = re.narrow(0, 0, 1).unwrap().squeeze(0).unwrap();
    assert_close(&row0, &tensor("audio", "rfft_re"), 1e-4, 1e-5, "row 0");
}
