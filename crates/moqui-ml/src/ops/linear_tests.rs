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

//! `linear` on the test device (the row path on candle's CPU, the engine's product elsewhere) against the general
//! product on candle's CPU, on random weights.

use crate::tensor::{DType, Device, Tensor};

use super::*;
use crate::ops::{randn, Sampler};
use crate::testdata::{assert_close, half_dtype, on_test_device, test_device, tf32_tolerance};

/// The layer on the test device.
fn on_test(l: &Linear) -> Linear {
    match &l.weight {
        LinearWeight::Dense(w) => Linear::dense(on_test_device(w), l.bias.as_ref().map(on_test_device)),
        LinearWeight::Quantized(_) => unreachable!("dense weights only"),
    }
}

/// Whether the test device is candle's CPU, where the row path runs.
fn rows_here() -> bool {
    crate::testdata::test_device()
        .as_candle()
        .is_some_and(candle_core::Device::is_cpu)
}

fn random(shape: &[usize], seed: u64) -> Tensor {
    randn(shape, &mut Sampler::new(seed), DType::F32, &Device::Cpu).unwrap()
}

#[test]
fn a_few_rows_match_candles_product_with_and_without_bias() {
    // in features past one vector width and not a multiple of it, so the tail is summed too
    let w = random(&[300, 70], 1);
    let b = random(&[300], 2);
    for shape in [
        vec![70],
        vec![1, 70],
        vec![1, 1, 70],
        vec![3, 70],
        vec![2, 2, 70],
        vec![5, 70],
    ] {
        let x = random(&shape, 3);
        for bias in [None, Some(b.clone())] {
            let layer = Linear::dense(w.clone(), bias.clone());
            let got = on_test(&layer).forward(&on_test_device(&x)).unwrap();
            // candle's product takes a vector as one row
            let want = if x.rank() == 1 {
                with_candle(&x.unsqueeze(0).unwrap(), &layer)
                    .unwrap()
                    .squeeze(0)
                    .unwrap()
            } else {
                with_candle(&x, &layer).unwrap()
            };
            assert_eq!(got.dims(), want.dims(), "{shape:?}");
            let (atol, rtol) = tf32_tolerance(1e-5, 1e-5, &got.device());
            let what = format!("{shape:?} bias {}", bias.is_some());
            assert_close(&got, &want, atol as f32, rtol as f32, &what);
            let rows: usize = shape[..shape.len() - 1].iter().product();
            if rows_here() {
                assert_eq!(
                    few_rows(&x, &[&layer]).unwrap().is_some(),
                    rows <= FEW_ROWS,
                    "{shape:?}"
                );
            }
        }
    }
}

#[test]
fn many_layers_in_one_pass_match_each_alone() {
    // large enough to go to the compute pool
    let x = random(&[1, 2, 256], 4);
    let layers = [
        Linear::dense(random(&[512, 256], 5), Some(random(&[512], 6))),
        Linear::dense(random(&[128, 256], 7), None),
        Linear::dense(random(&[130, 256], 8), None),
    ];
    let here: Vec<Linear> = layers.iter().map(on_test).collect();
    let refs: Vec<&Linear> = here.iter().collect();
    let got = linear_many(&on_test_device(&x), &refs).unwrap();
    for (g, l) in got.iter().zip(&layers) {
        let (atol, rtol) = tf32_tolerance(1e-4, 1e-5, &g.device());
        assert_close(g, &with_candle(&x, l).unwrap(), atol as f32, rtol as f32, "one pass");
    }
}

#[test]
fn other_dtypes_and_a_wrong_shape_go_to_candle() {
    let half = half_dtype(&test_device());
    let w = random(&[8, 6], 9).to_dtype(half).unwrap();
    let x = random(&[1, 6], 10);
    let layer = on_test(&Linear::dense(w, None));
    let x = on_test_device(&x);
    assert!(few_rows(&x, &[&layer]).unwrap().is_none());
    assert_eq!(layer.forward(&x).unwrap().dtype(), half);
    let wrong = on_test(&Linear::dense(random(&[8, 5], 11), None));
    assert!(few_rows(&x, &[&wrong]).unwrap().is_none());
    assert!(wrong.forward(&x).is_err());
}

#[test]
fn a_strided_input_is_made_contiguous() {
    let w = random(&[16, 4], 12);
    let x = random(&[4, 2], 13).t().unwrap();
    let layer = Linear::dense(w, None);
    let got = on_test(&layer).forward(&on_test_device(&x)).unwrap();
    assert_close(
        &got,
        &with_candle(&x.contiguous().unwrap(), &layer).unwrap(),
        1e-5,
        1e-5,
        "strided",
    );
}

/// A few outputs of a layer on the test device (Burn's too): the dense rows selected where the weight is, with the
/// bias's.
#[test]
fn rows_of_a_dense_layer_on_the_test_device() {
    let layer = on_test(&Linear::dense(random(&[8, 6], 14), Some(random(&[8], 15))));
    let x = on_test_device(&random(&[2, 6], 16));
    let all = layer.forward(&x).unwrap();
    let rows = layer.rows(&[6, 2]).unwrap();
    assert_eq!(rows.features(), (2, 6));
    assert!(rows.dense_weight().is_some_and(|w| w.on_device(&test_device())));
    let picked = rows.forward(&x).unwrap();
    assert_close(
        &picked.narrow(1, 0, 1).unwrap(),
        &all.narrow(1, 6, 1).unwrap(),
        1e-5,
        1e-5,
        "row 6",
    );
    assert_close(
        &picked.narrow(1, 1, 1).unwrap(),
        &all.narrow(1, 2, 1).unwrap(),
        1e-5,
        1e-5,
        "row 2",
    );
    assert!(layer.rows(&[8]).is_err(), "past the last row");
}

/// candle's f16 form (a GGUF weight with CANDLE_DEQUANTIZE_ALL_F16) keeps its form in its rows: an f32 input gives f32,
/// as the whole layer does, and the rows' bytes are counted. Passed over with Accelerate (every macOS build of the
/// helper, and moqui-ml in a workspace test there), which refuses an f16 product.
#[test]
fn rows_of_candles_f16_form_take_an_f32_input() {
    if cfg!(feature = "accelerate") {
        eprintln!("passed over: Accelerate has no f16 matrix multiply");
        return;
    }
    let w = random(&[8, 32], 17);
    let f16 = w.to_dtype(DType::F16).unwrap().as_candle().unwrap().clone();
    let layer = Linear::new(LinearWeight::Quantized(QuantizedWeight(QMatMul::TensorF16(f16))), None);
    let x = random(&[1, 32], 18);
    let all = layer.forward(&x).unwrap();
    let rows = layer.rows(&[7, 0]).unwrap();
    assert!(matches!(
        rows.weight,
        LinearWeight::Quantized(QuantizedWeight(QMatMul::TensorF16(_)))
    ));
    assert_eq!(rows.quantized_bytes(), 2 * 32 * 2);
    let picked = rows.forward(&x).unwrap();
    assert_eq!(picked.dtype(), DType::F32);
    assert_close(
        &picked.narrow(1, 0, 1).unwrap(),
        &all.narrow(1, 7, 1).unwrap(),
        1e-6,
        1e-6,
        "row 7",
    );
    assert_close(
        &picked.narrow(1, 1, 1).unwrap(),
        &all.narrow(1, 0, 1).unwrap(),
        1e-6,
        1e-6,
        "row 0",
    );
}
