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

//! Weights: a safetensors file the reference writer made (testdata/gen/weights.py), sharded checkpoints and GGUF files
//! written here, the cache's sharing and identity, and the refusals.

use std::collections::HashMap;
use std::path::PathBuf;

use candle_core::quantized::gguf_file::{self, Value};
use candle_core::quantized::{GgmlDType, QMatMul, QTensor};

use super::*;
use crate::ops::linear::{Linear, LinearWeight};
use crate::tensor::{save_safetensors, DType, Device, Tensor};
use crate::testdata::{assert_close, dir};

/// candle's tensor of a facade one, for candle's GGUF writer.
fn candle(t: &Tensor) -> &candle_core::Tensor {
    t.as_candle().expect("the tests make candle tensors")
}

/// A fresh directory under the system's temporary one, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("moqui-ml-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A load on the test device (either engine).
fn test_opts() -> LoadOptions {
    LoadOptions {
        device: crate::testdata::test_device(),
        ..Default::default()
    }
}

fn tiny() -> PathBuf {
    dir("weights").join("tiny.safetensors")
}

fn values(t: &Tensor) -> Vec<f32> {
    t.to_dtype(DType::F32)
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1()
        .unwrap()
}

#[test]
fn reads_the_reference_writers_file_at_f32() {
    let sd = load(&[tiny()], &test_opts()).unwrap();
    assert_eq!(sd.format(), Format::Safetensors);
    // f32 on a CPU; a GPU keeps the file's own (bf16, f16 and f32 here) where it computes in them, f32 where it does
    // not (bf16 on NVIDIA's Vulkan)
    let device = crate::testdata::test_device();
    let cpu = device.is_cpu();
    if cpu {
        assert_eq!(sd.dtype(), DType::F32);
    }
    assert_eq!(
        sd.keys(),
        [
            "model.layers.0.bias",
            "model.layers.0.weight",
            "model.norm.weight",
            "model.position_ids"
        ]
    );
    let w = sd.get("model.layers.0.weight").unwrap();
    let file_dtype = if cpu || !device.supports_dtype(DType::BF16) {
        DType::F32
    } else {
        DType::BF16
    };
    assert_eq!((w.dims(), w.dtype()), ([2usize, 3].as_slice(), file_dtype));
    assert_eq!(values(&w), [0.5, -1.25, 3.0, 2.0, -0.125, 1024.0]);
    assert_eq!(values(&sd.get("model.layers.0.bias").unwrap()), [1.5, -2.5]);
    let ids = sd.get("model.position_ids").unwrap();
    assert_eq!(ids.dtype(), DType::I64, "integer tensors keep their dtype");
    assert_eq!(sd.meta()["format"], "pt");
    assert_eq!(sd.meta_value("source").unwrap(), "gen/weights.py");
}

#[test]
fn a_prefix_view_reads_by_the_short_names() {
    let sd = load(&[tiny()], &test_opts()).unwrap();
    let layer = sd.prefix("model.layers.0");
    assert_eq!(layer.keys(), ["bias", "weight"]);
    assert!(layer.has("weight") && !layer.has("model.norm.weight"));
    assert_eq!(sd.prefix("model").prefix("layers.0.").keys(), ["bias", "weight"]);
    let err = layer.get("gamma").unwrap_err().to_string();
    assert_eq!(err, "no tensor named 'model.layers.0.gamma'");
    assert!(layer.same_load(&sd));
}

#[test]
fn loads_at_a_requested_dtype_as_a_separate_copy() {
    let f32s = load(&[tiny()], &test_opts()).unwrap();
    let half = crate::testdata::half_dtype(&crate::testdata::test_device());
    let opts = LoadOptions {
        dtype: Some(half),
        ..test_opts()
    };
    let halves = load(&[tiny()], &opts).unwrap();
    assert_eq!(halves.get("model.norm.weight").unwrap().dtype(), half);
    assert!(!halves.same_load(&f32s));
    assert!(
        load(&[tiny()], &opts).unwrap().same_load(&halves),
        "a second load of the same files is shared"
    );
}

