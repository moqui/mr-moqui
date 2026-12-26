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

//! The facade's own: dtypes and devices map both ways, the operators and scalar arguments give candle's answers, and
//! an engine's error keeps its text.

use super::*;

/// On the test device (either engine).
fn t(values: &[f32], dims: &[usize]) -> Tensor {
    Tensor::from_slice(values, dims, &crate::testdata::test_device()).unwrap()
}

/// On candle's CPU, for what is candle's own (its device, its error texts).
fn cpu(values: &[f32], dims: &[usize]) -> Tensor {
    Tensor::from_slice(values, dims, &Device::Cpu).unwrap()
}

#[test]
fn dtypes_map_both_ways_by_name() {
    for dtype in [
        DType::U8,
        DType::U32,
        DType::I16,
        DType::I32,
        DType::I64,
        DType::BF16,
        DType::F16,
        DType::F32,
        DType::F64,
        DType::F8E4M3,
        DType::F6E2M3,
        DType::F6E3M2,
        DType::F4,
        DType::F8E8M0,
    ] {
        assert_eq!(DType::from_candle(dtype.to_candle()).unwrap(), dtype);
        assert_eq!(dtype.as_str().parse::<DType>().unwrap(), dtype);
        assert_eq!(dtype.size_in_bytes(), dtype.to_candle().size_in_bytes());
    }
    assert!(DType::BF16.is_float() && DType::I64.is_int() && !DType::U8.is_float());
    assert_eq!(<f32 as WithDType>::dtype(), DType::F32);
    assert!("f31".parse::<DType>().is_err());
}

#[test]
fn the_cpu_is_one_device() {
    let x = cpu(&[1.0, 2.0], &[2]);
    assert!(x.device().is_cpu() && x.device().same_device(&Device::Cpu));
    assert!(matches!(Device::from_candle(&candle_core::Device::Cpu), Device::Cpu));
    assert!(Device::Cpu.as_candle().is_some_and(candle_core::Device::is_cpu));
    assert!(!Device::Cpu.is_cuda() && !Device::Cpu.is_metal());
}

#[test]
fn operators_and_scalars_give_candles_answers() {
    let a = t(&[1.0, -2.0, 3.0, -4.0], &[2, 2]);
    let b = t(&[0.5, 0.5, 2.0, 2.0], &[2, 2]);
    assert_eq!((&a + &b).unwrap().to_vec2::<f32>().unwrap(), [[1.5, -1.5], [5.0, -2.0]]);
    assert_eq!(
        (&a * 2.0).unwrap().to_vec2::<f32>().unwrap(),
        [[2.0, -4.0], [6.0, -8.0]]
    );
    assert_eq!(
        (a.clone() / 2.0)
            .unwrap()
            .flatten_all()
            .unwrap()
            .to_vec1::<f32>()
            .unwrap(),
        [0.5, -1.0, 1.5, -2.0]
    );
    assert_eq!(
        (&a - b.clone()).unwrap().to_vec2::<f32>().unwrap(),
        [[0.5, -2.5], [1.0, -6.0]]
    );
    assert_eq!(
        a.maximum(0f32).unwrap().to_vec2::<f32>().unwrap(),
        [[1.0, 0.0], [3.0, 0.0]]
    );
    assert_eq!(
        a.clamp(-1f32, 1f32).unwrap().to_vec2::<f32>().unwrap(),
        [[1.0, -1.0], [1.0, -1.0]]
    );
    assert_eq!(a.gt(0f64).unwrap().to_vec2::<u8>().unwrap(), [[1, 0], [1, 0]]);
    assert_eq!(a.ge(&b).unwrap().to_vec2::<u8>().unwrap(), [[1, 0], [1, 0]]);
    let mask = a.gt(0f64).unwrap();
    let picked = mask.where_cond(&a, &b).unwrap();
    assert_eq!(picked.to_vec2::<f32>().unwrap(), [[1.0, 0.5], [3.0, 2.0]]);
}

#[test]
fn an_engines_error_keeps_its_text() {
    let a = cpu(&[1.0, 2.0, 3.0], &[3]);
    let b = cpu(&[1.0, 2.0], &[2]);
    let ours = a.add(&b).unwrap_err().to_string();
    let candles = a
        .as_candle()
        .unwrap()
        .add(b.as_candle().unwrap())
        .unwrap_err()
        .to_string();
    assert_eq!(ours, candles);
    let wrong = a.narrow(0, 2, 5).unwrap_err().to_string();
    assert_eq!(wrong, a.as_candle().unwrap().narrow(0, 2, 5).unwrap_err().to_string());
    assert_eq!(
        Error::msg("shapes do not broadcast").to_string(),
        "shapes do not broadcast"
    );
}

#[test]
fn shapes_take_holes_and_dims_from_the_end() {
    let x = Tensor::arange(0f32, 12.0, &crate::testdata::test_device()).unwrap();
    let r = x.reshape((2, (), 3)).unwrap();
    assert_eq!(r.dims(), [2, 2, 3]);
    assert_eq!(r.dim(D::Minus1).unwrap(), 3);
    assert_eq!(r.sum_keepdim(D::Minus1).unwrap().dims(), [2, 2, 1]);
    assert_eq!(r.dims3().unwrap(), (2, 2, 3));
    assert!(r.dims2().is_err());
    let parts = [r.clone(), r.clone()];
    assert_eq!(Tensor::cat(&parts, 0).unwrap().dims(), [4, 2, 3]);
    assert_eq!(Tensor::stack(&parts, 0).unwrap().dims(), [2, 2, 2, 3]);
}

