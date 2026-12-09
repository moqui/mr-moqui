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

//! A GGUF as Hugging Face names it (plans/archive/Machine-Learning.md §2.11, "Adding one"): for the decoder-only
//! architectures `ml/lib/transformer.js` runs (`llama`, `qwen2`, `qwen3`), the tensors by transformers' names
//! (`blk.3.attn_q.weight` is `model.layers.3.self_attn.q_proj.weight`) and the `config.json` the metadata stands for,
//! so the script runs a published GGUF unchanged.
//!
//! - **Names.** [`hf_name`] maps llama.cpp's tensor names to transformers'; a name it does not know (`rope_freqs.weight`)
//!   keeps its own. The GGUF's own name still answers, as an alias of the same tensor.
//! - **Q and K of `llama`.** llama.cpp's converter permutes the rows of a llama model's query and key projections so
//! its
//!   interleaved rotary embedding computes what transformers' half-style one does (`permute` in
//!   `convert_hf_to_gguf.py`: each head's rows `(2, d/2)` swapped to `(d/2, 2)`). [`unpermute`] puts them back, row for
//!   row, on a quantized tensor too (a row is whole blocks), so the half style applies as it does to the safetensors.
//!   Qwen2 and Qwen3 are converted unpermuted and stay as they are.
//! - **Settings.** [`config`] gives the `config.json` of transformers' names from `<arch>.*` and `tokenizer.ggml.*`:
//!   layers, heads, key/value heads, head size, hidden and FFN sizes, RMSNorm epsilon, rope theta and scaling, context
//!   length, vocabulary, tied embeddings (no `output.weight`) and the BOS and EOS ids.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use candle_core::quantized::gguf_file::Value;
use candle_core::quantized::{QStorage, QTensor};
use serde_json::{json, Map, Value as Json};

use super::Weight;
use crate::error::{Error, Result};

/// The architectures whose tensors are renamed.
pub const ARCHITECTURES: [&str; 3] = ["llama", "qwen2", "qwen3"];

/// The parts of a block (`blk.N.<part>`) by transformers' name under `model.layers.N.`.
const BLOCK_PARTS: [(&str, &str); 11] = [
    ("attn_norm", "input_layernorm"),
    ("attn_q", "self_attn.q_proj"),
    ("attn_k", "self_attn.k_proj"),
    ("attn_v", "self_attn.v_proj"),
    ("attn_output", "self_attn.o_proj"),
    ("attn_q_norm", "self_attn.q_norm"),
    ("attn_k_norm", "self_attn.k_norm"),
    ("ffn_norm", "post_attention_layernorm"),
    ("ffn_gate", "mlp.gate_proj"),
    ("ffn_up", "mlp.up_proj"),
    ("ffn_down", "mlp.down_proj"),
];

/// transformers' name of a llama.cpp tensor name, for the known architectures; `None` keeps the GGUF's.
pub fn hf_name(name: &str) -> Option<String> {
    match name {
        "token_embd.weight" => return Some("model.embed_tokens.weight".to_string()),
        "output_norm.weight" => return Some("model.norm.weight".to_string()),
        "output.weight" => return Some("lm_head.weight".to_string()),
        _ => {}
    }
    let rest = name.strip_prefix("blk.")?;
    let (layer, rest) = rest.split_once('.')?;
    if layer.is_empty() || !layer.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (part, kind) = rest.rsplit_once('.')?;
    if kind != "weight" && kind != "bias" {
        return None;
    }
    let (_, hf) = BLOCK_PARTS.iter().find(|(gguf, _)| *gguf == part)?;
    Some(format!("model.layers.{layer}.{hf}.{kind}"))
}

/// The architecture a GGUF's metadata names, when it is one whose tensors are renamed.
pub fn architecture(meta: &BTreeMap<String, Value>) -> Option<&str> {
    let arch = meta.get("general.architecture")?.to_string().ok()?.as_str();
    ARCHITECTURES.contains(&arch).then_some(arch)
}

fn number(meta: &BTreeMap<String, Value>, key: &str) -> Option<f64> {
    let value = meta.get(key)?;
    let first = match value {
        // a per-layer array (some converters write the key/value heads so): the first layer's
        Value::Array(items) => items.first()?,
        other => other,
    };
    Some(match first {
        Value::U8(v) => f64::from(*v),
        Value::I8(v) => f64::from(*v),
        Value::U16(v) => f64::from(*v),
        Value::I16(v) => f64::from(*v),
        Value::U32(v) => f64::from(*v),
        Value::I32(v) => f64::from(*v),
        Value::U64(v) => *v as f64,
        Value::I64(v) => *v as f64,
        Value::F32(v) => f64::from(*v),
        Value::F64(v) => *v,
        _ => return None,
    })
}

fn whole(meta: &BTreeMap<String, Value>, key: &str) -> Option<Json> {
    number(meta, key).filter(|n| *n >= 0.0).map(|n| json!(n as u64))
}