#[test]
fn shards_are_read_through_their_index() {
    let scratch = Scratch::new("shards");
    let d = &scratch.0;
    let a = Tensor::new(&[[1f32, 2.0], [3.0, 4.0]], &Device::Cpu).unwrap();
    let b = Tensor::new(&[5f32, 6.0, 7.0], &Device::Cpu).unwrap();
    save_safetensors(
        &HashMap::from([("a.weight", a.clone())]),
        d.join("model-00001-of-00002.safetensors"),
    )
    .unwrap();
    save_safetensors(
        &HashMap::from([("b.weight", b)]),
        d.join("model-00002-of-00002.safetensors"),
    )
    .unwrap();
    let index = serde_json::json!({
        "metadata": {"total_size": 28},
        "weight_map": {"a.weight": "model-00001-of-00002.safetensors", "b.weight": "model-00002-of-00002.safetensors"}
    });
    let index_path = d.join("model.safetensors.index.json");
    std::fs::write(&index_path, index.to_string()).unwrap();
    let sd = load(std::slice::from_ref(&index_path), &test_opts()).unwrap();
    assert_eq!(sd.keys(), ["a.weight", "b.weight"]);
    assert_eq!(sd.files().len(), 2);
    assert_close(&sd.get("a.weight").unwrap(), &a, 0.0, 0.0, "shard a");
    assert_eq!(sd.size_in_bytes(), 7 * 4);

    assert!(sd
        .files()
        .iter()
        .all(|f| f.is_absolute() && *f == f.canonicalize().unwrap()));

    for bad in [
        "../elsewhere.safetensors",
        "C:model.safetensors",
        "/abs/model.safetensors",
        "./x.safetensors",
    ] {
        let escape = serde_json::json!({"weight_map": {"a.weight": bad}});
        std::fs::write(&index_path, escape.to_string()).unwrap();
        let err = load(std::slice::from_ref(&index_path), &test_opts())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("is not a plain relative .safetensors path"),
            "{bad}: {err}"
        );
    }
}

#[test]
fn the_cache_shares_frees_and_sees_a_changed_file() {
    let scratch = Scratch::new("cache");
    let path = scratch.0.join("model.safetensors");
    let first = Tensor::new(&[1f32, 2.0], &Device::Cpu).unwrap();
    save_safetensors(&HashMap::from([("w", first)]), &path).unwrap();
    let files = [path.clone()];
    let opts = test_opts();
    let one = load(&files, &opts).unwrap();
    let two = load(&files, &opts).unwrap();
    assert!(one.same_load(&two));
    assert!(cache::is_cached(&files, &opts));
    drop((one, two));
    assert!(!cache::is_cached(&files, &opts), "freed when the last holder lets go");

    let held = load(&files, &opts).unwrap();
    let changed = Tensor::new(&[3f32, 4.0, 5.0], &Device::Cpu).unwrap();
    save_safetensors(&HashMap::from([("w", changed)]), &path).unwrap();
    let fresh = load(
        &files,
        &LoadOptions {
            verify: Verify::Sha256,
            ..test_opts()
        },
    )
    .unwrap();
    assert_eq!(values(&fresh.get("w").unwrap()), [3.0, 4.0, 5.0]);
    assert_eq!(
        values(&held.get("w").unwrap()),
        [1.0, 2.0],
        "the old load stays with its holder"
    );
    let again = load(&files, &opts).unwrap();
    assert!(!again.same_load(&held), "a changed header is a new identity");
}

