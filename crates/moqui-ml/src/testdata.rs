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

//! The tests' fixtures (plans/Machine-Learning.md §4): arrays PyTorch, torchaudio, librosa and transformers computed
//! once by the scripts in `testdata/gen`, read from `testdata/<area>/data.bin` (little-endian f32) at the offset and
//! with the shape `testdata/<area>/manifest.json` gives each.

use std::path::PathBuf;

use crate::device::{DeviceKind, Engine};
use crate::tensor::{DType, Device, Tensor};

/// The engine the engine-neutral tests run on: `MOQUI_ML_TEST_ENGINE` (`candle`, the default, or `burn`), so one test
/// checks both (plans/ML-Burn-Engine.md §3, B2).
pub fn test_engine() -> Engine {
    match std::env::var("MOQUI_ML_TEST_ENGINE") {
        Ok(name) if !name.trim().is_empty() => name.parse().unwrap_or_else(|e| panic!("MOQUI_ML_TEST_ENGINE: {e}")),
        _ => Engine::Candle,
    }
}

/// The device those tests run on: `MOQUI_ML_TEST_DEVICE` (`cpu`, the default, or `cuda`, `vulkan`, `metal`, `auto`) of
/// [`test_engine`].
pub fn test_device() -> Device {
    let name = std::env::var("MOQUI_ML_TEST_DEVICE").unwrap_or_else(|_| "cpu".to_string());
    let kind = DeviceKind::parse(&name).unwrap_or_else(|e| panic!("MOQUI_ML_TEST_DEVICE: {e}"));
    crate::device::device(test_engine(), kind).unwrap_or_else(|e| panic!("the test device: {e}"))
}

/// A test's tolerances widened for what `device` computes less exactly: Burn's CUDA multiplies f32 matrices in TF32
/// (a 10-bit mantissa, about 1e-3 relative, plans/ML-Burn-Engine.md §5, open point 5), so its floor is 2e-3 absolute and
/// relative; every other device keeps the test's own.
pub fn device_tolerance(atol: f64, rtol: f64, device: &Device) -> (f64, f64) {
    if device.engine() == Engine::Burn && device.is_cuda() {
        (atol.max(2e-3), rtol.max(2e-3))
    } else {
        (atol, rtol)
    }
}

pub fn dir(area: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata").join(area)
}

pub fn manifest(area: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(dir(area).join("manifest.json")).expect("the fixture's manifest");
    serde_json::from_str(&text).expect("the manifest is JSON")
}

/// A fixture array and its shape.
pub fn array(area: &str, name: &str) -> (Vec<f32>, Vec<usize>) {
    let entry = &manifest(area)[name];
    let shape: Vec<usize> = entry["shape"]
        .as_array()
        .unwrap_or_else(|| panic!("{area}/{name} is an array in the manifest"))
        .iter()
        .map(|d| d.as_u64().expect("a dim") as usize)
        .collect();
    let offset = entry["offset"].as_u64().expect("an offset") as usize;
    let count: usize = shape.iter().product();
    let bytes = std::fs::read(dir(area).join("data.bin")).expect("the fixture's data");
    let (words, _) = bytes.as_chunks::<4>();
    let data: Vec<f32> = words[offset..offset + count]
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    (data, shape)
}

/// A fixture tensor on the test device ([`test_device`]), so the tests built on fixtures check either engine.
pub fn tensor(area: &str, name: &str) -> Tensor {
    let (data, shape) = array(area, name);
    Tensor::from_vec(data, shape, &test_device()).expect("a fixture tensor")
}

/// `t` (made on candle's CPU) on the test device: through the host when that is Burn's.
pub fn on_test_device(t: &Tensor) -> Tensor {
    t.to_any_device(&test_device()).expect("the tensor on the test device")
}

/// Fails unless `actual` has `expected`'s shape and every element is within `atol + rtol * |expected|`.
/// The tolerances are widened by [`device_tolerance`] for `actual`'s device.
pub fn assert_close(actual: &Tensor, expected: &Tensor, atol: f32, rtol: f32, what: &str) {
    assert_eq!(actual.dims(), expected.dims(), "{what}: shape");
    let (atol, rtol) = device_tolerance(f64::from(atol), f64::from(rtol), &actual.device());
    let (atol, rtol) = (atol as f32, rtol as f32);
    let a: Vec<f32> = actual
        .to_dtype(DType::F32)
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1()
        .unwrap();
    let e: Vec<f32> = expected
        .to_dtype(DType::F32)
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1()
        .unwrap();
    let bad = a
        .iter()
        .zip(&e)
        .position(|(x, y)| (x - y).abs().is_nan() || (x - y).abs() > atol + rtol * y.abs());
    if let Some(i) = bad {
        panic!(
            "{what}: element {i} is {} against {} (atol {atol}, rtol {rtol})",
            a[i], e[i]
        );
    }
}