/// The `config.json` (transformers' names) a GGUF's metadata stands for: `None` when its architecture is not one
/// [`ARCHITECTURES`] lists. `tied` is whether the file has no `output.weight` (the head is the token embeddings).
pub fn config(meta: &BTreeMap<String, Value>, tied: bool) -> Option<Json> {
    let arch = architecture(meta)?;
    let key = |k: &str| format!("{arch}.{k}");
    let mut c = Map::new();
    c.insert("model_type".to_string(), json!(arch));
    c.insert(
        "architectures".to_string(),
        json!([format!("{}ForCausalLM", class_name(arch))]),
    );
    for (hf, gguf) in [
        ("num_hidden_layers", "block_count"),
        ("hidden_size", "embedding_length"),
        ("intermediate_size", "feed_forward_length"),
        ("num_attention_heads", "attention.head_count"),
        ("num_key_value_heads", "attention.head_count_kv"),
        ("head_dim", "attention.key_length"),
        ("max_position_embeddings", "context_length"),
        ("vocab_size", "vocab_size"),
        ("sliding_window", "attention.sliding_window"),
    ] {
        if let Some(v) = whole(meta, &key(gguf)) {
            c.insert(hf.to_string(), v);
        }
    }
    if !c.contains_key("vocab_size") {
        if let Some(Value::Array(tokens)) = meta.get("tokenizer.ggml.tokens") {
            c.insert("vocab_size".to_string(), json!(tokens.len()));
        }
    }
    if let Some(eps) = number(meta, &key("attention.layer_norm_rms_epsilon")) {
        // f32 in the file: 1e-6 reads as 9.99999997e-7; round to the digits it was written with
        c.insert("rms_norm_eps".to_string(), json!(round_f32(eps)));
    }
    c.insert(
        "rope_theta".to_string(),
        json!(number(meta, &key("rope.freq_base")).map_or(10000.0, round_f32)),
    );
    let scaling = meta
        .get(&key("rope.scaling.type"))
        .and_then(|v| v.to_string().ok())
        .filter(|kind| kind.as_str() != "none");
    if let Some(kind) = scaling {
        let mut s = Map::new();
        s.insert("rope_type".to_string(), json!(kind));
        if let Some(factor) = number(meta, &key("rope.scaling.factor")) {
            s.insert("factor".to_string(), json!(round_f32(factor)));
        }
        if let Some(original) = whole(meta, &key("rope.scaling.original_context_length")) {
            s.insert("original_max_position_embeddings".to_string(), original);
        }
        c.insert("rope_scaling".to_string(), Json::Object(s));
    }
    if let Some(dims) = whole(meta, &key("rope.dimension_count")) {
        c.insert("rope_dimension_count".to_string(), dims);
    }
    c.insert("tie_word_embeddings".to_string(), json!(tied));
    c.insert("hidden_act".to_string(), json!("silu"));
    for (hf, gguf) in [
        ("bos_token_id", "tokenizer.ggml.bos_token_id"),
        ("eos_token_id", "tokenizer.ggml.eos_token_id"),
        ("pad_token_id", "tokenizer.ggml.padding_token_id"),
    ] {
        if let Some(v) = whole(meta, gguf) {
            c.insert(hf.to_string(), v);
        }
    }
    Some(Json::Object(c))
}

fn class_name(arch: &str) -> &'static str {
    match arch {
        "qwen2" => "Qwen2",
        "qwen3" => "Qwen3",
        _ => "Llama",
    }
}

/// An f32 read as f64, to the shortest decimal that reads back as the same f32 (1e-6, not 9.99999997e-7).
fn round_f32(v: f64) -> f64 {
    let short = format!("{}", v as f32);
    short.parse().unwrap_or(v)
}

/// The context a chat script runs a model with when nothing sets one (`ml/chat.js`), and so what its working memory
/// is measured at.
pub const DEFAULT_CHAT_CONTEXT: u64 = 8192;

/// The working memory a chat session of the GGUF at `path` needs at `context` tokens: its key/value cache at f32 (a
/// key and a value per layer, of the key/value heads' size, a token), half again for a buffer as it grows, and 256 MiB
/// for the rest. `None` when the file is not a GGUF of a known architecture, or its sizes overflow (a crafted file).
pub fn chat_working_bytes(path: &std::path::Path, context: u64) -> Option<u64> {
    let mut file = std::fs::File::open(path).ok()?;
    let content = candle_core::quantized::gguf_file::Content::read(&mut file).ok()?;
    let meta: BTreeMap<String, Value> = content.metadata.into_iter().collect();
    let arch = architecture(&meta)?;
    let n = |k: &str| number(&meta, &format!("{arch}.{k}")).map(|v| v as u64);
    let layers = n("block_count")?;
    let heads = n("attention.head_count")?;
    let kv_heads = n("attention.head_count_kv").unwrap_or(heads);
    let head_dim = n("attention.key_length").or_else(|| Some(n("embedding_length")? / heads.max(1)))?;
    let per_token = layers
        .checked_mul(kv_heads)?
        .checked_mul(head_dim)?
        .checked_mul(2 * 4)?;
    per_token
        .checked_mul(context)?
        .checked_mul(3)
        .map(|b| b / 2)?
        .checked_add(256 << 20)
}