/// `quantize` (D35, D40): on candle's CPU a quantizing load reads nothing up front; a dense linear weight `matmul`
/// takes is q8_0, quantized once from the file and the only copy held; `get` reads the dense tensor and keeps it; a
/// weight whose rows are not whole blocks stays dense; `Hold::File` keeps a table at the file's dtype; and the load is
/// its own, not shared with a dense one.
#[test]
fn quantize_holds_linear_weights_only_at_q8_0_read_at_first_use() {
    let scratch = Scratch::new("quantize");
    let path = scratch.0.join("model.safetensors");
    let w: Vec<f32> = (0..8 * 64).map(|i| ((i * 37 % 101) as f32 - 50.0) / 50.0).collect();
    let odd: Vec<f32> = (0..4 * 33).map(|i| i as f32 / 100.0).collect();
    let emb = Tensor::from_vec(
        (0..4 * 32).map(|i| i as f32 / 8.0).collect::<Vec<f32>>(),
        (4, 32),
        &Device::Cpu,
    )
    .unwrap()
    .to_dtype(DType::BF16)
    .unwrap();
    save_safetensors(
        &HashMap::from([
            ("lin", Tensor::from_vec(w, (8, 64), &Device::Cpu).unwrap()),
            ("odd", Tensor::from_vec(odd, (4, 33), &Device::Cpu).unwrap()),
            ("emb", emb),
        ]),
        &path,
    )
    .unwrap();
    let files = [path.clone()];
    let opts = LoadOptions {
        device: Device::Cpu,
        quantize: Some(Quantize::Q8_0),
        ..Default::default()
    };
    let sd = load(&files, &opts).unwrap();
    let dense = load(
        &files,
        &LoadOptions {
            device: Device::Cpu,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!sd.same_load(&dense), "a quantizing load is its own");
    assert_eq!(sd.quantize(), Some(Quantize::Q8_0));
    assert_eq!(dense.quantize(), None);
    assert_eq!(sd.size_in_bytes(), 0, "nothing read up front");
    assert_eq!(sd.shape("lin").unwrap(), [8, 64], "the shape from the header");
    assert!(
        matches!(dense.matmul("lin").unwrap(), LinearWeight::Dense(_)),
        "not asked: dense"
    );
    let LinearWeight::Quantized(q) = sd.matmul("lin").unwrap() else {
        panic!("quantized")
    };
    let LinearWeight::Quantized(again) = sd.matmul("lin").unwrap() else {
        panic!("quantized")
    };
    let (QMatMul::QTensor(a), QMatMul::QTensor(b)) = (q.as_qmatmul(), again.as_qmatmul()) else {
        panic!("a QTensor")
    };
    assert!(Arc::ptr_eq(a, b), "quantized once, shared");
    assert_eq!(a.dtype(), GgmlDType::Q8_0);
    assert_eq!(sd.size_in_bytes(), 8 * 64 / 32 * 34, "only the q8_0 copy held");
    assert!(sd.is_quantized("lin").unwrap());
    assert!(matches!(sd.weight("lin").unwrap(), Weight::Quantized(_)));
    assert!(
        matches!(sd.matmul("odd").unwrap(), LinearWeight::Dense(_)),
        "33 is not a whole block"
    );
    assert!(!sd.is_quantized("odd").unwrap());
    let x = Tensor::from_vec(
        (0..2 * 64).map(|i| (i as f32 / 64.0).sin()).collect(),
        (2, 64),
        &Device::Cpu,
    )
    .unwrap();
    let want = Linear::new(dense.matmul("lin").unwrap(), None).forward(&x).unwrap();
    let got = Linear::new(sd.matmul("lin").unwrap(), None).forward(&x).unwrap();
    assert_close(&got, &want, 3e-2, 1e-2, "q8_0 against f32");
    // a vector is a row of one, as the dense multiply takes it
    let row = x.narrow(0, 0, 1).unwrap().squeeze(0).unwrap();
    let one = Linear::new(sd.matmul("lin").unwrap(), None).forward(&row).unwrap();
    assert_eq!(one.dims(), [8]);
    assert_close(
        &one,
        &got.narrow(0, 0, 1).unwrap().squeeze(0).unwrap(),
        1e-6,
        1e-6,
        "a vector",
    );
    // get reads the dense tensor exactly; of a weight held quantized, a copy for the call that the load does not keep
    let (lin, kept) = sd.get_kept("lin").unwrap();
    assert_eq!(
        values(&lin),
        values(&dense.get("lin").unwrap()),
        "get is the file's, not a dequantized copy"
    );
    assert!(!kept);
    assert!(sd.held_now("lin").is_empty());
    assert_eq!(
        sd.size_in_bytes(),
        8 * 64 / 32 * 34 + 4 * 33 * 4,
        "still only the q8_0 copy, and odd's f32"
    );
    assert!(
        matches!(sd.weight("lin").unwrap(), Weight::Quantized(_)),
        "as is_quantized says"
    );
    // a tensor no layer took quantized is read once and kept
    let (_, kept) = sd.get_kept("odd").unwrap();
    assert!(kept && sd.held_now("odd").len() == 1);
    // a table held at the file's bf16; get at the load's f32
    assert_eq!(sd.held("emb", Hold::File).unwrap().dtype(), DType::BF16);
    assert_eq!(sd.get_dtype("emb").unwrap(), DType::F32);
    assert_eq!(
        dense.held("emb", Hold::File).unwrap().dtype(),
        DType::F32,
        "a dense load holds f32"
    );
    // the rows of a quantized layer: its blocks copied as they are
    let rows = Linear::new(sd.matmul("lin").unwrap(), None).rows(&[5, 1]).unwrap();
    assert!(matches!(rows.weight, LinearWeight::Quantized(_)));
    let picked = rows.forward(&x).unwrap();
    assert_close(
        &picked.narrow(1, 0, 1).unwrap(),
        &got.narrow(1, 5, 1).unwrap(),
        1e-6,
        1e-6,
        "row 5",
    );
    assert_close(
        &picked.narrow(1, 1, 1).unwrap(),
        &got.narrow(1, 1, 1).unwrap(),
        1e-6,
        1e-6,
        "row 1",
    );
    assert!(
        Linear::new(sd.matmul("lin").unwrap(), None).rows(&[8]).is_err(),
        "past the last row"
    );
}

/// The weights of the quantizing tests: a bf16 matrix with rows of whole blocks, values from a seed.
fn bf16_matrix(rows: usize, cols: usize, seed: usize) -> Tensor {
    let v: Vec<f32> = (0..rows * cols)
        .map(|i| (((i * 7919 + seed * 104729) % 2003) as f32 - 1001.0) / 997.0)
        .collect();
    Tensor::from_vec(v, (rows, cols), &Device::Cpu)
        .unwrap()
        .to_dtype(DType::BF16)
        .unwrap()
}

fn quantizing() -> LoadOptions {
    LoadOptions {
        device: Device::Cpu,
        quantize: Some(Quantize::Q8_0),
        ..Default::default()
    }
}

fn q_tensor(w: LinearWeight) -> Arc<QTensor> {
    let LinearWeight::Quantized(q) = w else {
        panic!("quantized")
    };
    let QMatMul::QTensor(q) = q.as_qmatmul() else {
        panic!("a QTensor")
    };
    Arc::clone(q)
}

/// A weight quantized a few rows at a time, from the file's bf16 bytes or from a dense copy already held, is the
/// same q8_0 as the whole tensor quantized at once; and two threads asking at once share one.
#[test]
fn quantized_in_chunks_is_the_whole_tensors_quantization_made_once() {
    let scratch = Scratch::new("chunks");
    let path = scratch.0.join("model.safetensors");
    // 21 rows of 64: 4 rows a chunk in the tests, the last chunk short
    save_safetensors(
        &HashMap::from([("a", bf16_matrix(21, 64, 1)), ("b", bf16_matrix(21, 64, 2))]),
        &path,
    )
    .unwrap();
    let files = [path.clone()];
    let dense = load(
        &files,
        &LoadOptions {
            device: Device::Cpu,
            ..Default::default()
        },
    )
    .unwrap();
    let whole = |name: &str| {
        QTensor::quantize(candle(&dense.get(name).unwrap()), GgmlDType::Q8_0)
            .unwrap()
            .data()
            .unwrap()
            .into_owned()
    };
    let sd = load(&files, &quantizing()).unwrap();
    // two threads at once: one quantization, one Arc
    let start = std::sync::Barrier::new(2);
    let (one, two) = std::thread::scope(|s| {
        let take = || {
            start.wait();
            q_tensor(sd.matmul("a").unwrap())
        };
        let one = s.spawn(take);
        let two = s.spawn(take);
        (one.join().unwrap(), two.join().unwrap())
    });
    assert!(Arc::ptr_eq(&one, &two), "one quantization, shared");
    assert_eq!(
        one.data().unwrap().as_ref(),
        whole("a").as_slice(),
        "from the file, in chunks"
    );
    assert_eq!(sd.size_in_bytes(), 21 * 64 / 32 * 34);
    // from the bf16 copy a table holds (a tied head)
    assert_eq!(sd.held("b", Hold::File).unwrap().dtype(), DType::BF16);
    let b = q_tensor(sd.matmul("b").unwrap());
    assert_eq!(
        b.data().unwrap().as_ref(),
        whole("b").as_slice(),
        "from the dense copy, in chunks"
    );
    // a matrix not of whole blocks is refused by the chunked quantizer itself
    assert!(safetensors::quantize_rows("odd", Quantize::Q8_0, 2, 33, |_, n| Ok(vec![0.0; n * 33])).is_err());
}

/// A tied output head under `quantize`: the table held at bf16 for its rows and the head made of it at q8_0, both kept;
/// the logits agree with the dense head's.
#[test]
fn a_tied_head_keeps_the_bf16_table_and_the_q8_0_head() {
    let scratch = Scratch::new("tied");
    let path = scratch.0.join("model.safetensors");
    save_safetensors(&HashMap::from([("embed_tokens.weight", bf16_matrix(16, 64, 3))]), &path).unwrap();
    let files = [path.clone()];
    let sd = load(&files, &quantizing()).unwrap();
    let table = sd.held("embed_tokens.weight", Hold::File).unwrap();
    assert_eq!(table.dtype(), DType::BF16);
    let head = Linear::new(sd.matmul("embed_tokens.weight").unwrap(), None);
    assert!(matches!(head.weight, LinearWeight::Quantized(_)));
    assert_eq!(
        sd.size_in_bytes(),
        16 * 64 * 2 + 16 * 64 / 32 * 34,
        "the bf16 table and the q8_0 head"
    );
    assert!(sd.is_quantized("embed_tokens.weight").unwrap());
    assert_eq!(sd.held_now("embed_tokens.weight").len(), 1, "the table");
    let x = Tensor::from_vec(
        (0..2 * 64).map(|i| (i as f32 / 9.0).cos()).collect(),
        (2, 64),
        &Device::Cpu,
    )
    .unwrap();
    let dense = Linear::dense(table.to_dtype(DType::F32).unwrap(), None)
        .forward(&x)
        .unwrap();
    assert_close(
        &head.forward(&x).unwrap(),
        &dense,
        5e-2,
        1e-2,
        "q8_0 head against the table",
    );
    // the table's rows as an embedding gives them at the load's f32 elsewhere (nn.Embedding); get is a copy
    let (got, kept) = sd.get_kept("embed_tokens.weight").unwrap();
    assert_eq!(got.dtype(), DType::F32);
    assert!(!kept);
    assert_eq!(sd.held_now("embed_tokens.weight").len(), 1, "get kept nothing more");
}

/// A quantizing load reads from the file it opened: a file deleted or replaced by a rename since still reads as it
/// was, and a change in place at the same size (its modified time moved) refuses what was not read yet.
#[test]
fn a_lazy_load_reads_the_file_it_opened() {
    let scratch = Scratch::new("pinned");
    let path = scratch.0.join("model.safetensors");
    let t = |v: f32| Tensor::new(&[v, v + 1.0], &Device::Cpu).unwrap();
    let write = |path: &std::path::Path, base: f32| {
        save_safetensors(
            &HashMap::from([("a", t(base)), ("b", t(base + 2.0)), ("c", t(base + 4.0))]),
            path,
        )
        .unwrap();
    };
    write(&path, 1.0);
    let files = [path.clone()];
    // deleted mid-session
    let sd = load(&files, &quantizing()).unwrap();
    assert_eq!(values(&sd.get("a").unwrap()), [1.0, 2.0]);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(values(&sd.get("b").unwrap()), [3.0, 4.0], "a deleted file still reads");
    drop(sd);
    // replaced by a rename: the load reads its own file, a new load the new one
    write(&path, 1.0);
    let sd = load(&files, &quantizing()).unwrap();
    let other = scratch.0.join("other.safetensors");
    write(&other, 11.0);
    // a time of its own: written in the same clock tick, the cache would take it for the same file
    let at = std::fs::metadata(&path).unwrap().modified().unwrap() + std::time::Duration::from_secs(2);
    std::fs::File::options()
        .write(true)
        .open(&other)
        .unwrap()
        .set_modified(at)
        .unwrap();
    std::fs::rename(&other, &path).unwrap();
    assert_eq!(
        values(&sd.get("c").unwrap()),
        [5.0, 6.0],
        "the file opened, not the one renamed in"
    );
    assert_eq!(
        values(&load(&files, &quantizing()).unwrap().get("c").unwrap()),
        [15.0, 16.0]
    );
    // changed in place at the same size: refused by its modified time
    let sd = load(&files, &quantizing()).unwrap();
    assert_eq!(values(&sd.get("a").unwrap()), [11.0, 12.0]);
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let mut changed = bytes.clone();
    let last = changed.len() - 1;
    changed[last] ^= 0x40;
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.write_all(&changed).unwrap();
        f.set_modified(before + std::time::Duration::from_secs(1)).unwrap();
    }
    assert_eq!(
        std::fs::metadata(&path).unwrap().len(),
        bytes.len() as u64,
        "the same size"
    );
    let err = sd.get("c").unwrap_err().to_string();
    assert!(err.contains("changed since it was loaded"), "{err}");
    assert_eq!(values(&sd.get("a").unwrap()), [11.0, 12.0], "what was read stays");
}

