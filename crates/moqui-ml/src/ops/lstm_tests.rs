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

//! An LSTM's shapes and its state carried across calls; PyTorch's numbers are in the `ec.ml` fixture tests.

use crate::tensor::{DType, Tensor};

use super::*;
use crate::testdata::{test_device, tf32_atol};

fn cell(input: usize, hidden: usize) -> LstmCell {
    LstmCell {
        weight_ih: Tensor::randn(0f32, 0.3, (4 * hidden, input), &test_device()).unwrap(),
        weight_hh: Tensor::randn(0f32, 0.3, (4 * hidden, hidden), &test_device()).unwrap(),
        bias: Some(Tensor::zeros(4 * hidden, DType::F32, &test_device()).unwrap()),
    }
}

#[test]
fn two_steps_in_one_call_equal_two_calls_with_the_state() {
    let lstm = Lstm {
        layers: vec![vec![cell(3, 4)], vec![cell(4, 4)]],
        hidden: 4,
        batch_first: true,
    };
    let x = Tensor::randn(0f32, 1.0, (2, 2, 3), &test_device()).unwrap();
    let whole = lstm.forward(&x, None).unwrap();
    assert_eq!(whole.output.dims(), &[2, 2, 4]);
    assert_eq!(whole.h.dims(), &[2, 2, 4]);
    let first = lstm.forward(&x.narrow(1, 0, 1).unwrap(), None).unwrap();
    let second = lstm
        .forward(&x.narrow(1, 1, 1).unwrap(), Some((&first.h, &first.c)))
        .unwrap();
    let d = whole
        .h
        .sub(&second.h)
        .unwrap()
        .abs()
        .unwrap()
        .max_all()
        .unwrap()
        .to_scalar::<f32>()
        .unwrap();
    assert!(d < tf32_atol(1e-5, &test_device()), "{d}");
}
