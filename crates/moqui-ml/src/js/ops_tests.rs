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

//! Every `ec.ml` operation against PyTorch: the cases of testdata/js/ops.json (made by testdata/gen/js_ops.py) run as
//! JavaScript over the same inputs, each output compared with what PyTorch computed. Every case runs; the failures are
//! reported together.

use crate::tensor::DType;

use super::convert::dtype_name;
use super::test_util::js;

fn fixture() -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/js/ops.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("testdata/js/ops.json")).expect("JSON")
}

/// A JavaScript expression making the tensor `entry` describes.
fn literal(entry: &serde_json::Value) -> String {
    let data: Vec<String> = entry["data"]
        .as_array()
        .expect("data")
        .iter()
        .map(|v| format!("{}", v.as_f64().expect("a number")))
        .collect();
    let dtype = entry["dtype"].as_str().expect("dtype");
    let array = if dtype == "float32" {
        "Float32Array"
    } else {
        "Float64Array"
    };
    format!(
        "ec.ml.tensor(new {array}([{}]), {{shape: {}, dtype: '{dtype}'}})",
        data.join(","),
        entry["shape"]
    )
}

#[test]
fn every_operation_matches_pytorch() {
    let fx = fixture();
    let tensors = &fx["tensors"];
    let js = js();
    let mut failures = Vec::new();
    let mut compared = 0;
    let cases = fx["cases"].as_array().expect("cases");
    for case in cases {
        let name = case["name"].as_str().unwrap_or("?");
        let mut source = String::from("(() => {\n");
        for (var, key) in case["inputs"].as_object().expect("inputs") {
            let entry = &tensors[key.as_str().expect("a tensor name")];
            source.push_str(&format!("const {var} = {};\n", literal(entry)));
        }
        source.push_str(&format!("return {};\n}})()", case["js"].as_str().expect("js")));
        let value = match js.eval(&source) {
            Ok(v) => v,
            Err(e) => {
                failures.push(format!("{name}: {} threw {e}", case["js"]));
                continue;
            }
        };
        let Some(actual) = js.tensors_of(&value) else {
            failures.push(format!("{name}: {} did not give tensors", case["js"]));
            continue;
        };
        let expected = case["expected"].as_array().expect("expected");
        if actual.len() != expected.len() {
            failures.push(format!("{name}: {} outputs, expected {}", actual.len(), expected.len()));
            continue;
        }
        let (atol, rtol) = crate::testdata::device_tolerance(
            case["atol"].as_f64().unwrap_or(1e-5),
            case["rtol"].as_f64().unwrap_or(1e-4),
            &crate::testdata::test_device(),
        );
        for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
            let shape: Vec<usize> = e["shape"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d.as_u64().unwrap() as usize)
                .collect();
            if a.dims() != shape.as_slice() {
                failures.push(format!("{name}[{i}]: shape {:?}, expected {shape:?}", a.dims()));
                continue;
            }
            let want_dtype = e["dtype"].as_str().unwrap();
            if dtype_name(a.dtype()) != want_dtype {
                failures.push(format!(
                    "{name}[{i}]: dtype {}, expected {want_dtype}",
                    dtype_name(a.dtype())
                ));
                continue;
            }
            // read on the host: a GPU may have no f64 (Metal)
            let got: Vec<f64> = a
                .to_device(&a.device().host())
                .unwrap()
                .to_dtype(DType::F64)
                .unwrap()
                .flatten_all()
                .unwrap()
                .to_vec1()
                .unwrap();
            let want: Vec<f64> = e["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            let bad = got.iter().zip(&want).position(|(g, w)| {
                let d = (g - w).abs();
                !(d <= atol + rtol * w.abs() || (g.is_nan() && w.is_nan()) || g == w)
            });
            compared += 1;
            if let Some(j) = bad {
                failures.push(format!(
                    "{name}[{i}]: element {j} is {} against {} ({})",
                    got[j], want[j], case["js"]
                ));
            }
        }
    }
    assert!(
        cases.len() >= 170 && compared >= cases.len(),
        "{compared} outputs of {} cases compared",
        cases.len()
    );
    assert!(
        failures.is_empty(),
        "{} of {} cases failed:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}