/// `only` keeps the tensors under a prefix (a codec's decoder); a quantizing load whose file was replaced reads the one
/// it opened.
#[test]
fn only_a_prefix_and_a_changed_file_under_a_lazy_load() {
    let scratch = Scratch::new("only");
    let path = scratch.0.join("model.safetensors");
    let t = |v: f32| Tensor::new(&[v, v + 1.0], &Device::Cpu).unwrap();
    save_safetensors(
        &HashMap::from([("decoder.a", t(1.0)), ("decoder.b", t(3.0)), ("encoder.a", t(5.0))]),
        &path,
    )
    .unwrap();
    let files = [path.clone()];
    let decoder = load(
        &files,
        &LoadOptions {
            only: Some("decoder.".to_string()),
            ..test_opts()
        },
    )
    .unwrap();
    assert_eq!(decoder.keys(), ["decoder.a", "decoder.b"]);
    assert!(
        !decoder.same_load(&load(&files, &test_opts()).unwrap()),
        "a prefix is its own load"
    );
    let lazy = load(
        &files,
        &LoadOptions {
            quantize: Some(Quantize::Q8_0),
            ..LoadOptions::default()
        },
    )
    .unwrap();
    assert_eq!(values(&lazy.get("decoder.a").unwrap()), [1.0, 2.0]);
    // the writer puts a new file in its place: the load reads the one it opened
    save_safetensors(&HashMap::from([("decoder.b", t(7.0))]), &path).unwrap();
    assert_eq!(
        values(&lazy.get("decoder.a").unwrap()),
        [1.0, 2.0],
        "what was read stays"
    );
    assert_eq!(
        values(&lazy.get("decoder.b").unwrap()),
        [3.0, 4.0],
        "the file it opened"
    );
}

