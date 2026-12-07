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

//! topk, sort, the triangles and round on small hand-checked values; PyTorch's own are in the `ec.ml` fixture tests.

use crate::tensor::Tensor;

use super::*;
use crate::testdata::test_device;

fn t(v: &[f32], shape: &[usize]) -> Tensor {
    Tensor::from_vec(v.to_vec(), shape, &test_device()).unwrap()
}

#[test]
fn topk_and_sort_along_a_middle_dim_give_values_and_int64_indices() {
    let x = t(&[3.0, 1.0, 4.0, 1.5, 9.0, 2.0], &[1, 3, 2]);
    let (v, i) = topk(&x, 2, 1, true, true).unwrap();
    assert_eq!(v.dims(), &[1, 2, 2]);
    assert_eq!(
        v.flatten_all().unwrap().to_vec1::<f32>().unwrap(),
        vec![9.0, 2.0, 4.0, 1.5]
    );
    assert_eq!(i.flatten_all().unwrap().to_vec1::<i64>().unwrap(), vec![2, 2, 1, 1]);
    let (s, si) = sort(&x, -2, false).unwrap();
    assert_eq!(
        s.flatten_all().unwrap().to_vec1::<f32>().unwrap(),
        vec![3.0, 1.0, 4.0, 1.5, 9.0, 2.0]
    );
    assert_eq!(
        si.flatten_all().unwrap().to_vec1::<i64>().unwrap(),
        vec![0, 0, 1, 1, 2, 2]
    );
    assert!(topk(&x, 4, 1, true, true).is_err());
}

#[test]
#[ignore = "needs a Metal device: cargo test -p moqui-ml --features metal -- --ignored"]
fn topk_and_sort_run_on_metal() {
    // As the other Metal tests: a build without the metal feature (or a machine without the GPU) has nothing to run.
    let Ok(metal) = crate::device::device(crate::device::Engine::Candle, crate::device::DeviceKind::Metal(0)) else {
        return;
    };
    let cpu = t(&[3.0, 1.0, 4.0, 1.5, 9.0, 2.0], &[1, 3, 2]);
    for dtype in [DType::F32, DType::BF16] {
        let x = cpu.to_dtype(dtype).unwrap().to_device(&metal).unwrap();
        let (v, i) = topk(&x, 2, 1, true, true).unwrap();
        assert!(v.device().is_metal() && i.device().is_metal());
        assert_eq!(v.dtype(), dtype);
        assert_eq!(
            v.to_dtype(DType::F32)
                .unwrap()
                .flatten_all()
                .unwrap()
                .to_vec1::<f32>()
                .unwrap(),
            vec![9.0, 2.0, 4.0, 1.5]
        );
        assert_eq!(i.flatten_all().unwrap().to_vec1::<i64>().unwrap(), vec![2, 2, 1, 1]);
        let (s, si) = sort(&x.flatten_all().unwrap(), 0, true).unwrap();
        assert_eq!(
            s.to_dtype(DType::F32).unwrap().to_vec1::<f32>().unwrap(),
            vec![9.0, 4.0, 3.0, 2.0, 1.5, 1.0]
        );
        assert_eq!(si.to_vec1::<i64>().unwrap(), vec![4, 2, 0, 5, 3, 1]);
    }
}

#[test]
fn nan_sorts_above_every_number() {
    let x = t(&[1.0, f32::NAN, -2.0], &[3]);
    let (_, i) = sort(&x, 0, true).unwrap();
    assert_eq!(i.to_vec1::<i64>().unwrap(), vec![1, 0, 2]);
}

#[test]
fn triangles_and_ties_to_even() {
    let x = Tensor::ones((3, 3), crate::tensor::DType::F32, &test_device()).unwrap();
    let lower = triangle(&x, 0, false).unwrap().to_vec2::<f32>().unwrap();
    assert_eq!(
        lower,
        vec![vec![1.0, 0.0, 0.0], vec![1.0, 1.0, 0.0], vec![1.0, 1.0, 1.0]]
    );
    let upper = triangle(&x, 1, true).unwrap().to_vec2::<f32>().unwrap();
    assert_eq!(
        upper,
        vec![vec![0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0], vec![0.0, 0.0, 0.0]]
    );
    let r = round_half_even(&t(&[0.5, 1.5, 2.5, -0.5, 2.6], &[5])).unwrap();
    assert_eq!(r.to_vec1::<f32>().unwrap(), vec![0.0, 2.0, 2.0, -0.0, 3.0]);
}
