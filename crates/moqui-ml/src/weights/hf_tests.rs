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

//! A GGUF by transformers' names: tiny files written here with llama.cpp's names and metadata, read back by
//! transformers' names with the config their metadata stands for, and llama's Q and K, permuted as llama.cpp's
//! converter permutes them, read back as transformers has them, dense and quantized.

use std::path::PathBuf;

use candle_core::quantized::gguf_file::{self, Value};
use candle_core::quantized::{GgmlDType, QTensor};
use serde_json::json;

use super::{chat_working_bytes, hf_name, permuted_row};
use crate::tensor::{Device, Tensor};
use crate::weights::{load, LoadOptions, Weight};

fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("moqui-ml-hf-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn dense(rows: usize, cols: usize, seed: usize) -> Tensor {
    let values: Vec<f32> = (0..rows * cols)
        .map(|i| (((i + seed) * 37 % 101) as f32 - 50.0) / 25.0)
        .collect();
    Tensor::from_vec(values, (rows, cols), &Device::Cpu).unwrap()
}

/// llama.cpp's `permute` (convert_hf_to_gguf.py): each head's rows `(2, d/2)` as `(d/2, 2)`.
fn llama_permute(w: &Tensor, heads: usize) -> Tensor {
    let (rows, cols) = (w.dims()[0], w.dims()[1]);
    w.reshape((heads, 2, rows / heads / 2, cols))
        .and_then(|t| t.transpose(1, 2))
        .and_then(|t| t.contiguous())
        .and_then(|t| t.reshape((rows, cols)))
        .unwrap()
}

fn q(t: &Tensor, dtype: GgmlDType) -> QTensor {
    QTensor::quantize(t.as_candle().unwrap(), dtype).unwrap()
}

fn values(t: &Tensor) -> Vec<f32> {
    t.flatten_all().unwrap().to_vec1::<f32>().unwrap()
}

#[test]
fn llama_cpp_names_map_to_transformers_names() {
    for (gguf, hf) in [
        ("token_embd.weight", "model.embed_tokens.weight"),
        ("output_norm.weight", "model.norm.weight"),
        ("output.weight", "lm_head.weight"),
        ("blk.12.attn_norm.weight", "model.layers.12.input_layernorm.weight"),
        ("blk.0.attn_q.bias", "model.layers.0.self_attn.q_proj.bias"),
        ("blk.0.attn_output.weight", "model.layers.0.self_attn.o_proj.weight"),
        ("blk.3.attn_k_norm.weight", "model.layers.3.self_attn.k_norm.weight"),
        (
            "blk.3.ffn_norm.weight",
            "model.layers.3.post_attention_layernorm.weight",
        ),
        ("blk.3.ffn_gate.weight", "model.layers.3.mlp.gate_proj.weight"),
        ("blk.3.ffn_down.weight", "model.layers.3.mlp.down_proj.weight"),
    ] {
        assert_eq!(hf_name(gguf).as_deref(), Some(hf), "{gguf}");
    }
    for unknown in [
        "rope_freqs.weight",
        "blk.x.attn_q.weight",
        "blk.0.attn_q.scale",
        "blk.0.ffn_gate_exps.weight",
    ] {
        assert_eq!(hf_name(unknown), None, "{unknown}");
    }
    // transformers' row h·d + b·d/2 + a sits at llama.cpp's h·d + 2a + b
    assert_eq!(
        (0..8).map(|r| permuted_row(r, 4)).collect::<Vec<_>>(),
        [0, 2, 1, 3, 4, 6, 5, 7]
    );
}

