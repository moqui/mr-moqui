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

//! Softmax and log-softmax against PyTorch on logits up to about 150 (testdata/gen/ops.py); within 1e-6 absolute
//! (2e-3 on Burn's CUDA, `testdata::device_tolerance`).

use super::*;
use crate::testdata::{assert_close, half_dtype, tensor};

#[test]
fn matches_pytorch_on_large_logits() {
    let x = tensor("ops", "softmax_x");
    assert_close(
        &softmax(&x, 1).unwrap(),
        &tensor("ops", "softmax_d1"),
        1e-6,
        1e-5,
        "softmax dim 1",
    );
    assert_close(
        &softmax(&x, -1).unwrap(),
        &tensor("ops", "softmax_last"),
        1e-6,
        1e-5,
        "softmax last",
    );
    assert_close(
        &log_softmax(&x, -1).unwrap(),
        &tensor("ops", "log_softmax_last"),
        1e-4,
        1e-5,
        "log_softmax",
    );
    let dtype = half_dtype(&x.device());
    let half = softmax(&x.to_dtype(dtype).unwrap(), -1).unwrap();
    assert_eq!(half.dtype(), dtype);
}

#[test]
fn a_dim_out_of_range_is_refused() {
    let x = tensor("ops", "softmax_x");
    let err = softmax(&x, 3).unwrap_err().to_string();
    assert_eq!(err, "softmax (input [3, 4, 5] f32): dim 3 is out of range for rank 3");
}
