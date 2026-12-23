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

//! The norms against PyTorch's `F.rms_norm`, `F.layer_norm` and `F.group_norm` (testdata/gen/ops.py); within 1e-5.

use super::*;
use crate::testdata::{assert_close, half_dtype, tensor};

#[test]
fn rms_and_layer_norm_match_pytorch() {
    let (x, w, b) = (
        tensor("ops", "norm_x"),
        tensor("ops", "norm_w"),
        tensor("ops", "norm_b"),
    );
    assert_close(
        &rms_norm(&x, Some(&w), 1e-6).unwrap(),
        &tensor("ops", "rms_norm"),
        1e-5,
        1e-5,
        "rms_norm",
    );
    assert_close(
        &rms_norm(&x, None, 1e-6).unwrap(),
        &tensor("ops", "rms_norm_plain"),
        1e-5,
        1e-5,
        "rms_norm plain",
    );
    assert_close(
        &layer_norm(&x, Some(&w), Some(&b), 1e-5).unwrap(),
        &tensor("ops", "layer_norm"),
        1e-5,
        1e-5,
        "layer_norm",
    );
    let dtype = half_dtype(&x.device());
    let half = rms_norm(&x.to_dtype(dtype).unwrap(), Some(&w), 1e-6).unwrap();
    assert_eq!(half.dtype(), dtype);
    assert_close(&half, &tensor("ops", "rms_norm"), 5e-2, 2e-2, "rms_norm half precision");
}

#[test]
fn group_norm_matches_pytorch() {
    let (x, w, b) = (
        tensor("ops", "group_x"),
        tensor("ops", "group_w"),
        tensor("ops", "group_b"),
    );
    let out = group_norm(&x, 3, Some(&w), Some(&b), 1e-5).unwrap();
    assert_close(&out, &tensor("ops", "group_norm"), 1e-5, 1e-5, "group_norm");
    let err = group_norm(&x, 4, None, None, 1e-5).unwrap_err().to_string();
    assert!(err.contains("6 channels do not split into 4 groups"), "{err}");
}

#[test]
fn a_weight_of_the_wrong_size_is_refused() {
    let x = tensor("ops", "norm_x");
    let w = tensor("ops", "group_w");
    let err = rms_norm(&x, Some(&w), 1e-6).unwrap_err().to_string();
    assert!(
        err.starts_with("rms_norm (input [2, 3, 16] f32, weight [6] f32)"),
        "{err}"
    );
}

#[test]
fn silu_mul_is_silu_then_a_product() {
    let x = tensor("ops", "norm_x");
    let up = (&x * 2.0).unwrap();
    let want = (x.silu().unwrap() * &up).unwrap();
    assert_close(&crate::ops::silu_mul(&x, &up).unwrap(), &want, 1e-6, 1e-6, "silu_mul");
    let half = x.to_dtype(half_dtype(&x.device())).unwrap();
    assert_eq!(crate::ops::silu_mul(&half, &half).unwrap().dtype(), half.dtype());
}