/// The tensors of a GGUF of a known architecture by transformers' names, llama's Q and K unpermuted; and the GGUF's
/// own names as aliases (GGUF name to transformers' name). Another architecture's come back as they are, no aliases.
pub(super) fn rename(
    tensors: BTreeMap<String, Weight>,
    meta: &BTreeMap<String, Value>,
) -> Result<(BTreeMap<String, Weight>, BTreeMap<String, String>)> {
    let Some(arch) = architecture(meta) else {
        return Ok((tensors, BTreeMap::new()));
    };
    let heads = number(meta, &format!("{arch}.attention.head_count")).map(|n| n as usize);
    let kv_heads = number(meta, &format!("{arch}.attention.head_count_kv"))
        .map(|n| n as usize)
        .or(heads);
    let mut out = BTreeMap::new();
    let mut aliases = BTreeMap::new();
    for (name, weight) in tensors {
        let Some(hf) = hf_name(&name) else {
            out.insert(name, weight);
            continue;
        };
        let weight = if arch == "llama" {
            let heads = if name.contains(".attn_q.") {
                heads
            } else if name.contains(".attn_k.") {
                kv_heads
            } else {
                None
            };
            match heads {
                Some(heads) => unpermute(&weight, heads).map_err(|e| Error::Invalid {
                    op: format!("unpermute {name}"),
                    message: e,
                })?,
                None => weight,
            }
        } else {
            weight
        };
        aliases.insert(name, hf.clone());
        out.insert(hf, weight);
    }
    Ok((out, aliases))
}

/// The row of `heads` heads of `rows` rows that holds transformers' row `r`: llama.cpp's converter wrote transformers'
/// row `h·d + b·d/2 + a` (`b` 0 or 1) at row `h·d + 2a + b`.
fn permuted_row(r: usize, head_dim: usize) -> usize {
    let half = head_dim / 2;
    let (h, within) = (r / head_dim, r % head_dim);
    let (b, a) = (within / half, within % half);
    h * head_dim + 2 * a + b
}

/// A llama query or key projection (rows `heads × head_dim`, PyTorch's `(out, in)`) as transformers has it.
pub fn unpermute(weight: &Weight, heads: usize) -> std::result::Result<Weight, String> {
    let dims = weight.dims().to_vec();
    let rows = *dims.first().ok_or("a tensor of no dims")?;
    if heads == 0 || rows % heads != 0 || !(rows / heads).is_multiple_of(2) {
        return Err(format!("{rows} rows do not split into {heads} heads of an even size"));
    }
    let head_dim = rows / heads;
    match weight {
        Weight::Dense(t) => {
            // (heads, d/2, 2, rest) -> (heads, 2, d/2, rest)
            let rest: usize = dims[1..].iter().product();
            let t = t
                .reshape((heads, head_dim / 2, 2, rest))
                .and_then(|t| t.transpose(1, 2))
                .and_then(|t| t.contiguous())
                .and_then(|t| t.reshape(dims.as_slice()))
                .map_err(|e| e.to_string())?;
            Ok(Weight::Dense(t))
        }
        Weight::Quantized(q) => Ok(Weight::Quantized(Arc::new(unpermute_rows(q, head_dim)?))),
    }
}

/// [`unpermute`] of a block-quantized `(out, in)` tensor: its rows moved as bytes, each row being whole blocks.
fn unpermute_rows(q: &QTensor, head_dim: usize) -> std::result::Result<QTensor, String> {
    let dims = q.shape().dims().to_vec();
    let [rows, cols] = dims[..] else {
        return Err(format!("a quantized projection of {} dims", dims.len()));
    };
    let dtype = q.dtype();
    if cols % dtype.block_size() != 0 {
        return Err(format!("rows of {cols} are not whole blocks of {}", dtype.block_size()));
    }
    let row_bytes = cols / dtype.block_size() * dtype.type_size();
    let data = q.data().map_err(|e| e.to_string())?;
    if data.len() != rows * row_bytes {
        return Err(format!("{} bytes for {rows} rows of {row_bytes}", data.len()));
    }
    // aligned for any block type (candle reads the bytes as its block structs)
    let mut buffer = vec![0u64; (rows * row_bytes).div_ceil(8)];
    let bytes: &mut [u8] = bytemuck::cast_slice_mut(&mut buffer);
    for r in 0..rows {
        let from = permuted_row(r, head_dim) * row_bytes;
        bytes[r * row_bytes..(r + 1) * row_bytes].copy_from_slice(&data[from..from + row_bytes]);
    }
    let device = q.device();
    let storage =
        QStorage::from_data(Cow::Borrowed(&bytes[..rows * row_bytes]), &device, dtype).map_err(|e| e.to_string())?;
    QTensor::new(storage, (rows, cols)).map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "hf_tests.rs"]
mod tests;
