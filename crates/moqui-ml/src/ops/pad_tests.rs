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

//! The pad modes on one short row; PyTorch's own are in the `ec.ml` fixture tests.

use crate::tensor::Tensor;

use super::*;
use crate::testdata::test_device;

#[test]
fn each_mode_fills_as_pytorch_does() {
    let x = Tensor::new(&[[1f32, 2.0, 3.0]], &test_device()).unwrap();
    let row = |kind, pads: &[i64]| pad(&x, pads, kind).unwrap().to_vec2::<f32>().unwrap().remove(0);
    assert_eq!(row(PadKind::Reflect, &[2, 2]), vec![3.0, 2.0, 1.0, 2.0, 3.0, 2.0, 1.0]);
    assert_eq!(row(PadKind::Replicate, &[1, 2]), vec![1.0, 1.0, 2.0, 3.0, 3.0, 3.0]);
    assert_eq!(row(PadKind::Circular, &[1, 1]), vec![3.0, 1.0, 2.0, 3.0, 1.0]);
    assert_eq!(row(PadKind::Constant(7.0), &[1, -1]), vec![7.0, 1.0, 2.0]);
    assert!(pad(&x, &[3, 0], PadKind::Reflect).is_err());
}
