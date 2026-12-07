//! SnakeBeta's loop against its definition composed from candle's operations, with log-scale and plain parameters,
//! small and parallel sizes, a strided input and the composed path for other dtypes.

use crate::tensor::{DType, Tensor};

use super::*;
use crate::testdata::test_device;

fn seeded(shape: &[usize], seed: u64) -> Tensor {
    let n: usize = shape.iter().product();
    let mut s = seed;
    let data: Vec<f32> = (0..n)
        .map(|_| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (((s >> 40) as f32) / ((1u64 << 24) as f32) - 0.5) * 4.0
        })
        .collect();
    Tensor::from_vec(data, shape, &test_device()).unwrap()
}

/// `x + sin(x * exp(alpha))^2 / (exp(beta) + 1e-9)` by candle's operations.
fn by_definition(x: &Tensor, alpha: &Tensor, beta: &Tensor) -> Tensor {
    let c = alpha.elem_count();
    let a = alpha.exp().unwrap().reshape((1, c, 1)).unwrap();
    let b = beta
        .exp()
        .unwrap()
        .affine(1.0, 1e-9)
        .unwrap()
        .reshape((1, c, 1))
        .unwrap();
    let s = x.broadcast_mul(&a).unwrap().sin().unwrap().sqr().unwrap();
    x.add(&s.broadcast_div(&b).unwrap()).unwrap()
}

fn max_diff(a: &Tensor, b: &Tensor) -> f32 {
    let a = a.to_dtype(DType::F32).unwrap();
    let b = b.to_dtype(DType::F32).unwrap();
    a.sub(&b)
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
fn it_is_its_definition() {
    for shape in [[1, 3, 10], [2, 8, 5000]] {
        let x = seeded(&shape, 1);
        let alpha = seeded(&[shape[1]], 2).affine(0.25, 0.0).unwrap();
        let beta = seeded(&[shape[1]], 3).affine(0.25, 0.0).unwrap();
        let ours = snake_beta(&x, &alpha, &beta, &SnakeOptions::default()).unwrap();
        assert!(max_diff(&ours, &by_definition(&x, &alpha, &beta)) < 1e-5, "{shape:?}");
    }
}

#[test]
fn plain_parameters_strides_and_other_dtypes() {
    let x = seeded(&[2, 4, 6], 4);
    let alpha = seeded(&[4], 5).affine(0.25, 0.0).unwrap();
    let beta = seeded(&[4], 6).affine(0.25, 0.0).unwrap();
    let expected = by_definition(&x, &alpha, &beta);
    let plain = SnakeOptions {
        logscale: false,
        eps: 1e-9,
    };
    let (a, b) = (alpha.exp().unwrap(), beta.exp().unwrap());
    assert!(max_diff(&snake_beta(&x, &a, &b, &plain).unwrap(), &expected) < 1e-5);
    // a strided view: (2, 6, 4) transposed to (2, 4, 6)
    let xt = x
        .transpose(1, 2)
        .unwrap()
        .contiguous()
        .unwrap()
        .transpose(1, 2)
        .unwrap();
    assert!(
        max_diff(
            &snake_beta(&xt, &alpha, &beta, &SnakeOptions::default()).unwrap(),
            &expected
        ) < 1e-5
    );
    // f64 where the device has it (not Metal)
    if x.device().supports_dtype(DType::F64) {
        let x64 = x.to_dtype(DType::F64).unwrap();
        assert!(
            max_diff(
                &snake_beta(&x64, &alpha, &beta, &SnakeOptions::default()).unwrap(),
                &expected
            ) < 1e-5
        );
    }
    let x16 = x.to_dtype(DType::F16).unwrap();
    let half = snake_beta(&x16, &alpha, &beta, &SnakeOptions::default()).unwrap();
    assert_eq!(half.dtype(), DType::F16);
    assert!(max_diff(&half, &expected) < 2e-2);
    assert!(snake_beta(&x, &seeded(&[3], 7), &beta, &SnakeOptions::default()).is_err());
    assert!(snake_beta(&seeded(&[4], 8), &alpha, &beta, &SnakeOptions::default()).is_err());
}
