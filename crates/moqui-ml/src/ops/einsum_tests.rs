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

//! einsum against matmul, transpose and sums; PyTorch's own are in the `ec.ml` fixture tests.

use crate::tensor::Tensor;

use super::*;
use crate::testdata::{test_device, tf32_atol};

fn close(a: &Tensor, b: &Tensor) {
    let d = a
        .sub(b)
        .unwrap()
        .abs()
        .unwrap()
        .max_all()
        .unwrap()
        .to_scalar::<f32>()
        .unwrap();
    assert!(d < tf32_atol(1e-5, &a.device()), "differ by {d}");
}

#[test]
fn contractions_match_matmul_and_reductions() {
    let a = Tensor::randn(0f32, 1.0, (2, 3, 4), &test_device()).unwrap();
    let b = Tensor::randn(0f32, 1.0, (2, 4, 5), &test_device()).unwrap();
    close(
        &einsum("bij,bjk->bik", &[a.clone(), b.clone()]).unwrap(),
        &a.matmul(&b).unwrap(),
    );
    close(
        &einsum("...ij,...jk", &[a.clone(), b.clone()]).unwrap(),
        &a.matmul(&b).unwrap(),
    );
    close(
        &einsum("bij->bji", std::slice::from_ref(&a)).unwrap(),
        &a.transpose(1, 2).unwrap(),
    );
    close(
        &einsum("bij->", std::slice::from_ref(&a)).unwrap(),
        &a.sum_all().unwrap(),
    );
    let v = Tensor::randn(0f32, 1.0, 3, &test_device()).unwrap();
    let w = Tensor::randn(0f32, 1.0, 4, &test_device()).unwrap();
    let outer = einsum("i,j->ij", &[v.clone(), w.clone()]).unwrap();
    close(
        &outer,
        &v.unsqueeze(1).unwrap().matmul(&w.unsqueeze(0).unwrap()).unwrap(),
    );
}

#[test]
fn bad_equations_are_named() {
    let a = Tensor::zeros((2, 2), crate::tensor::DType::F32, &test_device()).unwrap();
    let err = einsum("ii->i", std::slice::from_ref(&a)).unwrap_err().to_string();
    assert!(err.contains("diagonals"), "{err}");
    let err = einsum("ijk->i", &[a]).unwrap_err().to_string();
    assert!(err.contains("einsum 'ijk->i'") && err.contains("[2, 2]"), "{err}");
}