#[test]
fn safetensors_round_trip() {
    let dir = std::env::temp_dir().join(format!("moqui-ml-tensor-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("w.safetensors");
    let w = t(&[1.0, 2.0, 3.0, 4.0], &[2, 2]);
    save_safetensors(&std::collections::HashMap::from([("w", w)]), &path).unwrap();
    let read = candle_core::safetensors::load(&path, &candle_core::Device::Cpu).unwrap();
    assert_eq!(read["w"].to_vec2::<f32>().unwrap(), [[1.0, 2.0], [3.0, 4.0]]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An index by no ids is empty without the table leaving its device, and on candle's CUDA i32 ids index the table
/// where it is (they are widened, the table not copied to the host).
#[test]
fn an_index_by_no_ids_or_i32_ids_keeps_the_table_where_it_is() {
    let device = crate::testdata::test_device();
    let table = t(&[0.0, 1.0, 2.0, 3.0, 4.0, 5.0], &[3, 2]);
    let none = Tensor::from_slice(&[] as &[i64], &[0], &device).unwrap();
    let picked = table.index_select(&none, 0).unwrap();
    assert_eq!(picked.dims(), &[0, 2]);
    assert!(picked.device().same_device(&device));
    assert_eq!(table.embedding(&none).unwrap().dims(), &[0, 2]);
    // candle's CPU takes no i32 ids (the scripts make theirs i64); its CUDA's and Metal's are widened there
    if device.is_cuda() || device.is_metal() {
        let ids = Tensor::from_slice(&[2i32, 0], &[2], &device).unwrap();
        let picked = table.index_select(&ids, 0).unwrap();
        assert!(picked.device().same_device(&device));
        assert_eq!(picked.to_vec2::<f32>().unwrap(), [[4.0, 5.0], [0.0, 1.0]]);
    }
}

/// A cat with an empty part joins as candle joins: an empty part of another dtype or another size off the cat's dim is
/// refused, not left out unseen.
#[test]
fn a_cat_with_empty_parts_is_held_to_candles_rules() {
    let device = crate::testdata::test_device();
    let a = t(&[1.0, 2.0, 3.0, 4.0], &[2, 2]);
    let empty = Tensor::zeros((0, 2), DType::F32, &device).unwrap();
    let joined = Tensor::cat(&[&empty, &a], 0).unwrap();
    assert_eq!(joined.to_vec2::<f32>().unwrap(), [[1.0, 2.0], [3.0, 4.0]]);
    let wide = Tensor::zeros((0, 3), DType::F32, &device).unwrap();
    assert!(Tensor::cat(&[&wide, &a], 0).is_err(), "another size off the cat's dim");
    let other = Tensor::zeros((0, 2), DType::F64, &device).unwrap();
    assert!(Tensor::cat(&[&other, &a], 0).is_err(), "another dtype");
}

/// i32 and i16 tensors are made and cast where they are, whole or empty: on candle's CUDA and Metal by their own fills and
/// casts (upstream's #3870 and #4229 and the fork's own, plans/archive/Candle-Upstream.md D), an empty one on Metal through the
/// host; the values are candle's CPU's either way.
#[test]
fn i32_and_i16_tensors_are_made_and_cast_on_their_device() {
    let device = crate::testdata::test_device();
    for dtype in [DType::I32, DType::I16] {
        let ones = Tensor::ones((2, 3), dtype, &device).unwrap();
        assert!(ones.device().same_device(&device));
        assert_eq!(ones.dtype(), dtype);
        assert_eq!(
            ones.to_dtype(DType::F32).unwrap().to_vec2::<f32>().unwrap(),
            [[1.0; 3]; 2]
        );
        let zeros = Tensor::zeros((2, 3), dtype, &device).unwrap();
        assert_eq!(
            zeros.to_dtype(DType::I64).unwrap().to_vec2::<i64>().unwrap(),
            [[0; 3]; 2]
        );
        let x = t(&[-3.0, 0.0, 7.0, 1024.0], &[2, 2]).to_dtype(dtype).unwrap();
        assert_eq!((x.dtype(), x.dims()), (dtype, &[2, 2][..]));
        assert!(x.device().same_device(&device));
        let back = x.t().unwrap().to_dtype(DType::F32).unwrap();
        assert_eq!(back.to_vec2::<f32>().unwrap(), [[-3.0, 7.0], [0.0, 1024.0]]);
        let like = x.ones_like().unwrap();
        assert!(like.device().same_device(&device) && like.dtype() == dtype);
        assert_eq!(
            x.zeros_like()
                .unwrap()
                .to_dtype(DType::I64)
                .unwrap()
                .to_vec2::<i64>()
                .unwrap(),
            [[0; 2]; 2]
        );
        assert_eq!(
            like.to_dtype(DType::I64).unwrap().to_vec2::<i64>().unwrap(),
            [[1; 2]; 2]
        );
        let empty = Tensor::zeros((0, 3), dtype, &device).unwrap();
        assert_eq!(empty.to_dtype(DType::F32).unwrap().dims(), &[0, 3]);
        assert_eq!(Tensor::ones((0, 3), dtype, &device).unwrap().dims(), &[0, 3]);
    }
    assert_eq!(
        Tensor::full(5i32, (2,), &device).unwrap().to_vec1::<i32>().unwrap(),
        [5, 5]
    );
    let ids = Tensor::from_slice(&[1i16, 0], &[2], &device).unwrap();
    let table = t(&[0.0, 1.0, 2.0, 3.0], &[2, 2]);
    if !device.is_cpu() {
        assert_eq!(
            table.index_select(&ids, 0).unwrap().to_vec2::<f32>().unwrap(),
            [[2.0, 3.0], [0.0, 1.0]]
        );
    }
}