#[test]
fn pickles_and_bad_files_are_refused() {
    let err = load(&[PathBuf::from("/models/x/pytorch_model.bin")], &LoadOptions::default()).unwrap_err();
    assert!(matches!(err, Error::Refused { .. }), "{err}");
    assert!(refuse_pickle(std::path::Path::new("a.PTH")).is_err());
    let scratch = Scratch::new("bad");
    let path = scratch.0.join("broken.safetensors");
    std::fs::write(&path, [16u8, 0, 0, 0, 0, 0, 0, 0, b'{', b'}']).unwrap();
    let err = load(&[path], &LoadOptions::default()).unwrap_err().to_string();
    assert!(err.contains("bad safetensors header length 16"), "{err}");
}

#[test]
fn gguf_keeps_quantized_weights_quantized_with_its_metadata() {
    let scratch = Scratch::new("gguf");
    let path = scratch.0.join("tiny.gguf");
    let dense: Vec<f32> = (0..4 * 256).map(|i| ((i * 37 % 101) as f32 - 50.0) / 25.0).collect();
    let w = Tensor::from_vec(dense, (4, 256), &Device::Cpu).unwrap();
    let q4k = QTensor::quantize(candle(&w), GgmlDType::Q4K).unwrap();
    let q8 = QTensor::quantize(
        candle(&w.narrow(1, 0, 64).unwrap().contiguous().unwrap()),
        GgmlDType::Q8_0,
    )
    .unwrap();
    let norm = QTensor::quantize(
        candle(&Tensor::new(&[1f32, 2.0, 3.0, 4.0], &Device::Cpu).unwrap()),
        GgmlDType::F32,
    )
    .unwrap();
    let arch = Value::String("qwen3".to_string());
    let ctx = Value::U32(32768);
    let list = Value::Array(vec![Value::I32(1), Value::I32(2)]);
    let mut file = std::fs::File::create(&path).unwrap();
    gguf_file::write(
        &mut file,
        &[
            ("general.architecture", &arch),
            ("qwen3.context_length", &ctx),
            ("test.list", &list),
        ],
        &[
            ("blk.0.ffn_up.weight", &q4k),
            ("blk.0.attn_q.weight", &q8),
            ("output_norm.weight", &norm),
        ],
    )
    .unwrap();
    drop(file);

    let on_candle = load(std::slice::from_ref(&path), &LoadOptions::default()).unwrap();
    let sd = load(&[path], &test_opts()).unwrap();
    assert_eq!(sd.format(), Format::Gguf);
    assert!(matches!(
        sd.weight("blk.0.ffn_up.weight").unwrap(),
        Weight::Quantized(_)
    ));
    assert!(matches!(sd.weight("output_norm.weight").unwrap(), Weight::Dense(_)));
    assert_eq!(sd.weight("blk.0.ffn_up.weight").unwrap().dims(), [4, 256]);
    assert_eq!(values(&sd.get("output_norm.weight").unwrap()), [1.0, 2.0, 3.0, 4.0]);
    assert_eq!(sd.meta_value("qwen3.context_length").unwrap(), 32768);
    assert_eq!(sd.meta()["test.list"], serde_json::json!([1, 2]));
    assert_eq!(sd.meta()["general.architecture"], "qwen3");

    // x @ w.T through the quantized weight on candle's CPU, against the same with the dequantized weight, and against
    // the test device's weight
    let x = Tensor::from_vec(
        (0..2 * 256).map(|i| (i % 7) as f32 / 7.0).collect(),
        (2, 256),
        &Device::Cpu,
    )
    .unwrap();
    let mm = on_candle.matmul("blk.0.ffn_up.weight").unwrap();
    assert!(matches!(&mm, LinearWeight::Quantized(q) if matches!(q.as_qmatmul(), QMatMul::QTensor(_))));
    let quantized = Linear::new(mm, None).forward(&x).unwrap();
    let reference = x
        .matmul(&on_candle.get("blk.0.ffn_up.weight").unwrap().t().unwrap())
        .unwrap();
    assert_eq!(quantized.dims(), [2, 4]);
    assert_close(&quantized, &reference, 0.5, 0.02, "q4k matmul");
    let here = Linear::new(sd.matmul("blk.0.ffn_up.weight").unwrap(), None)
        .forward(&crate::testdata::on_test_device(&x))
        .unwrap();
    assert_close(&here, &quantized, 0.5, 0.02, "q4k matmul on the test device");
}

