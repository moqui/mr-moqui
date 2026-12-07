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

//! RoPE against transformers' Qwen3 `apply_rotary_pos_emb` and GPT-J's interleaved pairs (testdata/gen/ops.py); within
//! 1e-5.

use crate::tensor::DType;

use super::*;
use crate::testdata::{assert_close, tensor, test_device};

#[test]
fn half_style_matches_qwen3_at_an_offset() {
    let x = tensor("ops", "rope_x");
    let out = rope_at(&x, 3, 1_000_000.0, RopeStyle::Half).unwrap();
    assert_close(&out, &tensor("ops", "rope_half"), 1e-5, 1e-5, "half");
}

#[test]
fn interleaved_and_partial_rotary_match() {
    let x = tensor("ops", "rope_x");
    let out = rope_at(&x, 3, 1_000_000.0, RopeStyle::Interleaved).unwrap();
    assert_close(&out, &tensor("ops", "rope_interleaved"), 1e-5, 1e-5, "interleaved");
    let (cos, sin) = rope_cos_sin(&[3, 4, 5, 6], 4, 1_000_000.0, DType::F32, &test_device()).unwrap();
    let out = rope(&x, &cos, &sin, RopeStyle::Half, CosSinLayout::Pairs).unwrap();
    assert_close(&out, &tensor("ops", "rope_partial"), 1e-5, 1e-5, "partial");
}

/// Hugging Face's full-width cos and sin, `cat(freqs, freqs)` over the rotary dims.
fn full(positions: &[u32], rot: usize) -> (crate::tensor::Tensor, crate::tensor::Tensor) {
    let (cos, sin) = rope_cos_sin(positions, rot, 1_000_000.0, DType::F32, &test_device()).unwrap();
    let cat = |t: &crate::tensor::Tensor| crate::tensor::Tensor::cat(&[t, t], 1).unwrap();
    (cat(&cos), cat(&sin))
}

#[test]
fn takes_hugging_faces_full_cos_and_sin_with_partial_rotary() {
    let x = tensor("ops", "rope_x");
    let positions = [3, 4, 5, 6];
    for (rot, name) in [(8, "rope_half"), (4, "rope_partial"), (6, "rope_partial75")] {
        let (cos, sin) = full(&positions, rot);
        let out = rope(&x, &cos, &sin, RopeStyle::Half, CosSinLayout::Full).unwrap();
        assert_close(&out, &tensor("ops", name), 1e-5, 1e-5, name);
    }
    // Interleaved, Hugging Face's way: each angle twice in a row.
    let (cos, sin) = rope_cos_sin(&positions, 8, 1_000_000.0, DType::F32, &test_device()).unwrap();
    let twice = |t: &crate::tensor::Tensor| {
        t.unsqueeze(2)
            .unwrap()
            .repeat((1, 1, 2))
            .unwrap()
            .reshape((4, 8))
            .unwrap()
    };
    let out = rope(
        &x,
        &twice(&cos),
        &twice(&sin),
        RopeStyle::Interleaved,
        CosSinLayout::Full,
    )
    .unwrap();
    assert_close(&out, &tensor("ops", "rope_interleaved"), 1e-5, 1e-5, "interleaved full");
}

#[test]
fn refuses_a_position_count_that_is_not_the_sequence() {
    let x = tensor("ops", "rope_x");
    let (cos, sin) = rope_cos_sin(&[0, 1], 8, 10_000.0, DType::F32, &test_device()).unwrap();
    let err = rope(&x, &cos, &sin, RopeStyle::Half, CosSinLayout::Pairs)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("rope (input [1, 2, 4, 8] f32") && err.contains("2 positions"),
        "{err}"
    );
    assert!(RopeStyle::parse("neox").is_ok() && RopeStyle::parse("spiral").is_err());
}
