//! The convolution on the test device (candle's CPU path, or Burn's own convolution) against candle's own on the CPU:
//! dense, dilated, padded, batched and in column blocks; depthwise; and the cases it leaves to candle.

use crate::tensor::{DType, Device, Tensor};

use super::*;
use crate::testdata::{on_test_device, test_device, tf32_atol};

/// `conv1d_blocked` on the test device, read back to candle's CPU.
fn ours(x: &Tensor, w: &Tensor, p: usize, s: usize, d: usize, g: usize, block: usize) -> Tensor {
    conv1d_blocked(&on_test_device(x), &on_test_device(w), p, s, d, g, block)
        .unwrap()
        .to_any_device(&Device::Cpu)
        .unwrap()
}

fn seeded(shape: &[usize], seed: u64) -> Tensor {
    let n: usize = shape.iter().product();
    let mut s = seed;
    let data: Vec<f32> = (0..n)
        .map(|_| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((s >> 40) as f32) / ((1u64 << 24) as f32) - 0.5
        })
        .collect();
    Tensor::from_vec(data, shape, &Device::Cpu).unwrap()
}

fn max_diff(a: &Tensor, b: &Tensor) -> f32 {
    assert_eq!(a.dims(), b.dims());
    a.sub(b)
        .unwrap()
        .abs()
        .unwrap()
        .flatten_all()
        .unwrap()
        .max(0)
        .unwrap()
        .to_scalar::<f32>()
        .unwrap()
}

#[test]
fn a_dense_convolution_is_candles() {
    // (batch, in, out, length, k, padding, dilation, block)
    for &(b, ci, co, l, k, p, d, block) in &[
        (1, 3, 5, 40, 7, 0, 1, BLOCK_ELEMS),
        (2, 4, 6, 33, 3, 1, 1, BLOCK_ELEMS),
        (1, 8, 8, 120, 7, 0, 9, BLOCK_ELEMS),
        (1, 6, 4, 50, 1, 0, 1, BLOCK_ELEMS),
        (2, 5, 3, 64, 5, 2, 2, 5 * 5 * 7),
        (1, 4, 4, 30, 30, 0, 1, BLOCK_ELEMS),
    ] {
        let x = seeded(&[b, ci, l], 1);
        let w = seeded(&[co, ci, k], 2);
        let ours = ours(&x, &w, p, 1, d, 1, block);
        let theirs = x.conv1d(&w, p, 1, d, 1).unwrap();
        let diff = max_diff(&ours, &theirs);
        let tol = tf32_atol(1e-5, &test_device());
        assert!(diff < tol, "b {b} in {ci} out {co} l {l} k {k} p {p} d {d}: {diff}");
    }
}

#[test]
fn a_depthwise_convolution_is_candles() {
    for &(c, l, k, p, d) in &[(6, 40, 7, 0, 1), (4, 25, 3, 1, 2), (3, 9, 1, 0, 1)] {
        let x = seeded(&[2, c, l], 3);
        let w = seeded(&[c, 1, k], 4);
        let ours = ours(&x, &w, p, 1, d, c, BLOCK_ELEMS);
        let theirs = x.conv1d(&w, p, 1, d, c).unwrap();
        assert!(max_diff(&ours, &theirs) < 1e-6, "c {c} l {l} k {k}");
    }
}

#[test]
fn other_convolutions_are_left_to_candle() {
    let x = seeded(&[1, 4, 20], 5);
    // a stride, two groups of two, another dtype
    let w = seeded(&[4, 4, 3], 6);
    assert!(
        max_diff(
            &ours(&x, &w, 1, 2, 1, 1, BLOCK_ELEMS),
            &x.conv1d(&w, 1, 2, 1, 1).unwrap()
        ) < 1e-6
    );
    let wg = seeded(&[4, 2, 3], 7);
    assert!(
        max_diff(
            &ours(&x, &wg, 0, 1, 1, 2, BLOCK_ELEMS),
            &x.conv1d(&wg, 0, 1, 1, 2).unwrap()
        ) < 1e-6
    );
    // another dtype than f32 (f64: Accelerate, which every macOS build has, refuses f16 matrix multiplies), where the
    // device has f64 (not Metal)
    let (xd, wd) = (on_test_device(&x), on_test_device(&w));
    if xd.device().supports_dtype(DType::F64) {
        let (xh, wh) = (xd.to_dtype(DType::F64).unwrap(), wd.to_dtype(DType::F64).unwrap());
        assert_eq!(conv1d(&xh, &wh, 0, 1, 1, 1).unwrap().dims(), &[1, 4, 18]);
    }
    // a kernel longer than the padded input is an error
    assert!(conv1d(&xd, &on_test_device(&seeded(&[4, 4, 30], 8)), 0, 1, 1, 1).is_err());
}