/// With `ml@map-weights` off a GGUF is read, never mapped, and its load is not the mapped one's (the weight cache keeps
/// them apart).
#[test]
fn a_gguf_with_mapping_off_is_read() {
    let scratch = Scratch::new("gguf-read");
    let path = scratch.0.join("read.gguf");
    let w = Tensor::from_vec(vec![0.5f32; 4 * 256], (4, 256), &Device::Cpu).unwrap();
    let q = QTensor::quantize(candle(&w), GgmlDType::Q8_0).unwrap();
    let mut file = std::fs::File::create(&path).unwrap();
    gguf_file::write(&mut file, &[], &[("w", &q)]).unwrap();
    drop(file);
    let off = LoadOptions {
        map_weights: false,
        ..LoadOptions::default()
    };
    let sd = load(std::slice::from_ref(&path), &off).unwrap();
    #[cfg(target_os = "linux")]
    {
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let real = path.canonicalize().unwrap();
        assert!(!maps.contains(&*real.to_string_lossy()), "{} is mapped", real.display());
    }
    let mapped = load(std::slice::from_ref(&path), &LoadOptions::default()).unwrap();
    assert!(!mapped.same_load(&sd));
    assert_eq!(values(&sd.get("w").unwrap()), values(&mapped.get("w").unwrap()));
}

