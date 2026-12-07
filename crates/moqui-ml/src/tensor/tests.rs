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
