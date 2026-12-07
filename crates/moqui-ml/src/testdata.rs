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

use crate::tensor::{DType, Device, Tensor};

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

pub fn tensor(area: &str, name: &str) -> Tensor {
    let (data, shape) = array(area, name);
    Tensor::from_vec(data, shape, &Device::Cpu).expect("a fixture tensor")
}

/// Fails unless `actual` has `expected`'s shape and every element is within `atol + rtol * |expected|`.
pub fn assert_close(actual: &Tensor, expected: &Tensor, atol: f32, rtol: f32, what: &str) {
    assert_eq!(actual.dims(), expected.dims(), "{what}: shape");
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