/// What a CPU load leaves mapped is the quantized tensors alone: an f32 one is dequantized into memory of its own.
#[test]
fn a_ggufs_mapped_bytes_are_its_quantized_tensors() {
    let scratch = Scratch::new("gguf-quantized-bytes");
    let path = scratch.0.join("mixed.gguf");
    let w = Tensor::from_vec(vec![0.25f32; 4 * 256], (4, 256), &Device::Cpu).unwrap();
    let q = QTensor::quantize(candle(&w), GgmlDType::Q8_0).unwrap();
    let norm = QTensor::quantize(
        candle(&Tensor::new(&[1f32, 2.0, 3.0, 4.0], &Device::Cpu).unwrap()),
        GgmlDType::F32,
    )
    .unwrap();
    let mut file = std::fs::File::create(&path).unwrap();
    gguf_file::write(&mut file, &[], &[("w", &q), ("norm", &norm)]).unwrap();
    drop(file);
    assert_eq!(super::gguf::quantized_bytes(&path), Some(4 * 8 * 34));
    assert_eq!(super::gguf::quantized_bytes(&scratch.0.join("absent.gguf")), None);
}

/// A GGUF's quantized weights on the CPU are mapped from the file (weights/gguf.rs): they outlive its name, as the
/// store's Remove (an unlink) and a download renamed over it leave a loaded model reading the file it mapped.
// Unix only: on Windows a GGUF is read, not mapped (a mapped file there is neither replaced nor removed).
#[cfg(unix)]
#[test]
fn a_loaded_ggufs_weights_outlive_its_file_name() {
    let scratch = Scratch::new("gguf-mapped");
    let path = scratch.0.join("mapped.gguf");
    let write = |path: &std::path::Path, scale: f32| {
        let dense: Vec<f32> = (0..4 * 256)
            .map(|i| scale * ((i * 37 % 101) as f32 - 50.0) / 25.0)
            .collect();
        let w = Tensor::from_vec(dense, (4, 256), &Device::Cpu).unwrap();
        let q = QTensor::quantize(candle(&w), GgmlDType::Q8_0).unwrap();
        let mut file = std::fs::File::create(path).unwrap();
        gguf_file::write(&mut file, &[], &[("blk.0.ffn_up.weight", &q)]).unwrap();
    };
    write(&path, 1.0);
    let sd = load(std::slice::from_ref(&path), &LoadOptions::default()).unwrap();
    // mapped indeed, not read by a fallback: the file is among the process's maps (Linux's view of them)
    #[cfg(target_os = "linux")]
    {
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let real = path.canonicalize().unwrap();
        assert!(
            maps.contains(&*real.to_string_lossy()),
            "{} is not mapped",
            real.display()
        );
    }
    let before = values(&sd.get("blk.0.ffn_up.weight").unwrap());
    let other = scratch.0.join("other.gguf");
    write(&other, -2.0);
    std::fs::rename(&other, &path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(values(&sd.get("blk.0.ffn_up.weight").unwrap()), before);
    let x = Tensor::from_vec(vec![0.5f32; 256], (1, 256), &Device::Cpu).unwrap();
    let y = Linear::new(sd.matmul("blk.0.ffn_up.weight").unwrap(), None)
        .forward(&x)
        .unwrap();
    assert_eq!(y.dims(), [1, 4]);
}

#[test]
#[ignore = "needs runtime/models/qwen3-embedding-0.6b"]
fn loads_qwen3_embedding_bf16_as_f32_once() {
    let path = dir("weights").join("../../../../runtime/models/qwen3-embedding-0.6b/model.safetensors");
    let sd = load(std::slice::from_ref(&path), &LoadOptions::default()).unwrap();
    let embed = sd.get("embed_tokens.weight").unwrap();
    assert_eq!(embed.dims(), [151669, 1024]);
    assert_eq!(embed.dtype(), DType::F32);
    let layer = sd.prefix("layers.0");
    assert!(layer.has("self_attn.q_proj.weight") && layer.has("self_attn.q_norm.weight"));
    assert!(load(&[path], &LoadOptions::default()).unwrap().same_load(&sd));
}

#[test]
fn what_sessions_share_crosses_threads() {
    fn shared<T: Send + Sync>() {}
    shared::<StateDict>();
    shared::<crate::tokenizer::Tokenizer>();
    shared::<crate::ops::KVCache>();
}

#[test]
fn every_file_must_resolve_inside_the_root() {
    let scratch = Scratch::new("root");
    let model = scratch.0.join("model");
    let outside = scratch.0.join("outside");
    std::fs::create_dir_all(&model).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let w = Tensor::new(&[1f32, 2.0], &Device::Cpu).unwrap();
    save_safetensors(&HashMap::from([("w", w)]), outside.join("real.safetensors")).unwrap();
    let rooted = LoadOptions {
        root: Some(model.clone()),
        ..Default::default()
    };
    let err = load(&[outside.join("real.safetensors")], &rooted).unwrap_err();
    assert!(matches!(err, Error::Refused { .. }), "{err}");
    // A shard that is a symlink out of the model's directory is refused once resolved.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.join("real.safetensors"), model.join("model-1.safetensors")).unwrap();
        let index = model.join("model.safetensors.index.json");
        std::fs::write(
            &index,
            serde_json::json!({"weight_map": {"w": "model-1.safetensors"}}).to_string(),
        )
        .unwrap();
        let err = load(std::slice::from_ref(&index), &rooted).unwrap_err().to_string();
        assert!(err.contains("outside the model's directory"), "{err}");
        assert!(load(&[index], &LoadOptions::default()).is_ok(), "allowed with no root");
    }
}

#[test]
fn no_dtype_on_the_cpu_is_the_f32_load_and_sha256_is_a_check() {
    let scratch = Scratch::new("keys");
    let path = scratch.0.join("model.safetensors");
    let w = Tensor::new(&[1f32, 2.0], &Device::Cpu).unwrap();
    save_safetensors(&HashMap::from([("w", w)]), &path).unwrap();
    let files = [path];
    let plain = load(&files, &LoadOptions::default()).unwrap();
    let f32s = load(
        &files,
        &LoadOptions {
            dtype: Some(DType::F32),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(plain.same_load(&f32s));
    assert!(plain.sha256().is_none());
    let verified = load(
        &files,
        &LoadOptions {
            verify: Verify::Sha256,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        verified.same_load(&plain),
        "verifying checks the same load, it is not another one"
    );
    let hash = verified.sha256().unwrap()[0].clone();
    assert_eq!(hash.len(), 64);
    let again = load(
        &files,
        &LoadOptions {
            verify: Verify::Sha256,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(again.same_load(&plain) && again.sha256().unwrap()[0] == hash);
}