/// Writes a tiny GGUF of `arch` with two blocks' worth of names: `q` and `k` as given, the rest small.
fn write(path: &std::path::Path, arch: &str, tensors: &[(&str, &QTensor)], tied: bool) {
    let s = |v: &str| Value::String(v.to_string());
    let (a, ctx, emb, ffn, heads, kv, eps, theta, keylen, model, pre) = (
        s(arch),
        Value::U32(40960),
        Value::U32(64),
        Value::U32(96),
        Value::U32(4),
        Value::U32(2),
        Value::F32(1e-6),
        Value::F32(1_000_000.0),
        Value::U32(16),
        s("gpt2"),
        s("qwen2"),
    );
    let blocks = Value::U32(1);
    let tokens = Value::Array((0..8).map(|i| s(&format!("t{i}"))).collect());
    let eos = Value::U32(7);
    let key = |k: &str| format!("{arch}.{k}");
    let keys = [
        key("context_length"),
        key("embedding_length"),
        key("feed_forward_length"),
        key("attention.head_count"),
        key("attention.head_count_kv"),
        key("attention.layer_norm_rms_epsilon"),
        key("rope.freq_base"),
        key("attention.key_length"),
        key("block_count"),
    ];
    let mut meta: Vec<(&str, &Value)> = vec![
        ("general.architecture", &a),
        (&keys[0], &ctx),
        (&keys[1], &emb),
        (&keys[2], &ffn),
        (&keys[3], &heads),
        (&keys[4], &kv),
        (&keys[5], &eps),
        (&keys[6], &theta),
        (&keys[7], &keylen),
        (&keys[8], &blocks),
        ("tokenizer.ggml.model", &model),
        ("tokenizer.ggml.pre", &pre),
        ("tokenizer.ggml.tokens", &tokens),
        ("tokenizer.ggml.eos_token_id", &eos),
    ];
    meta.sort_by_key(|(k, _)| *k);
    let embd = q(&dense(8, 64, 3), GgmlDType::F32);
    let out = q(&dense(8, 64, 4), GgmlDType::F32);
    let mut all: Vec<(&str, &QTensor)> = tensors.to_vec();
    all.push(("token_embd.weight", &embd));
    if !tied {
        all.push(("output.weight", &out));
    }
    let mut file = std::fs::File::create(path).unwrap();
    gguf_file::write(&mut file, &meta, &all).unwrap();
}

#[test]
fn a_qwen3_gguf_reads_by_transformers_names_with_its_config() {
    let dir = scratch("qwen3");
    let path = dir.join("tiny.gguf");
    let w = dense(64, 64, 1);
    let qw = q(&w, GgmlDType::Q8_0);
    let norm = q(&dense(1, 16, 2).reshape(16).unwrap(), GgmlDType::F32);
    write(
        &path,
        "qwen3",
        &[("blk.0.attn_q.weight", &qw), ("blk.0.attn_q_norm.weight", &norm)],
        true,
    );
    let sd = load(std::slice::from_ref(&path), &LoadOptions::default()).unwrap();
    // transformers' names, the GGUF's own as aliases of the same tensors; Qwen3 is not permuted
    assert!(sd.has("model.layers.0.self_attn.q_proj.weight") && sd.has("blk.0.attn_q.weight"));
    assert!(sd.has("model.layers.0.self_attn.q_norm.weight") && sd.has("model.embed_tokens.weight"));
    assert!(!sd.has("lm_head.weight"));
    let keys = sd.keys();
    assert!(keys.iter().all(|k| k.starts_with("model.")), "{keys:?}");
    let held = sd.get("model.layers.0.self_attn.q_proj.weight").unwrap();
    assert_eq!(values(&held), values(&sd.get("blk.0.attn_q.weight").unwrap()));
    let reference = q(&w, GgmlDType::Q8_0).dequantize(&candle_core::Device::Cpu).unwrap();
    assert_eq!(
        values(&held),
        reference.flatten_all().unwrap().to_vec1::<f32>().unwrap(),
        "Qwen3's rows as they are"
    );
    if crate::testdata::test_engine() == crate::device::Engine::Candle {
        assert!(matches!(
            sd.weight("model.layers.0.self_attn.q_proj.weight").unwrap(),
            Weight::Quantized(_)
        ));
    }
    assert_eq!(
        sd.config().unwrap(),
        json!({
            "model_type": "qwen3",
            "architectures": ["Qwen3ForCausalLM"],
            "num_hidden_layers": 1,
            "hidden_size": 64,
            "intermediate_size": 96,
            "num_attention_heads": 4,
            "num_key_value_heads": 2,
            "head_dim": 16,
            "max_position_embeddings": 40960,
            "vocab_size": 8,
            "rms_norm_eps": 1e-6,
            "rope_theta": 1_000_000.0,
            "tie_word_embeddings": true,
            "hidden_act": "silu",
            "eos_token_id": 7
        })
    );
    // a chat session's working memory from the metadata: 1 layer x 2 key/value heads x 16 x (key, value) x f32 a
    // token, half again, and 256 MiB
    assert_eq!(chat_working_bytes(&path, 1000), Some(256 * 1000 * 3 / 2 + (256 << 20)));
}

