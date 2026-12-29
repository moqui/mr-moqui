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

use super::*;

/// A file of `junk` bytes, then a table of 5 rows of 64 values quantized as `dtype`; and the rows as dequantized.
fn table_file(name: &str, dtype: GgmlDType, junk: usize) -> (PathBuf, Vec<Vec<f32>>) {
    let values: Vec<f32> = (0..5 * 64).map(|i| ((i * 37 % 101) as f32 - 50.0) / 7.0).collect();
    let src = candle_core::Tensor::from_vec(values, (5, 64), &candle_core::Device::Cpu).unwrap();
    let q = QTensor::quantize(&src, dtype).unwrap();
    let want = q
        .dequantize(&candle_core::Device::Cpu)
        .unwrap()
        .to_vec2::<f32>()
        .unwrap();
    let mut bytes = vec![0xabu8; junk];
    bytes.extend(q.data().unwrap().iter());
    let path = std::env::temp_dir().join(format!("moqui-ml-engram-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    (path, want)
}

#[test]
fn gathers_rows_in_the_order_asked() {
    for dtype in [GgmlDType::Q8_0, GgmlDType::IQ4NL, GgmlDType::F16] {
        let (path, want) = table_file(&format!("{dtype:?}"), dtype, 100);
        let table = EngramTable::from_parts(&path, File::open(&path).unwrap(), 100, dtype, 64, 5).unwrap();
        let got = table
            .gather(&[3, 0, 3, 4], &Device::Cpu)
            .unwrap()
            .to_vec2::<f32>()
            .unwrap();
        assert_eq!(
            got,
            vec![want[3].clone(), want[0].clone(), want[3].clone(), want[4].clone()],
            "{dtype:?}"
        );
        std::fs::remove_file(&path).unwrap();
    }
}

#[test]
fn refuses_a_row_past_the_end() {
    let (path, _) = table_file("past-end", GgmlDType::Q8_0, 0);
    let table = EngramTable::from_parts(&path, File::open(&path).unwrap(), 0, GgmlDType::Q8_0, 64, 5).unwrap();
    let err = table.gather(&[5], &Device::Cpu).unwrap_err().to_string();
    assert!(err.contains("row 5 of a table of 5 rows"), "{err}");
    std::fs::remove_file(&path).unwrap();
}

#[cfg(feature = "vulkan")]
#[test]
fn vulkan_gathers_match_cpu_with_and_without_repeated_rows() {
    let gpu = crate::testdata::test_device();
    if !gpu.is_vulkan() {
        return;
    }
    let count = 64;
    for (dtype, cols) in [(GgmlDType::BF16, 1024), (GgmlDType::F16, 1024), (GgmlDType::Q8_0, 128)] {
        let values: Vec<f32> = (0..count * cols)
            .map(|i| ((i * 37 % 101) as f32 - 50.0) / 7.0)
            .collect();
        let src = candle_core::Tensor::from_vec(values, (count, cols), &candle_core::Device::Cpu).unwrap();
        let q = QTensor::quantize(&src, dtype).unwrap();
        let path = std::env::temp_dir().join(format!("moqui-ml-engram-{}-gpu-{dtype:?}", std::process::id()));
        std::fs::write(&path, q.data().unwrap().as_ref()).unwrap();
        let table = EngramTable::from_parts(&path, File::open(&path).unwrap(), 0, dtype, cols, count as u64).unwrap();
        for distinct in [1, 7, 64] {
            let ids: Vec<u64> = (0..64).map(|i| (i * 19 + 3) % distinct).collect();
            let want = table.gather(&ids, &Device::Cpu).unwrap().to_vec2::<f32>().unwrap();
            let got = table.gather(&ids, &gpu).unwrap();
            assert!(got.device().same_device(&gpu));
            assert_eq!(got.to_vec2::<f32>().unwrap(), want, "{dtype:?}, {distinct} unique rows");
        }
        std::fs::remove_file(&path).unwrap();
    }
}