#[test]
fn llama_q_and_k_come_back_as_transformers_has_them_dense_and_quantized() {
    let dir = scratch("llama");
    let path = dir.join("tiny.gguf");
    // heads 4 of 16 for Q, 2 key/value heads for K; rows of 64 (two Q8_0 blocks)
    let wq = dense(64, 64, 5);
    let wk = dense(32, 64, 6);
    let pq = q(&llama_permute(&wq, 4), GgmlDType::Q8_0);
    let pk = q(&llama_permute(&wk, 2), GgmlDType::F32);
    write(
        &path,
        "llama",
        &[("blk.0.attn_q.weight", &pq), ("blk.0.attn_k.weight", &pk)],
        false,
    );
    let sd = load(std::slice::from_ref(&path), &LoadOptions::default()).unwrap();
    assert!(sd.has("lm_head.weight"));
    assert_eq!(sd.config().unwrap()["tie_word_embeddings"], false);
    assert_eq!(sd.config().unwrap()["architectures"], json!(["LlamaForCausalLM"]));
    // K dense: exactly transformers' rows
    let k = sd.get("model.layers.0.self_attn.k_proj.weight").unwrap();
    assert_eq!(values(&k), values(&wk));
    // Q quantized: transformers' rows quantized row by row (a row's blocks do not change when rows move)
    let q_back = sd.get("model.layers.0.self_attn.q_proj.weight").unwrap();
    let expected = q(&wq, GgmlDType::Q8_0).dequantize(&candle_core::Device::Cpu).unwrap();
    assert_eq!(
        values(&q_back),
        expected.flatten_all().unwrap().to_vec1::<f32>().unwrap()
    );
    if crate::testdata::test_engine() == crate::device::Engine::Candle {
        assert!(matches!(
            sd.weight("blk.0.attn_q.weight").unwrap(),
            Weight::Quantized(_)
        ));
    }
}

#[test]
fn another_architecture_keeps_its_names_and_has_no_config() {
    let dir = scratch("other");
    let path = dir.join("tiny.gguf");
    let w = q(&dense(8, 32, 1), GgmlDType::F32);
    write(&path, "phi3", &[("blk.0.attn_qkv.weight", &w)], true);
    let sd = load(std::slice::from_ref(&path), &LoadOptions::default()).unwrap();
    assert!(sd.has("blk.0.attn_qkv.weight") && sd.has("token_embd.weight"));
    assert!(!sd.has("model.embed_tokens.weight"));
    assert!(sd.config().is_none());
}

/// A crafted GGUF whose sizes multiply past 64 bits sizes no working memory (it is refused, never wrapped round to a
/// small one).
#[test]
fn a_working_memory_that_overflows_is_refused() {
    let dir = scratch("overflow");
    let path = dir.join("huge.gguf");
    let (arch, huge, heads) = (Value::String("qwen3".to_string()), Value::U64(1 << 40), Value::U32(4));
    let meta: Vec<(&str, &Value)> = vec![
        ("general.architecture", &arch),
        ("qwen3.attention.head_count", &heads),
        ("qwen3.attention.head_count_kv", &huge),
        ("qwen3.attention.key_length", &huge),
        ("qwen3.block_count", &heads),
    ];
    let embd = q(&dense(8, 64, 3), GgmlDType::F32);
    let mut file = std::fs::File::create(&path).unwrap();
    gguf_file::write(&mut file, &meta, &[("token_embd.weight", &embd)]).unwrap();
    assert_eq!(chat_working_bytes(&path, 8192), None);
}
